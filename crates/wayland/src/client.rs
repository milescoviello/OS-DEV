use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::changes::Changes;
use crate::host::{End, Host, Memory};
use crate::objects::{Area, Content, Format, Input, Kind, Layout, Objects, Plane, Pool, Role, Surface};
use crate::popup::Positioner;
use crate::protocol::{self as event, Interface, Request};
use crate::text::Title;
use crate::wire::{Event, Id, NO_OBJECT, Token};

const DISPLAY: Id = 1;
const MOST_QUEUED: usize = 256 << 10;
pub const MOST_INCOMING: usize = 16 << 10;
const MOST_INPUT_OBJECTS: usize = 8;
const KEYMAP: &[u8] = concat!(include_str!("keymap.xkb"), "\0").as_bytes();

const GLOBALS: [(&str, u32, Interface); 13] = [
    ("wl_compositor", 4, Interface::Compositor),
    ("wl_subcompositor", 1, Interface::Subcompositor),
    ("wl_data_device_manager", 3, Interface::DataDeviceManager),
    ("wl_shm", 1, Interface::Shm),
    ("wl_output", 4, Interface::Output),
    ("wl_seat", 7, Interface::Seat),
    ("xdg_wm_base", 3, Interface::WmBase),
    ("xdg_activation_v1", 1, Interface::Activation),
    ("wl_drm", 2, Interface::Drm),
    ("zwp_linux_dmabuf_v1", 3, Interface::GraphicsBuffers),
    ("zwp_relative_pointer_manager_v1", 1, Interface::RelativePointers),
    ("zwp_pointer_constraints_v1", 1, Interface::PointerConstraints),
    ("zxdg_decoration_manager_v1", 1, Interface::Decorations),
];
const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");

#[derive(Clone, Copy)]
pub struct InputObject {
    pub id: Id,
    pub version: u32,
}

pub struct Commit {
    pub surface: Id,
    pub size: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Fill,
    WholeScreen,
    Restore,
    Hide,
    Move,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
    IsAsked,
    IsStuck,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Shape {
    size: [u32; 2],
    is_maximized: bool,
    is_fullscreen: bool,
}

pub const WINDOWS: usize = 8;

pub struct Window {
    pub surface: Id,
    pub changes: Changes,
    pub wish: Option<Wish>,
    shape: Shape,
    was_maximized: bool,
    is_on_output: bool,
}

impl Window {
    const NONE: Self = Self {
        surface: NO_OBJECT,
        changes: Changes::NONE,
        wish: None,
        shape: Shape { size: [0; 2], is_maximized: false, is_fullscreen: false },
        was_maximized: false,
        is_on_output: false,
    };
}

struct WaitingFrame {
    surface: Id,
    callback: Id,
}

struct Question {
    serial: u32,
    asked_at_ms: u64,
}

pub struct Client<M> {
    pub end: End,
    pub incoming: Vec<u8>,
    pub filled: usize,
    outgoing: Vec<u8>,
    pub objects: Objects<M>,
    serial: u32,
    pub windows: [Window; WINDOWS],
    output: Id,
    pub pointers: Vec<InputObject>,
    pub keyboards: Vec<InputObject>,
    pub under_pointer: Id,
    pub under_pointer_at: [i32; 2],
    pub has_pointer: bool,
    pub keyboard_on: Id,
    knows_tiles: bool,
    asks_for_frame: bool,
    title: Title,
    logged_commits: u32,
    waiting_frames: Vec<WaitingFrame>,
    popups_opened: u32,
    unanswered: Option<Question>,
}

pub struct Tokens(pub u32);

fn add_input_object(list: &mut Vec<InputObject>, id: Id, version: u32) {
    if let Some(known) = list.iter_mut().find(|known| known.id == id) {
        known.version = version;
    } else if id != NO_OBJECT && list.len() < MOST_INPUT_OBJECTS && list.try_reserve(1).is_ok() {
        list.push(InputObject { id, version });
    }
}

impl<M: Memory> Client<M> {
    pub fn new(end: End) -> Option<Self> {
        let mut incoming = Vec::new();
        incoming.try_reserve_exact(MOST_INCOMING).ok()?;
        incoming.resize(MOST_INCOMING, 0);
        Some(Self {
            end,
            incoming,
            filled: 0,
            outgoing: Vec::new(),
            objects: Objects::new(),
            serial: 0,
            windows: [const { Window::NONE }; WINDOWS],
            output: NO_OBJECT,
            pointers: Vec::new(),
            keyboards: Vec::new(),
            under_pointer: NO_OBJECT,
            under_pointer_at: [0, 0],
            has_pointer: false,
            keyboard_on: NO_OBJECT,
            knows_tiles: false,
            asks_for_frame: false,
            title: Title::EMPTY,
            logged_commits: 0,
            waiting_frames: Vec::new(),
            popups_opened: 0,
            unanswered: None,
        })
    }

    pub fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    pub fn shown(&self, index: usize) -> Option<Id> {
        let surface = self.windows[index].surface;
        if self.objects.surface(surface).is_some_and(|surface| surface.role == Some(Role::Toplevel)) {
            return self.objects.has_picture(surface).then_some(surface);
        }
        if index == 0 && !self.objects.has_toplevel() { self.objects.window() } else { None }
    }

    fn window_with(&self, surface: Id) -> Option<(usize, [i32; 2])> {
        (0..WINDOWS).find_map(|index| Some((index, self.objects.place_in(self.shown(index)?, surface)?)))
    }

