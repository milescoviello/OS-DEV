mod activity;
pub mod capabilities;
mod core_dump;
pub mod embedded;
pub mod end;
pub mod exec;
pub mod fork;
mod held_locks;
pub mod identity;
pub mod limits;
pub mod load;
pub mod memory_use;
pub mod names;
pub mod report;
pub mod rights;
pub mod run;
pub mod screen;
mod stack;
pub mod start;
pub mod stops;
#[cfg(test)]
pub mod tests;
pub mod threads;
pub mod trace;
pub mod tracees;
pub mod usage;
pub mod wait;
pub mod waiting_windows;

use core::ffi::{c_int, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

use crate::files::directory;
use crate::lock::Lock;
use crate::mappings::{Memory, Visit};
use crate::signals;
use crate::task::{self, Share, Task};
use crate::timer;

pub use activity::{activity, count_linux_call, count_transfer};
pub use end::{end_by_fault, end_if_killed};
pub use names::{Copied, Name, Title, enter_directory, names, write_directory};
pub use run::run_embedded;
pub use screen::has_picture;
pub use start::{from_file as start_from_file, linux_for as run_linux};

pub const MOST: usize = 256;
const MOST_THREADS: usize = 512;
const FIRST_ID: c_int = 100;

/// A process goes through these in order, and only one CPU gets to do each step.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
enum Stage {
    Free,
    New,
    Alive,
    Ended,
    Leaving,
    Zombie,
}

/// Programs use the number of a thread where that of a process can stand, too, so no two are the same.
fn next_id() -> c_int {
    static NEXT_ID: AtomicI32 = AtomicI32::new(FIRST_ID);
    NEXT_ID.fetch_add(1, Relaxed)
}

const USUAL_UMASK: u64 = 0o22;
const CHILD_ENDED: c_int = 17;
/// The window of a program is its terminal, until it starts a session of its own.
const WINDOW: c_int = -1;
const NO_TERMINAL: c_int = -2;
const NO_MEMORY: usize = usize::MAX;

struct Place {
    stage: AtomicU8,
    is_killed: AtomicBool,
    is_linux: AtomicBool,
    is_traced: AtomicBool,
    has_filters: AtomicBool,
    holds_parent: AtomicBool,
    adopts_orphans: AtomicBool,
    is_private: AtomicBool,
    has_only_small_pages: AtomicBool,
    id: AtomicI32,
    parent: AtomicI32,
    group: AtomicI32,
    session: AtomicI32,
    terminal: AtomicI32,
    namespace: AtomicI32,
    exit_code: AtomicI32,
    end_signal: AtomicI32,
    signal_at_end: AtomicI32,
    signal_when_parent_ends: AtomicI32,
    disk_priority: AtomicU32,
    stopped_by: AtomicI32,
    news: AtomicU8,
    main: AtomicPtr<Task>,
    threads: [AtomicPtr<Task>; MOST_THREADS],
    memory: AtomicUsize,
    start_ms: AtomicU64,
    entry: AtomicU64,
    first_stack: AtomicU64,
    shown_in: AtomicPtr<c_void>,
    used_by_ended_threads: usage::Sum,
    used_by_children: usage::Sum,
    umask: AtomicU64,
    personality: AtomicU32,
}

static PLACES: [Place; MOST] = [const { Place::EMPTY }; MOST];

/// Held while a task is looked up and used, so that it is not freed in between.
static TASKS_STAY: Lock<()> = Lock::new(());

/// A place in the process table, which is never freed. The process in it can end and another one can take its place.
#[derive(Clone, Copy)]
pub struct Process(&'static Place);

impl PartialEq for Process {
    fn eq(&self, other: &Self) -> bool {
        core::ptr::eq(self.0, other.0)
    }
}

impl Eq for Process {}

impl Place {
    #[expect(clippy::declare_interior_mutable_const, reason = "only the start value of the table")]
    const EMPTY: Self = Self {
        stage: AtomicU8::new(Stage::Free as u8),
        is_killed: AtomicBool::new(false),
        is_linux: AtomicBool::new(false),
        is_traced: AtomicBool::new(false),
        has_filters: AtomicBool::new(false),
        holds_parent: AtomicBool::new(false),
        adopts_orphans: AtomicBool::new(false),
        is_private: AtomicBool::new(false),
        has_only_small_pages: AtomicBool::new(false),
        id: AtomicI32::new(0),
        parent: AtomicI32::new(0),
        group: AtomicI32::new(0),
        session: AtomicI32::new(0),
        terminal: AtomicI32::new(WINDOW),
        namespace: AtomicI32::new(0),
        exit_code: AtomicI32::new(0),
        end_signal: AtomicI32::new(0),
        signal_at_end: AtomicI32::new(CHILD_ENDED),
        signal_when_parent_ends: AtomicI32::new(0),
        disk_priority: AtomicU32::new(0),
        stopped_by: AtomicI32::new(0),
        news: AtomicU8::new(0),
        main: AtomicPtr::new(null_mut()),
        threads: [const { AtomicPtr::new(null_mut()) }; MOST_THREADS],
        memory: AtomicUsize::new(NO_MEMORY),
        start_ms: AtomicU64::new(0),
        entry: AtomicU64::new(0),
        first_stack: AtomicU64::new(0),
        shown_in: AtomicPtr::new(null_mut()),
        used_by_ended_threads: usage::Sum::new(),
        used_by_children: usage::Sum::new(),
        umask: AtomicU64::new(USUAL_UMASK),
        personality: AtomicU32::new(0),
    };

    fn reset(&self, id: c_int) {
        for flag in [
            &self.is_killed,
            &self.is_linux,
            &self.is_traced,
            &self.holds_parent,
            &self.adopts_orphans,
            &self.is_private,
            &self.has_only_small_pages,
        ] {
            flag.store(false, Relaxed);
        }
        for number in [
            &self.parent,
            &self.namespace,
            &self.exit_code,
            &self.end_signal,
            &self.signal_when_parent_ends,
            &self.stopped_by,
        ] {
            number.store(0, Relaxed);
        }
        self.signal_at_end.store(CHILD_ENDED, Relaxed);
        self.disk_priority.store(0, Relaxed);
        self.news.store(0, Relaxed);
        for number in [&self.id, &self.group, &self.session] {
            number.store(id, Relaxed);
        }
        [&self.entry, &self.first_stack].into_iter().for_each(|number| number.store(0, Relaxed));
        self.shown_in.store(null_mut(), Relaxed);
    }
}

impl Process {
    pub fn disk_priority(self) -> u32 {
        self.0.disk_priority.load(Relaxed)
    }

    pub fn set_disk_priority(self, priority: u32) {
        self.0.disk_priority.store(priority, Relaxed);
    }

    pub fn of(program: *mut c_void) -> Option<Self> {
        let offset = program.addr().checked_sub(PLACES.as_ptr().addr())?;
        PLACES.get(offset / size_of::<Place>()).filter(|_| offset.is_multiple_of(size_of::<Place>())).map(Self)
    }

    pub fn as_ptr(self) -> *mut c_void {
        core::ptr::from_ref(self.0).cast_mut().cast()
    }

    pub fn current() -> Option<Self> {
        // SAFETY: the running task stays while it runs.
        Self::of(unsafe { task::current().as_ref() }?.proc_.cast())
    }

    fn places() -> impl Iterator<Item = Self> {
        PLACES.iter().map(Self)
    }

    pub fn all() -> impl Iterator<Item = Self> {
        Self::places().filter(|process| process.is_used())
    }

    pub fn alive() -> impl Iterator<Item = Self> {
        Self::places().filter(|process| process.is_at(Stage::Alive))
    }

    pub fn find(id: c_int) -> Option<Self> {
        Self::all().find(|process| process.id() == id)
    }

    pub fn with_thread(id: c_int) -> Option<Self> {
        Self::alive().find(|process| process.with_tasks(|tasks| tasks.filter(|task| task.id == id).count()) > 0)
    }

    pub fn find_or_current(id: c_int) -> Option<Self> {
        if id == 0 { Self::current() } else { Self::find(id) }
    }

    fn claim() -> Option<Self> {
        let process = Self::places().find(|process| process.advance(Stage::Free, Stage::New))?;
        process.0.reset(next_id());
        process.0.start_ms.store(timer::ms(), Relaxed);
        Some(process)
    }

    /// Another process had this place before.
    fn start_anew(self) {
        self.0.used_by_ended_threads.start();
        self.0.used_by_children.start();
        self.0.umask.store(USUAL_UMASK, Relaxed);
        self.0.personality.store(0, Relaxed);
        self.0.terminal.store(WINDOW, Relaxed);
        limits::start(self);
        identity::start(self);
        rights::start(self);
        trace::start(self);
        memory_use::start(self);
        activity(self).start();
        names(self).start();
        signals::start(self);
        directory::start(self);
    }

    fn live(self, main: &mut Task) {
        main.id = self.id();
        tracees::inherit(self, main);
        self.0.main.store(main, Release);
        self.set_stage(Stage::Alive);
        task::resume(main);
    }

    fn release_parent(self) {
        if self.0.holds_parent.swap(false, AcqRel) {
            wait::child_changed(self);
        }
    }

    fn is_at(self, stage: Stage) -> bool {
        self.0.stage.load(Acquire) == stage as u8
    }

    fn set_stage(self, stage: Stage) {
        self.0.stage.store(stage as u8, Release);
    }

    fn advance(self, from: Stage, to: Stage) -> bool {
        self.0.stage.compare_exchange(from as u8, to as u8, AcqRel, Acquire).is_ok()
    }

    pub fn slot(self) -> usize {
        (core::ptr::from_ref(self.0).addr() - PLACES.as_ptr().addr()) / size_of::<Place>()
    }

    pub fn is_used(self) -> bool {
        self.0.stage.load(Acquire) >= Stage::Alive as u8
    }

    pub fn has_ended(self) -> bool {
        self.0.stage.load(Acquire) >= Stage::Ended as u8
    }

    pub fn is_ending(self) -> bool {
        self.has_ended() || self.is_killed()
    }

    pub fn is_zombie(self) -> bool {
        self.is_at(Stage::Zombie)
    }

    pub fn is_killed(self) -> bool {
        self.0.is_killed.load(Acquire)
    }

    pub fn id(self) -> c_int {
        self.0.id.load(Relaxed)
    }

    pub fn parent(self) -> c_int {
        self.0.parent.load(Relaxed)
    }

    pub fn group(self) -> c_int {
        self.0.group.load(Relaxed)
    }

    pub fn session(self) -> c_int {
        self.0.session.load(Relaxed)
    }

    pub fn join_group(self, group: c_int) {
        self.0.group.store(group, Relaxed);
    }

    pub fn start_session(self) {
        self.0.session.store(self.id(), Relaxed);
        self.0.terminal.store(NO_TERMINAL, Relaxed);
        self.join_group(self.id());
    }

    /// A session keeps its first terminal, which only the process that started the session can choose.
    pub fn adopt_terminal(self, terminal: c_int) -> bool {
        let place = &self.0.terminal;
        let take = |from| place.compare_exchange(from, terminal, Relaxed, Relaxed).is_ok();
        self.session() == self.id() && (take(NO_TERMINAL) || take(WINDOW))
    }

    pub fn leave_terminal(self) {
        self.0.terminal.store(NO_TERMINAL, Relaxed);
    }

    pub fn has_window_as_terminal(self) -> bool {
        self.0.terminal.load(Relaxed) == WINDOW
    }

    pub fn terminal(self) -> Option<usize> {
        usize::try_from(self.0.terminal.load(Relaxed)).ok()
    }

    pub fn namespace(self) -> c_int {
        self.0.namespace.load(Relaxed)
    }

    pub fn enter_namespace(self, namespace: c_int) {
        self.0.namespace.store(namespace, Relaxed);
    }

    /// The same process, a parent or a child, which may look into each other's memory.
    pub fn is_close_to(self, other: Self) -> bool {
        self == other || self.parent() == other.id() || other.parent() == self.id()
    }

    fn children(self) -> impl Iterator<Item = Self> {
        let id = self.id();
        Self::all().filter(move |process| process.parent() == id)
    }

    pub fn is_traced(self) -> bool {
        self.0.is_traced.load(Acquire)
    }

    pub fn is_linux(self) -> bool {
        self.0.is_linux.load(Relaxed)
    }

    pub fn has_filters(self) -> bool {
        self.0.has_filters.load(Relaxed)
    }

    pub fn set_has_filters(self) {
        self.0.has_filters.store(true, Relaxed);
    }

    /// The log has a line about these. A shell starts thousands of programs, and each line would take longer than the start.
    pub fn is_started_by_kernel(self) -> bool {
        self.parent() == 0
    }

    pub fn shown_in(self) -> Option<Self> {
        Self::of(self.0.shown_in.load(Relaxed))
    }

    pub fn memory(self) -> Option<Memory> {
        Memory::with_number(self.0.memory.load(SeqCst))
    }

    pub fn replace_memory(self, new: Option<Memory>) -> Option<Memory> {
        Memory::with_number(self.0.memory.swap(new.map_or(NO_MEMORY, Memory::number), SeqCst))
    }

    pub fn root(self) -> u64 {
        self.memory().map_or(0, Memory::root)
    }

    pub fn visit(self) -> Visit {
        Visit::new(|| self.memory())
    }

    fn heap(self) -> [u64; 2] {
        self.memory().map_or([0; 2], Memory::heap)
    }

    pub fn heap_start(self) -> u64 {
        self.heap()[0]
    }

    pub fn heap_end(self) -> u64 {
        self.heap()[1]
    }

    pub fn set_heap_end(self, end: u64) {
        if let Some(memory) = self.memory() {
            memory.set_heap(self.heap_start(), end);
        }
    }

    pub fn entry(self) -> u64 {
        self.0.entry.load(Relaxed)
    }

    pub fn first_stack(self) -> u64 {
        self.0.first_stack.load(Relaxed)
    }

    pub fn how_it_ended(self) -> (c_int, c_int) {
        (self.0.exit_code.load(Relaxed), self.end_signal())
    }

    pub fn end_signal(self) -> c_int {
        self.0.end_signal.load(Relaxed)
    }

    pub fn main_task(self) -> *mut Task {
        self.0.main.load(Acquire)
    }

    pub fn threads(self) -> impl Iterator<Item = *mut Task> {
        self.0.threads.iter().map(|place| place.load(Acquire)).filter(|task| !task.is_null())
    }

    pub fn start_ms(self) -> u64 {
        self.0.start_ms.load(Relaxed)
    }

    pub fn living_parent(self) -> c_int {
        const ADOPTS: c_int = 1;
        let parent = self.parent();
        let is_alive = parent == 0 || Self::find(parent).is_some_and(|parent| !parent.has_ended());
        if is_alive { parent } else { ADOPTS }
    }

    pub fn adopts_orphans(self) -> bool {
        self.0.adopts_orphans.load(Relaxed)
    }

    pub fn adopt_orphans(self, adopts: bool) {
        self.0.adopts_orphans.store(adopts, Relaxed);
    }

    pub fn is_private(self) -> bool {
        self.0.is_private.load(Relaxed)
    }

    pub fn make_private(self, is_private: bool) {
        self.0.is_private.store(is_private, Relaxed);
    }

    pub fn has_only_small_pages(self) -> bool {
        self.0.has_only_small_pages.load(Relaxed)
    }

    pub fn use_only_small_pages(self, only: bool) {
        self.0.has_only_small_pages.store(only, Relaxed);
    }

    pub fn signal_when_parent_ends(self) -> c_int {
        self.0.signal_when_parent_ends.load(Relaxed)
    }

    pub fn set_signal_when_parent_ends(self, signal: c_int) {
        self.0.signal_when_parent_ends.store(signal, Relaxed);
    }

    pub fn umask(self) -> u64 {
        self.0.umask.load(Relaxed)
    }

    pub fn change_umask(self, umask: u64) -> u64 {
        self.0.umask.swap(umask, Relaxed)
    }

    pub fn personality(self) -> u32 {
        self.0.personality.load(Relaxed)
    }

    pub fn set_personality(self, personality: u32) {
        self.0.personality.store(personality, Relaxed);
    }

    fn tasks(self) -> impl Iterator<Item = *mut Task> {
        [self.main_task()].into_iter().filter(|task| !task.is_null()).chain(self.threads())
    }

    pub fn with_tasks<T>(self, run: impl FnOnce(&mut dyn Iterator<Item = &Task>) -> T) -> T {
        let _tasks_stay = TASKS_STAY.lock();
        // SAFETY: a task leaves the table before it is freed, and that takes the lock.
        run(&mut self.tasks().map(|task| unsafe { &*task }))
    }

    pub fn nice(self, thread: Option<c_int>) -> Option<c_int> {
        let is_wanted = |task: &&Task| thread.is_none_or(|id| task.id == id);
        self.with_tasks(|tasks| tasks.filter(is_wanted).map(|task| task.nice).min())
    }

    pub fn set_nice(self, thread: Option<c_int>, nice: c_int) {
        let _tasks_stay = TASKS_STAY.lock();
        for task in self.tasks() {
            // SAFETY: a task leaves the table before it is freed, and that takes the lock.
            unsafe {
                if thread.is_none_or(|id| (*task).id == id) {
                    task::set_nice_of(task, nice);
                }
            }
        }
    }

    pub fn share_of(self, thread: c_int) -> Option<(Share, bool)> {
        self.with_tasks(|mut tasks| {
            Iterator::find(&mut tasks, |task| task.id == thread)
                .map(|task| (task.share, task.children_get_no_preference))
        })
    }

    pub fn set_share_of(self, thread: c_int, share: Share, children_get_no_preference: bool) {
        let _tasks_stay = TASKS_STAY.lock();
        for task in self.tasks() {
            // SAFETY: a task leaves the table before it is freed, and that takes the lock.
            unsafe {
                if (*task).id == thread {
                    task::set_share_of(task, share, children_get_no_preference);
                }
            }
        }
    }

    pub fn has_more_threads(self) -> bool {
        // SAFETY: a process keeps a thread in its list until the thread is freed.
        self.threads().any(|task| unsafe { task::is_alive(task) })
    }

    pub fn wake(self) {
        let _tasks_stay = TASKS_STAY.lock();
        // SAFETY: as in `with_tasks`.
        unsafe { task::wake(self.main_task()) };
    }

    pub fn kill_by(self, signal: c_int) {
        self.0.end_signal.store(signal, Relaxed);
        self.kill();
    }

    pub fn is_alive(self) -> bool {
        self.is_at(Stage::Alive)
    }

    pub fn kill(self) {
        if self.is_at(Stage::Alive) {
            self.0.is_killed.store(true, Release);
            // SAFETY: a process keeps its first task until it leaves the table.
            if let Some(main) = unsafe { self.main_task().as_mut() } {
                task::resume(main);
            }
            self.wake();
        }
    }
}

fn pointer(process: Option<Process>) -> *mut c_void {
    process.map_or(null_mut(), Process::as_ptr)
}

pub fn ended_at(place: usize) -> Option<Process> {
    PLACES.get(place).map(Process).filter(|process| process.is_at(Stage::Ended))
}
