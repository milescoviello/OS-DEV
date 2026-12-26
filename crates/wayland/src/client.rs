use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::host::{End, Host, Memory};
use crate::objects::{Area, Content, Format, Input, Kind, Layout, Objects, Plane, Pool, Role, Surface};
use crate::protocol::{self as event, Interface, Request};
use crate::text::Title;
use crate::wire::{Event, Id, NO_OBJECT, Token};

const DISPLAY: Id = 1;
const MOST_QUEUED: usize = 256 << 10;
pub const MOST_INCOMING: usize = 16 << 10;
const MOST_INPUT_OBJECTS: usize = 8;
const KEYMAP: &[u8] = concat!(include_str!("keymap.xkb"), "\0").as_bytes();

const GLOBALS: [(&str, u32, Interface); 12] = [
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

pub struct Client<M> {
    pub end: End,
    pub incoming: Vec<u8>,
    pub filled: usize,
    outgoing: Vec<u8>,
    pub objects: Objects<M>,
    registry: Id,
    serial: u32,
    pub window: Id,
    output: Id,
    window_on_output: Id,
    pub pointers: Vec<InputObject>,
    pub keyboards: Vec<InputObject>,
    pub under_pointer: Id,
    pub under_pointer_at: [i32; 2],
    pub has_pointer: bool,
    pub has_keyboard: bool,
    title: Title,
    logged_commits: u32,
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
            registry: NO_OBJECT,
            serial: 0,
            window: NO_OBJECT,
            output: NO_OBJECT,
            window_on_output: NO_OBJECT,
            pointers: Vec::new(),
            keyboards: Vec::new(),
            under_pointer: NO_OBJECT,
            under_pointer_at: [0, 0],
            has_pointer: false,
            has_keyboard: false,
            title: Title::EMPTY,
            logged_commits: 0,
        })
    }

    pub fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    pub fn title(&self) -> &[u8] {
        let Some(window) = self.objects.window() else { return b"" };
        let role = self.objects.surface(window).map_or(NO_OBJECT, |surface| surface.role_object);
        match self.objects.get(role) {
            Some(Kind::Toplevel { title, .. }) if !title.is_empty() => title.get(),
            _ if !self.title.is_empty() => self.title.get(),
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

    fn take_frame(&mut self) -> Option<Id> {
        let mut frames = self.objects.surfaces_mut().map(|surface| &mut surface.frame);
        frames.find(|frame| **frame != NO_OBJECT).map(|frame| core::mem::replace(frame, NO_OBJECT))
    }

    pub fn answer_frames(&mut self, host: &mut impl Host) {
        let ms = host.ms();
        while let Some(frame) = self.take_frame() {
            self.answer_frame(host, frame, ms);
        }
    }

    pub fn enter_output(&mut self, host: &mut impl Host) {
        let is_new = self.window != self.window_on_output;
        if self.window != NO_OBJECT && self.output != NO_OBJECT && is_new {
            self.window_on_output = self.window;
            self.send(host, event::surface::enter(self.window, self.output));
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
            _ if object == self.registry && object != NO_OBJECT && opcode == 0 => Interface::Registry,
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
            Request::CreatePositioner(id) => drop(self.objects.add(id, Kind::Positioner { size: [0, 0] })),
            Request::GetXdgSurface(id, surface) => drop(self.objects.add(id, Kind::XdgSurface { surface })),
            Request::SetSize(width, height) => self.set_positioner(object, [width, height]),
            Request::GetToplevel(id) => self.create_toplevel(host, object, id),
            Request::GetPopup(id, (), positioner) => self.create_popup(host, object, id, positioner),
            Request::SetTitle(title) => self.set_title(host, object, title),
            Request::SetMaximized => self.configure_maximized(host, object, true),
            Request::UnsetMaximized => self.configure_maximized(host, object, false),
            Request::GetToken(id) => self.add_stateless(id, Interface::ActivationToken),
            Request::Activate(()) => self.enter_keyboard(host),
            Request::CommitToken => self.send_token(host, tokens, object),
        }
        None
    }

    fn add_stateless(&mut self, id: Id, interface: Interface) {
        self.objects.add(id, Kind::Stateless(interface));
    }

    fn list_globals(&mut self, host: &mut impl Host, registry: Id) {
        self.registry = registry;
        for ((interface, version, kind), name) in GLOBALS.into_iter().zip(1..) {
            let needs_card = matches!(kind, Interface::Drm | Interface::GraphicsBuffers);
            if !needs_card || host.has_render_node() {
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
            Interface::Drm => self.describe_render_node(host, id),
            Interface::GraphicsBuffers => self.list_buffer_formats(host, id),
            Interface::Output => self.describe_output(host, id, version),
            Interface::Seat => {
                const POINTER_AND_KEYBOARD: u32 = 3;
                self.send(host, event::seat::capabilities(id, POINTER_AND_KEYBOARD));
                if version >= 2 {
                    self.send(host, event::seat::name(id, "osdev-seat0"));
                }
            }
            Interface::Shm => {
                self.send(host, event::shm::format(id, Format::Argb as u32));
                self.send(host, event::shm::format(id, Format::Xrgb as u32));
            }
            _ => {}
        }
    }

    fn describe_render_node(&mut self, host: &mut impl Host, id: Id) {
        const PRIME: u32 = 1;
        self.send(host, event::drm::device(id, "/dev/dri/renderD128"));
        self.send(host, event::drm::format(id, ARGB8888));
        self.send(host, event::drm::format(id, XRGB8888));
        self.send(host, event::drm::capabilities(id, PRIME));
    }

    fn list_buffer_formats(&mut self, host: &mut impl Host, id: Id) {
        const ANY_LAYOUT_OF_THE_DRIVER: [u32; 2] = [0x00FF_FFFF, 0xFFFF_FFFF];
        let [high, low] = ANY_LAYOUT_OF_THE_DRIVER;
        for format in [ARGB8888, XRGB8888] {
            self.send(host, event::graphics_buffers::format(id, format));
            self.send(host, event::graphics_buffers::modifier(id, format, high, low));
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
        self.send(host, event::output::scale(id, 1));
        if version >= 4 {
            self.send(host, event::output::name(id, "OSDEV-1"));
            self.send(host, event::output::description(id, "OS-DEV built-in display"));
        }
        self.send(host, event::output::done(id));
    }

    fn create_surface(&mut self, host: &mut impl Host, id: Id) {
        self.objects.add(id, Kind::Surface(Box::new(Surface::new())));
        if self.window == NO_OBJECT {
            self.window = id;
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
        if let Some(surface) = self.objects.surface_mut(surface) {
            surface.place = place;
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

    fn commit(&mut self, host: &mut impl Host, id: Id) -> Option<Commit> {
        let attached = self.objects.surface(id)?.attached;
        let buffer = match self.objects.get(attached) {
            Some(Kind::Buffer(content)) => Some(content.clone()),
            _ => None,
        };
        let surface = self.objects.surface_mut(id)?;
        let is_new = core::mem::replace(&mut surface.is_newly_attached, false);
        let frame = core::mem::replace(&mut surface.frame, NO_OBJECT);
        let mut commit = None;
        match buffer {
            Some(Some(content)) => {
                commit = Some(Commit { surface: id, size: [content.layout.width, content.layout.height] });
                if is_new {
                    content.memory.fetch(&content.layout);
                }
                self.log_commit(host, id, &content);
                self.objects.surface_mut(id)?.content = Some(content);
                self.send(host, event::buffer::release(attached));
            }
            None if is_new && attached == NO_OBJECT => surface.content = None,
            _ if is_new => host.log(format_args!("[wl] commit: surface {id} has no usable buffer {attached}")),
            _ => {}
        }
        if frame != NO_OBJECT {
            self.answer_frame(host, frame, host.ms() / 10 * 10);
        }
        commit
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

    fn set_positioner(&mut self, id: Id, wanted: [u32; 2]) {
        if let Some(Kind::Positioner { size }) = self.objects.get_mut(id) {
            *size = wanted;
        }
    }

    fn configure_toplevel(
        &mut self,
        host: &mut impl Host,
        id: Id,
        xdg_surface: Id,
        size: [u32; 2],
        is_maximized: bool,
    ) {
        const MAXIMIZED: u32 = 1;
        const ACTIVATED: u32 = 4;
        let states: &[u32] = if is_maximized { &[MAXIMIZED, ACTIVATED] } else { &[ACTIVATED] };
        self.send(host, event::toplevel::configure(id, size[0], size[1], states));
        let serial = self.next_serial();
        self.send(host, event::xdg_surface::configure(xdg_surface, serial));
    }

    fn create_toplevel(&mut self, host: &mut impl Host, xdg_surface: Id, id: Id) {
        let Some(&Kind::XdgSurface { surface }) = self.objects.get(xdg_surface) else { return };
        self.objects.add(id, Kind::Toplevel { xdg_surface, title: Title::EMPTY });
        self.give_role(host, surface, Role::Toplevel, id);
        if surface != NO_OBJECT && self.window != surface {
            self.window = surface;
            self.has_pointer = false;
            self.has_keyboard = false;
        }
        self.configure_toplevel(host, id, xdg_surface, [0, 0], false);
    }

    fn configure_maximized(&mut self, host: &mut impl Host, id: Id, is_maximized: bool) {
        let Some(&Kind::Toplevel { xdg_surface, .. }) = self.objects.get(id) else { return };
        let is_there = matches!(self.objects.get(xdg_surface), Some(Kind::XdgSurface { .. }));
        let size = if is_maximized { host.screen_size() } else { [0, 0] };
        self.configure_toplevel(host, id, if is_there { xdg_surface } else { id }, size, is_maximized);
    }

    fn create_popup(&mut self, host: &mut impl Host, xdg_surface: Id, id: Id, positioner: Id) {
        let Some(&Kind::XdgSurface { surface }) = self.objects.get(xdg_surface) else { return };
        let size = match self.objects.get(positioner) {
            Some(Kind::Positioner { size }) => size.map(|size| size.max(1)),
            _ => [1, 1],
        };
        if self.objects.add(id, Kind::Popup { xdg_surface }) {
            self.give_role(host, surface, Role::Popup, id);
        }
        self.send(host, event::popup::configure(id, 0, 0, size[0], size[1]));
        let serial = self.next_serial();
        self.send(host, event::xdg_surface::configure(xdg_surface, serial));
    }

    fn set_title(&mut self, host: &mut impl Host, id: Id, text: &[u8]) {
        let Some((_, text)) = text.split_last() else { return };
        self.title = Title::new(text);
        if let Some(Kind::Toplevel { title, .. }) = self.objects.get_mut(id) {
            *title = self.title;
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
            Interface::Surface => self.forget_surface(id),
            Interface::Buffer => self.forget_buffer(id),
            Interface::Pointer => {
                self.pointers.retain(|pointer| pointer.id != id);
                self.has_pointer &= !self.pointers.is_empty();
            }
            Interface::Keyboard => {
                self.keyboards.retain(|keyboard| keyboard.id != id);
                self.has_keyboard &= !self.keyboards.is_empty();
            }
            _ => {}
        }
        if let Some(surface) = with_role.and_then(|surface| self.objects.surface_mut(surface)) {
            if surface.role_object == NO_OBJECT || surface.role_object == id {
                surface.role = None;
                surface.role_object = NO_OBJECT;
            }
            surface.content = None;
        }
        self.objects.remove(id);
        self.delete_id(host, id);
    }

    fn forget_surface(&mut self, id: Id) {
        if self.window == id {
            self.window = NO_OBJECT;
            self.has_pointer = false;
            self.has_keyboard = false;
        }
        if self.under_pointer == id {
            self.under_pointer = NO_OBJECT;
            self.has_pointer = false;
        }
        if self.window_on_output == id {
            self.window_on_output = NO_OBJECT;
        }
    }

    fn forget_buffer(&mut self, id: Id) {
        for surface in self.objects.surfaces_mut().filter(|surface| surface.attached == id) {
            surface.attached = NO_OBJECT;
            surface.is_newly_attached = false;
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