    fn window_of_toplevel(&mut self, id: Id) -> Option<&mut Window> {
        let is_its = |surface: Id| self.objects.surface(surface).is_some_and(|surface| surface.role_object == id);
        let index = self.windows.iter().position(|window| is_its(window.surface))?;
        Some(&mut self.windows[index])
    }

    fn note_change_of(&mut self, surface: Id) {
        match self.window_with(surface) {
            Some((index, _)) => self.windows[index].changes.add_window(),
            None => self.windows.iter_mut().for_each(|window| window.changes.add_window()),
        }
    }

    fn role_of(&self, index: usize) -> Option<&Kind<M>> {
        let role = self.objects.surface(self.shown(index)?).map_or(NO_OBJECT, |surface| surface.role_object);
        self.objects.get(role)
    }

    pub fn app(&self, index: usize) -> &[u8] {
        if let Some(Kind::Toplevel { app, .. }) = self.role_of(index) { app.get() } else { b"" }
    }

    pub fn title(&self, index: usize) -> &[u8] {
        if self.shown(index).is_none() {
            return b"";
        }
        match self.role_of(index) {
            Some(Kind::Toplevel { title, .. }) if !title.is_empty() => title.get(),
            None if !self.title.is_empty() => self.title.get(),
            _ => b"Wayland client",
        }
    }

    pub fn flush(&mut self, host: &mut impl Host) {
        while !self.outgoing.is_empty() {
            match host.send(self.end, &self.outgoing) {
                0 => return,
                sent => drop(self.outgoing.drain(..sent)),
            }
        }
    }

    pub fn send(&mut self, host: &mut impl Host, event: Event) {
        let bytes = event.bytes();
        let has_room = self.outgoing.len() + bytes.len() <= MOST_QUEUED;
        if !has_room || self.outgoing.try_reserve(bytes.len()).is_err() {
            let queued = self.outgoing.len();
            return host.log(format_args!("[wl] {queued} bytes wait for client {}, so an event is lost", self.end));
        }
        self.outgoing.extend_from_slice(bytes);
        self.flush(host);
    }

    fn delete_id(&mut self, host: &mut impl Host, id: Id) {
        self.send(host, event::display::delete_id(DISPLAY, id));
    }

    fn post_error(&mut self, host: &mut impl Host, id: Id, message: &str) {
        const INVALID_FILE: u32 = 2;
        host.log(format_args!("[wl] protocol error on object {id}: {message}"));
        self.send(host, event::display::error(DISPLAY, id, INVALID_FILE, message));
    }

    pub fn answer_frame(&mut self, host: &mut impl Host, frame: Id, ms: u64) {
        self.send(host, event::callback::done(frame, ms as u32));
        self.delete_id(host, frame);
    }

    fn wait_until_shown(&mut self, host: &mut impl Host, surface: Id, frame: Id) {
        if self.waiting_frames.try_reserve(1).is_ok() {
            self.waiting_frames.push(WaitingFrame { surface, callback: frame });
        } else {
            self.answer_frame(host, frame, host.ms());
        }
    }

    /// A client that gets this answer at once draws more pictures than anybody can see.
    pub fn answer_frames(&mut self, host: &mut impl Host) {
        let ms = host.ms();
        let mut index = 0;
        while let Some(frame) = self.waiting_frames.get(index) {
            let window = self.window_with(frame.surface).map(|(window, _)| &self.windows[window]);
            if window.is_some_and(|window| !window.changes.is_empty()) {
                index += 1;
            } else {
                let callback = self.waiting_frames.remove(index).callback;
                self.answer_frame(host, callback, ms);
            }
        }
    }

    pub fn enter_output(&mut self, host: &mut impl Host) {
        for index in 0..WINDOWS {
            let Window { surface, is_on_output, .. } = self.windows[index];
            if surface != NO_OBJECT && self.output != NO_OBJECT && !is_on_output {
                self.windows[index].is_on_output = true;
                self.send(host, event::surface::enter(surface, self.output));
            }
        }
    }

    pub fn handle<H: Host<Memory = M>>(
        &mut self,
        host: &mut H,
        tokens: &mut Tokens,
        object: Id,
        opcode: u16,
        arguments: &[u8],
    ) -> Option<Commit> {
        let interface = match object {
            DISPLAY => Interface::Display,
            _ => self.objects.get(object).map_or(Interface::Unknown, Kind::interface),
        };
        let Some(request) = Request::read(interface, opcode, arguments) else {
            host.log(format_args!("[wl] client {}: no answer to request {opcode} of {interface:?} {object}", self.end));
            return None;
        };
        match request {
            Request::Ignored => {}
            Request::Destroy => self.destroy(host, object),
            Request::Sync(callback) => self.answer_frame(host, callback, 0),
            Request::GetRegistry(registry) => self.list_globals(host, registry),
            Request::Bind(name, interface, version, id) => {
                host.log(format_args!("[wl] client {} binds {} as {id}", self.end, interface.escape_ascii()));
                self.bind(host, name, version, id);
            }
            Request::CreateSurface(id) => self.create_surface(host, id),
            Request::CreateRegion(id) => drop(self.objects.add(id, Kind::Region(None))),
            Request::GetSubsurface(id, surface, parent) => self.create_subsurface(host, id, surface, parent),
            Request::SetPosition(x, y) => self.move_subsurface(object, [x, y]),
            Request::CreatePool(id, bytes) => self.create_pool(host, id, bytes),
            Request::CreateBuffer(id, start, width, height, row_bytes, format) => {
                self.create_buffer(host, object, id, [start, width, height, row_bytes, format]);
            }
            Request::CreateParameters(id) => drop(self.objects.add(id, Kind::BufferParameters(None))),
            Request::AddPlane(plane, start, row_bytes, (), ()) => self.add_plane(host, object, plane, start, row_bytes),
            Request::CreateNow(id, width, height, format, ()) => {
                self.create_graphics_buffer(host, object, id, [width, height, format]);
            }
            Request::CreateLater => self.send(host, event::buffer_parameters::failed(object)),
            Request::Resize(bytes) => self.resize_pool(host, object, bytes as usize),
            Request::Attach(buffer) => self.attach(object, buffer),
            Request::Damage(x, y, width, height) | Request::DamageBuffer(x, y, width, height) => {
                self.damage(object, Area { x, y, width, height });
            }
            Request::Frame(callback) => self.wait_for_frame(object, callback),
            Request::SetInputRegion(region) => self.set_input_region(object, region),
            Request::Commit => return self.commit(host, object),
            Request::Add(x, y, width, height) => self.add_to_region(object, Area { x, y, width, height }),
            Request::GetPointer(id) => self.create_pointer(object, id),
            Request::GetKeyboard(id) => self.create_keyboard(host, object, id),
            Request::GetRelativePointer(id, ()) => self.add_stateless(id, Interface::RelativePointer),
            Request::LockPointer(id, surface) => {
                host.log(format_args!("[wl] client {}: surface {surface} wants to hold the pointer", self.end));
                self.objects.add(id, Kind::PointerLock { surface, is_active: false });
            }
            Request::ConfinePointer(id) => self.add_stateless(id, Interface::PointerConfinement),
            Request::SetCursor((), surface) => self.give_role(host, surface, Role::Cursor, object),
            Request::CreateDataSource(id) => self.add_stateless(id, Interface::DataSource),
            Request::GetDataDevice(id, ()) => self.add_stateless(id, Interface::DataDevice),
            Request::CreatePositioner(id) => drop(self.objects.add(id, Kind::Positioner(Box::default()))),
            Request::GetXdgSurface(id, surface) => drop(self.objects.add(id, Kind::XdgSurface { surface })),
            Request::SetSize(width, height) => self.set_positioner(object, |it| it.size = [width, height]),
            Request::SetAnchorArea(x, y, width, height) => {
                self.set_positioner(object, |it| it.anchor_area = Area { x, y, width, height });
            }
            Request::SetAnchor(edges) => self.set_positioner(object, |it| it.anchor = edges),
            Request::SetGravity(edges) => self.set_positioner(object, |it| it.gravity = edges),
            Request::SetAdjustment(ways) => self.set_positioner(object, |it| it.adjustment = ways),
            Request::SetOffset(x, y) => self.set_positioner(object, |it| it.offset = [x, y]),
            Request::SetWindowArea(x, y, width, height) => self.set_window_area(object, Area { x, y, width, height }),
            Request::GetToplevel(id) => self.create_toplevel(host, object, id),
            Request::GetPopup(id, parent, positioner) => self.create_popup(host, object, id, parent, positioner),
            Request::Reposition(positioner, token) => {
                self.send(host, event::popup::repositioned(object, token));
                self.place_popup(host, object, positioner);
            }
            Request::SetTitle(title) => self.set_title(host, object, title),
            Request::SetApp(name) => {
                if let Some(Kind::Toplevel { app, .. }) = self.objects.get_mut(object) {
                    *app = Title::new(name);
                }
            }
            Request::StartMove((), ()) => self.wish_for(object, Wish::Move),
            Request::SetMinimized => self.wish_for(object, Wish::Hide),
            Request::SetMaximized => self.wish_for(object, Wish::Fill),
            Request::UnsetMaximized => self.wish_for(object, Wish::Restore),
            Request::SetFullscreen(()) => self.set_fullscreen(host, object, true),
            Request::UnsetFullscreen => self.set_fullscreen(host, object, false),
            Request::Pong(serial) => {
                self.unanswered = self.unanswered.take().filter(|question| question.serial != serial);
            }
            Request::GetDecoration(id, ()) => {
                self.asks_for_frame = true;
                self.add_stateless(id, Interface::Decoration);
                self.draw_frame_here(host, id);
            }
            Request::WishForFrame(()) | Request::ForgetWish => {
                self.draw_frame_here(host, object);
                (0..WINDOWS).for_each(|index| self.tell_shape(host, index));
            }
            Request::GetToken(id) => self.add_stateless(id, Interface::ActivationToken),
            Request::Activate(()) if self.keyboard_on == NO_OBJECT => self.enter_keyboard(host, 0),
            Request::Activate(()) => {}
            Request::CommitToken => self.send_token(host, tokens, object),
        }
        None
    }

    /// The window manager puts a title and a border around every window, so a second one would be too much.
    fn draw_frame_here(&mut self, host: &mut impl Host, id: Id) {
        const BY_THE_SERVER: u32 = 2;
        self.send(host, event::decoration::configure(id, BY_THE_SERVER));
    }

    fn add_stateless(&mut self, id: Id, interface: Interface) {
        self.objects.add(id, Kind::Stateless(interface));
    }

    fn list_globals(&mut self, host: &mut impl Host, registry: Id) {
        self.objects.add(registry, Kind::Stateless(Interface::Registry));
        for ((interface, version, kind), name) in GLOBALS.into_iter().zip(1..) {
            let needs_card = matches!(kind, Interface::Drm | Interface::GraphicsBuffers);
            if !needs_card || host.buffer_layout().is_some() {
                self.send(host, event::registry::global(registry, name, interface, version));
            }
        }
    }

    fn bind(&mut self, host: &mut impl Host, name: u32, version: u32, id: Id) {
        let global = (name as usize).checked_sub(1).and_then(|index| GLOBALS.get(index));
        let interface = global.map_or(Interface::Unknown, |&(_, _, interface)| interface);
        let kind = match interface {
            Interface::Seat => Kind::Seat { version: version.max(1) },
            _ => Kind::Stateless(interface),
        };
        self.objects.add(id, kind);
        match interface {
            Interface::Drm => self.describe_render_node(host, id, version),
            Interface::GraphicsBuffers => self.list_buffer_formats(host, id, version),
            Interface::Output => self.describe_output(host, id, version),
            Interface::Seat => {
                const POINTER_AND_KEYBOARD: u32 = 3;
                self.send(host, event::seat::capabilities(id, POINTER_AND_KEYBOARD));
                if version >= 2 {
                    self.send(host, event::seat::name(id, "osdev-seat0"));
                }
            }
            Interface::WmBase => self.knows_tiles = version >= 2,
            Interface::Shm => {
                self.send(host, event::shm::format(id, Format::Argb as u32));
                self.send(host, event::shm::format(id, Format::Xrgb as u32));
            }
            _ => {}
        }
    }

    fn describe_render_node(&mut self, host: &mut impl Host, id: Id, version: u32) {
        const PRIME: u32 = 1;
        self.send(host, event::drm::device(id, "/dev/dri/renderD128"));
        self.send(host, event::drm::format(id, ARGB8888));
        self.send(host, event::drm::format(id, XRGB8888));
        if version >= 2 {
            self.send(host, event::drm::capabilities(id, PRIME));
        }
    }

    fn list_buffer_formats(&mut self, host: &mut impl Host, id: Id, version: u32) {
        let Some([high, low]) = host.buffer_layout() else { return };
        for format in [ARGB8888, XRGB8888] {
            self.send(host, event::graphics_buffers::format(id, format));
            if version >= 3 {
                self.send(host, event::graphics_buffers::modifier(id, format, high, low));
            }
        }
    }

    fn add_plane<H: Host<Memory = M>>(&mut self, host: &mut H, id: Id, plane: u32, start: u32, row_bytes: u32) {
        let memory = host.take_graphics_buffer(self.end);
        if plane != 0 || memory.is_none() {
            host.log(format_args!("[wl] plane {plane} of {id} is not a buffer of the graphics card"));
        }
        if plane == 0
            && let Some(Kind::BufferParameters(first)) = self.objects.get_mut(id)
        {
            *first = memory.map(|memory| Plane { memory, start, row_bytes });
        }
    }

    fn create_graphics_buffer(&mut self, host: &mut impl Host, parameters: Id, id: Id, numbers: [u32; 3]) {
        let [width, height, format] = numbers;
        let Some(Kind::BufferParameters(plane)) = self.objects.get_mut(parameters) else { return };
        let content = plane.take().and_then(|Plane { memory, start, row_bytes }| {
            let format = match format {
                ARGB8888 => Format::Argb,
                XRGB8888 => Format::Xrgb,
                _ => return None,
            };
            let layout = Layout::new([start, width, height, row_bytes, format as u32], memory.bytes())?;
            Some(Content { memory, layout })
        });
        if content.is_none() {
            const NOT_POSSIBLE: u32 = 7;
            host.log(format_args!("[wl] refusing graphics buffer {id}: {width}x{height}, format {format:#x}"));
            return self.send(host, event::display::error(DISPLAY, parameters, NOT_POSSIBLE, "no such buffer"));
        }
        self.objects.add(id, Kind::Buffer(content));
    }

    fn describe_output(&mut self, host: &mut impl Host, id: Id, version: u32) {
        const CURRENT_AND_PREFERRED: u32 = 3;
        const REFRESH_MHZ: u32 = 60_000;
        const PIXELS_PER_MM: u32 = 4;
        self.output = id;
        let [width, height] = host.screen_size();
        let size_mm = [width, height].map(|size| size / PIXELS_PER_MM);
        self.send(host, event::output::geometry(id, [0, 0], size_mm, 0, "OS-DEV", "Framebuffer", 0));
        self.send(host, event::output::mode(id, CURRENT_AND_PREFERRED, width, height, REFRESH_MHZ));
        if version >= 2 {
            self.send(host, event::output::scale(id, 1));
        }
        if version >= 4 {
            self.send(host, event::output::name(id, "OSDEV-1"));
            self.send(host, event::output::description(id, "OS-DEV built-in display"));
        }
        if version >= 2 {
            self.send(host, event::output::done(id));
        }
    }

    fn create_surface(&mut self, host: &mut impl Host, id: Id) {
        self.objects.add(id, Kind::Surface(Box::new(Surface::new())));
        if self.windows[0].surface == NO_OBJECT {
            self.windows[0].surface = id;
        }
        host.log(format_args!("[wl] surface {id} created (client ep {})", self.end));
    }

    fn give_role(&mut self, host: &mut impl Host, id: Id, role: Role, role_object: Id) {
        let Some(surface) = self.objects.surface_mut(id) else { return };
        if let Some(before) = surface.role.filter(|&before| before != role) {
            return host.log(format_args!("[wl] surface {id} is a {before:?} and cannot be a {role:?} too"));
        }
        surface.role = Some(role);
        surface.role_object = role_object;
        host.log(format_args!("[wl] surface {id} is a {role:?} (role object {role_object})"));
    }

    fn create_subsurface(&mut self, host: &mut impl Host, id: Id, surface: Id, parent: Id) {
        if !self.objects.add(id, Kind::Subsurface { surface }) {
            return;
        }
        self.give_role(host, surface, Role::Subsurface, id);
        if let Some(child) = self.objects.surface_mut(surface) {
            child.parent = parent;
            child.place = [0, 0];
        }
        host.log(format_args!("[wl] subsurface {id}: surface {surface} is now a child of surface {parent}"));
    }

    fn move_subsurface(&mut self, id: Id, place: [i32; 2]) {
        let Some(&Kind::Subsurface { surface }) = self.objects.get(id) else { return };
        if let Some(child) = self.objects.surface_mut(surface)
            && core::mem::replace(&mut child.place, place) != place
        {
            self.note_change_of(surface);
        }
    }

    fn create_pool<H: Host<Memory = M>>(&mut self, host: &mut H, id: Id, bytes: u32) {
        let memory = host.take_memory(self.end);
        let bytes = memory.as_ref().map(|memory| memory.bytes().min(bytes as usize));
        match bytes {
            Some(bytes) => host.log(format_args!("[wl] shm pool {id}: {bytes} bytes of the client's own memory")),
            None => host.log(format_args!("[wl] shm pool {id}: no memory came with it")),
        }
        self.objects.add(id, Kind::Pool(Pool { memory, bytes: bytes.unwrap_or(0) }));
    }

    fn resize_pool(&mut self, host: &mut impl Host, id: Id, wanted: usize) {
        let Some(Kind::Pool(pool)) = self.objects.get_mut(id) else { return };
        if wanted <= pool.bytes {
            return self.post_error(host, id, "wl_shm_pool.resize can only make a pool bigger");
        }
        let room = pool.memory.as_ref().map_or(0, |memory| memory.room().max(pool.bytes));
        if wanted > room {
            return self.post_error(host, id, "the file behind this pool is smaller than the requested size");
        }
        pool.bytes = wanted;
        host.log(format_args!("[wl] shm pool {id}: resized to {wanted} bytes"));
    }

    fn create_buffer(&mut self, host: &mut impl Host, pool: Id, id: Id, numbers: [u32; 5]) {
        let Some(Kind::Pool(pool)) = self.objects.get(pool) else { return };
        let layout = Layout::new(numbers, pool.bytes);
        if layout.is_none() {
            host.log(format_args!("[wl] refusing buffer {id}: {numbers:?} in a pool of {} bytes", pool.bytes));
        }
        let content = pool.memory.clone().zip(layout).map(|(memory, layout)| Content { memory, layout });
        self.objects.add(id, Kind::Buffer(content));
    }

    fn attach(&mut self, id: Id, buffer: Id) {
        if let Some(surface) = self.objects.surface_mut(id) {
            surface.attached = buffer;
            surface.is_newly_attached = true;
        }
    }

    fn wait_for_frame(&mut self, id: Id, callback: Id) {
        if let Some(surface) = self.objects.surface_mut(id) {
            surface.frame = callback;
        }
    }

    fn set_input_region(&mut self, id: Id, region: Option<Id>) {
        let input = match region.map(|region| self.objects.get(region)) {
            None => Input::Everywhere,
            Some(Some(Kind::Region(Some(area)))) => Input::Inside(*area),
            Some(_) => Input::Nowhere,
        };
        if let Some(surface) = self.objects.surface_mut(id) {
            surface.input = input;
        }
    }

    fn add_to_region(&mut self, id: Id, area: Area) {
        if let Some(Kind::Region(whole)) = self.objects.get_mut(id)
            && area.width > 0
            && area.height > 0
        {
            *whole = Some(whole.map_or(area, |whole| whole.around(area)));
        }
    }

    fn damage(&mut self, id: Id, area: Area) {
        const FAR: i32 = 1 << 24;
        const EVERYWHERE: Area = Area { x: -FAR, y: -FAR, width: 2 * FAR, height: 2 * FAR };
        if let Some(surface) = self.objects.surface_mut(id) {
            let area = area.and(EVERYWHERE);
            let before = surface.damage;
            surface.damage = if before.is_empty() { area } else { before.around(area) };
        }
    }

    fn give_back(&mut self, host: &mut impl Host, buffer: Id) {
        let is_buffer = matches!(self.objects.get(buffer), Some(Kind::Buffer(_)));
        if is_buffer && !self.objects.surfaces().any(|(_, surface)| surface.shown_buffer == buffer) {
            self.send(host, event::buffer::release(buffer));
        }
    }

    fn commit(&mut self, host: &mut impl Host, id: Id) -> Option<Commit> {
        let surface = self.objects.surface_mut(id)?;
        let frame = core::mem::replace(&mut surface.frame, NO_OBJECT);
        let damage = core::mem::replace(&mut surface.damage, Area::EMPTY);
        let size_before = surface.size();
        if core::mem::replace(&mut surface.is_newly_attached, false) {
            self.show_attached(host, id);
        }
        if frame != NO_OBJECT {
            self.wait_until_shown(host, id, frame);
        }
        let size = self.objects.surface(id)?.size();
        if size != size_before {
            self.note_change_of(id);
        } else if let Some(((window, place), [width, height])) = self.window_with(id).zip(size) {
            let whole = Area { x: 0, y: 0, width: width as i32, height: height as i32 };
            self.windows[window].changes.add(damage.and(whole).moved_by(place));
        }
        size.map(|size| Commit { surface: id, size })
    }

    fn show_attached(&mut self, host: &mut impl Host, id: Id) {
        let Some(surface) = self.objects.surface(id) else { return };
        let attached = surface.attached;
        let content = match self.objects.get(attached) {
            Some(Kind::Buffer(Some(content))) => Some(content.clone()),
            _ if attached == NO_OBJECT => None,
            _ => return host.log(format_args!("[wl] commit: surface {id} has no usable buffer {attached}")),
        };
        let is_copied = content.as_ref().is_some_and(|content| content.memory.is_a_copy());
        if let Some(content) = &content {
            content.memory.fetch(&content.layout);
            self.log_commit(host, id, content);
        }
        let Some(surface) = self.objects.surface_mut(id) else { return };
        surface.content = content;
        let before = core::mem::replace(&mut surface.shown_buffer, if is_copied { NO_OBJECT } else { attached });
        if before != attached {
            self.give_back(host, before);
        }
        if is_copied {
            self.give_back(host, attached);
        }
    }

    fn log_commit(&mut self, host: &mut impl Host, id: Id, content: &Content<M>) {
        const MOST_LOGGED: u32 = 8;
        if self.logged_commits < MOST_LOGGED {
            self.logged_commits += 1;
            let Layout { start, width, height, row_bytes, format } = content.layout;
            host.log(format_args!(
                "[wl] commit: {width}x{height} stride {row_bytes} {format:?} -> first 0x{:08x} (surface {id})",
                content.memory.word(start)
            ));
        }
    }

    fn create_pointer(&mut self, seat: Id, id: Id) {
        let Some(&Kind::Seat { version }) = self.objects.get(seat) else { return };
        self.add_stateless(id, Interface::Pointer);
        add_input_object(&mut self.pointers, id, version);
    }

    fn create_keyboard(&mut self, host: &mut impl Host, seat: Id, id: Id) {
        const XKB_V1: u32 = 1;
        const REPEATS_PER_SECOND: i32 = 25;
        const REPEAT_AFTER_MS: i32 = 400;
        let Some(&Kind::Seat { version }) = self.objects.get(seat) else { return };
        self.add_stateless(id, Interface::Keyboard);
        add_input_object(&mut self.keyboards, id, version);
        if host.give_memory(self.end, "osdev-keymap", KEYMAP) {
            self.send(host, event::keyboard::keymap(id, XKB_V1, KEYMAP.len() as u32));
            host.log(format_args!("[wl] sent xkb keymap ({} bytes) as a memfd", KEYMAP.len()));
        } else {
            host.log(format_args!("[wl] could not hand over the keymap"));
        }
        if version >= 4 {
            self.send(host, event::keyboard::repeat_info(id, REPEATS_PER_SECOND, REPEAT_AFTER_MS));
        }
    }

    fn set_positioner(&mut self, id: Id, set: impl FnOnce(&mut Positioner)) {
        if let Some(Kind::Positioner(positioner)) = self.objects.get_mut(id) {
            set(positioner);
        }
    }

    fn set_window_area(&mut self, xdg_surface: Id, area: Area) {
        let Some(&Kind::XdgSurface { surface: id }) = self.objects.get(xdg_surface) else { return };
        let Some(surface) = self.objects.surface_mut(id) else { return };
        if surface.window_area.replace(area) != Some(area) {
            self.note_change_of(id);
        }
    }

    fn configure_toplevel(&mut self, host: &mut impl Host, shape: Shape, id: Id, xdg_surface: Id) {
        const MAXIMIZED: u32 = 1;
        const FULLSCREEN: u32 = 2;
        const ACTIVATED: u32 = 4;
        const TILED: [u32; 4] = [5, 6, 7, 8];
        let Shape { size: [width, height], is_maximized, is_fullscreen } = shape;
        let states: &[u32] = match (is_maximized, is_fullscreen) {
            (_, true) => &[FULLSCREEN, ACTIVATED],
            (true, false) => &[MAXIMIZED, ACTIVATED],
            // A tiled window comes without a shadow, which the window manager draws around every window.
            (false, false) if self.knows_tiles && !self.asks_for_frame => {
                &[ACTIVATED, TILED[0], TILED[1], TILED[2], TILED[3]]
            }
            (false, false) => &[ACTIVATED],
        };
        self.send(host, event::toplevel::configure(id, width, height, states));
        let serial = self.next_serial();
        self.send(host, event::xdg_surface::configure(xdg_surface, serial));
    }

    fn create_toplevel(&mut self, host: &mut impl Host, xdg_surface: Id, id: Id) {
        let Some(&Kind::XdgSurface { surface }) = self.objects.get(xdg_surface) else { return };
        self.objects.add(id, Kind::Toplevel { xdg_surface, title: Title::EMPTY, app: Title::EMPTY });
        self.give_role(host, surface, Role::Toplevel, id);
        if surface != NO_OBJECT {
            self.open_window(host, surface);
        }
        self.configure_toplevel(host, Shape::default(), id, xdg_surface);
    }

    fn open_window(&mut self, host: &mut impl Host, surface: Id) {
        let is_toplevel = |id: Id| {
            let role = self.objects.surface(id).and_then(|surface| surface.role);
            id != surface && role == Some(Role::Toplevel)
        };
        let own = self.windows.iter().position(|window| window.surface == surface);
        let free = self.windows.iter().position(|window| !is_toplevel(window.surface));
        match own.or(free) {
            Some(index) => self.windows[index] = Window { surface, ..Window::NONE },
            None => host.log(format_args!("[wl] client {}: no room for another window", self.end)),
        }
    }

    /// The toolkits that draw a title themselves say where their window is within the picture. Simple clients do not, and
    /// would have no title at all.
    pub fn own_window_area(&self, index: usize) -> Option<Area> {
        self.objects.surface(self.windows[index].surface)?.window_area.filter(|_| !self.asks_for_frame)
    }

    pub fn origin(&self, index: usize) -> [i32; 2] {
        self.own_window_area(index).map_or([0, 0], |area| [area.x, area.y])
    }

    fn wish_for(&mut self, toplevel: Id, wish: Wish) {
        if let Some(window) = self.window_of_toplevel(toplevel) {
            window.wish = Some(wish);
        }
    }

    fn set_fullscreen(&mut self, host: &mut impl Host, toplevel: Id, is_fullscreen: bool) {
        let Some(window) = self.window_of_toplevel(toplevel) else { return };
        window.shape.is_fullscreen = is_fullscreen;
        if is_fullscreen {
            window.was_maximized = window.shape.is_maximized;
            window.wish = Some(Wish::WholeScreen);
        } else {
            window.wish = Some(if window.was_maximized { Wish::Fill } else { Wish::Restore });
        }
        let shape = window.shape;
        if let Some(&Kind::Toplevel { xdg_surface, .. }) = self.objects.get(toplevel) {
            self.configure_toplevel(host, shape, toplevel, xdg_surface);
        }
    }

    fn toplevel_of(&self, index: usize) -> Option<(Id, Id)> {
        let id = self.objects.surface(self.windows[index].surface)?.role_object;
        match self.objects.get(id) {
            Some(&Kind::Toplevel { xdg_surface, .. }) => Some((id, xdg_surface)),
            _ => None,
        }
    }

    fn tell_shape(&mut self, host: &mut impl Host, index: usize) {
        if let Some((id, xdg_surface)) = self.toplevel_of(index) {
            self.configure_toplevel(host, self.windows[index].shape, id, xdg_surface);
        }
    }

    pub fn set_size(&mut self, host: &mut impl Host, index: usize, size: [u32; 2], is_maximized: bool) {
        let shape = Shape { size, is_maximized, ..self.windows[index].shape };
        if core::mem::replace(&mut self.windows[index].shape, shape) != shape {
            self.tell_shape(host, index);
        }
    }

    /// A program that has not even said that it is alive since the last time will not close anything.
    pub fn close(&mut self, host: &mut impl Host, index: usize) -> Closing {
        const TIME_TO_ANSWER_MS: u64 = 2000;
        let (now, is_shell) = (host.ms(), |kind: &Kind<M>| matches!(kind, Kind::Stateless(Interface::WmBase)));
        if self.unanswered.as_ref().is_some_and(|question| now - question.asked_at_ms > TIME_TO_ANSWER_MS) {
            return Closing::IsStuck;
        }
        let shell = self.objects.iter().find(|object| is_shell(&object.kind)).map(|object| object.id);
        let Some((shell, (toplevel, _))) = shell.zip(self.toplevel_of(index)) else { return Closing::IsStuck };
        self.send(host, event::toplevel::close(toplevel));
        if self.unanswered.is_none() {
            let serial = self.next_serial();
            self.unanswered = Some(Question { serial, asked_at_ms: now });
            self.send(host, event::wm_base::ping(shell, serial));
        }
        Closing::IsAsked
    }

    fn create_popup(&mut self, host: &mut impl Host, xdg_surface: Id, id: Id, parent: Id, positioner: Id) {
        let Some(&Kind::XdgSurface { surface }) = self.objects.get(xdg_surface) else { return };
        self.popups_opened += 1;
        if !self.objects.add(id, Kind::Popup { xdg_surface, order: self.popups_opened, is_told_to_close: false }) {
            return;
        }
        self.give_role(host, surface, Role::Popup, id);
        let parent = match self.objects.get(parent) {
            Some(&Kind::XdgSurface { surface }) => surface,
            _ => NO_OBJECT,
        };
        if let Some(popup) = self.objects.surface_mut(surface).filter(|popup| popup.role == Some(Role::Popup)) {
            popup.parent = parent;
        }
        self.place_popup(host, id, positioner);
    }

    fn room_around(&self, parent: Id) -> Option<Area> {
        let (window, [x, y]) = self.window_with(parent)?;
        let [width, height] = self.objects.surface(self.shown(window)?)?.size()?;
        let [left, top] = self.objects.surface(parent)?.width_of_shadow();
        let whole = Area { x: 0, y: 0, width: width as i32, height: height as i32 };
        let whole = self.own_window_area(window).unwrap_or(whole);
        Some(whole.moved_by([x, y].map(i32::wrapping_neg)).moved_by([left, top].map(i32::wrapping_neg)))
    }

    fn place_popup(&mut self, host: &mut impl Host, id: Id, positioner: Id) {
        let Some(&Kind::Popup { xdg_surface, .. }) = self.objects.get(id) else { return };
        let Some(&Kind::XdgSurface { surface }) = self.objects.get(xdg_surface) else { return };
        let positioner = match self.objects.get(positioner) {
            Some(Kind::Positioner(positioner)) => **positioner,
            _ => Positioner::default(),
        };
        let parent = self.objects.surface(surface).map_or(NO_OBJECT, |popup| popup.parent);
        let room = self.room_around(parent).unwrap_or(positioner.anchor_area);
        let Area { x, y, width, height } = positioner.place_in(room);
        let [left, top] = self.objects.surface(parent).map_or([0, 0], |parent| parent.width_of_shadow());
        if let Some(popup) = self.objects.surface_mut(surface) {
            popup.place = [x.wrapping_add(left), y.wrapping_add(top)];
        }
        self.note_change_of(surface);
        self.send(host, event::popup::configure(id, [x, y], [width, height]));
        let serial = self.next_serial();
        self.send(host, event::xdg_surface::configure(xdg_surface, serial));
    }

    pub fn close_popups(&mut self, host: &mut impl Host) {
        while let Some(popup) = self.objects.take_newest_open_popup() {
            self.send(host, event::popup::popup_done(popup));
        }
    }

    fn set_title(&mut self, host: &mut impl Host, id: Id, text: &[u8]) {
        let Some((_, text)) = text.split_last() else { return };
        self.title = Title::new(text);
        if let Some(Kind::Toplevel { title, .. }) = self.objects.get_mut(id) {
            *title = self.title;
        }
        if let Some(window) = self.window_of_toplevel(id) {
            window.changes.add_window();
        }
        host.log(format_args!("[wl] toplevel title: \"{}\"", self.title.get().escape_ascii()));
    }

    fn send_token(&mut self, host: &mut impl Host, tokens: &mut Tokens, id: Id) {
        tokens.0 = tokens.0.wrapping_add(1);
        self.send(host, event::activation_token::done(id, Token(tokens.0)));
    }

    fn destroy(&mut self, host: &mut impl Host, id: Id) {
        let Some(kind) = self.objects.get(id) else { return };
        let with_role = self.objects.surface_with_role(kind);
        match kind.interface() {
            Interface::Surface => self.forget_surface(host, id),
            Interface::Buffer => self.forget_buffer(id),
            Interface::Pointer => {
                self.pointers.retain(|pointer| pointer.id != id);
                self.has_pointer &= !self.pointers.is_empty();
            }
            Interface::Keyboard => {
                self.keyboards.retain(|keyboard| keyboard.id != id);
                if self.keyboards.is_empty() {
                    self.keyboard_on = NO_OBJECT;
                }
            }
            _ => {}
        }
        if let Some(id_of_surface) = with_role {
            self.note_change_of(id_of_surface);
        }
        if let Some((id_of_surface, surface)) = with_role.and_then(|id| Some((id, self.objects.surface_mut(id)?))) {
            if surface.role_object == NO_OBJECT || surface.role_object == id {
                surface.role = None;
                surface.role_object = NO_OBJECT;
            }
            surface.content = None;
            let buffer = core::mem::replace(&mut surface.shown_buffer, NO_OBJECT);
            let has_role = surface.role.is_some();
            self.give_back(host, buffer);
            if !has_role {
                self.forget_window(id_of_surface);
            }
        }
        self.objects.remove(id);
        self.delete_id(host, id);
    }

    fn forget_surface(&mut self, host: &mut impl Host, id: Id) {
        self.note_change_of(id);
        if let Some(surface) = self.objects.surface_mut(id) {
            let buffer = core::mem::replace(&mut surface.shown_buffer, NO_OBJECT);
            self.give_back(host, buffer);
        }
        self.forget_window(id);
        if self.under_pointer == id {
            self.under_pointer = NO_OBJECT;
            self.has_pointer = false;
        }
    }

    fn forget_window(&mut self, surface: Id) {
        for window in self.windows.iter_mut().filter(|window| window.surface == surface) {
            *window = Window::NONE;
        }
        if self.keyboard_on == surface {
            self.keyboard_on = NO_OBJECT;
        }
    }

    fn forget_buffer(&mut self, id: Id) {
        for surface in self.objects.surfaces_mut() {
            if surface.attached == id {
                surface.attached = NO_OBJECT;
                surface.is_newly_attached = false;
            }
            if surface.shown_buffer == id {
                surface.shown_buffer = NO_OBJECT;
            }
        }
    }
}

impl Layout {
    fn new([start, width, height, row_bytes, format]: [u32; 5], pool_bytes: usize) -> Option<Self> {
        const LARGEST: u32 = 16384;
        const PIXEL: u64 = 4;
        let format = match format {
            0 => Format::Argb,
            1 => Format::Xrgb,
            _ => return None,
        };
        let is_size_right = (1..=LARGEST).contains(&width) && (1..=LARGEST).contains(&height);
        let end = u64::from(start) + u64::from(row_bytes) * u64::from(height);
        let fits = u64::from(row_bytes) >= u64::from(width) * PIXEL && end <= pool_bytes as u64;
        (is_size_right && fits).then_some(Self { start: start as usize, width, height, row_bytes, format })
    }
}
