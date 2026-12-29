use crate::wire::{Arguments, Event, Fixed, Id, Read, Token};

macro_rules! requests {
    ($a:lifetime $($interface:ident {
        $(destroy $destroy:literal;)?
        $(ignore $($ignored:literal)*;)?
        $($opcode:literal $name:ident$(($($kind:ty),*))?;)*
    })*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Interface {
            Unknown,
            $($interface),*
        }

        pub enum Request<$a> {
            Destroy,
            Ignored,
            $($($name$(($($kind),*))?,)*)*
        }

        impl<$a> Request<$a> {
            pub fn read(interface: Interface, opcode: u16, bytes: &$a [u8]) -> Option<Self> {
                let mut arguments = Arguments(bytes);
                let from = &mut arguments;
                match (interface, opcode) {
                    $(
                        $((Interface::$interface, $destroy) => Some(Self::Destroy),)?
                        $($((Interface::$interface, $ignored))|* => Some(Self::Ignored),)?
                        $((Interface::$interface, $opcode) => Some(Self::$name$(($(<$kind>::read(from)?),*))?),)*
                    )*
                    _ => None,
                }
            }
        }
    };
}

macro_rules! events {
    ($($interface:ident { $($opcode:literal $name:ident($($argument:ident: $kind:ty),*);)* })*) => {$(
        pub mod $interface {
            use super::*;

            $(pub fn $name(object: Id, $($argument: $kind),*) -> Event {
                Event::new(object, $opcode).with(())$(.with($argument))*
            })*
        }
    )*};
}

requests! { 'a
    Display {
        0 Sync(Id);
        1 GetRegistry(Id);
    }
    Registry {
        0 Bind(u32, &'a [u8], u32, Id);
    }
    Compositor {
        0 CreateSurface(Id);
        1 CreateRegion(Id);
    }
    Subcompositor {
        destroy 0;
        1 GetSubsurface(Id, Id, Id);
    }
    Subsurface {
        destroy 0;
        ignore 2 3 4 5;
        1 SetPosition(i32, i32);
    }
    Shm {
        destroy 1;
        0 CreatePool(Id, u32);
    }
    ShmPool {
        destroy 1;
        0 CreateBuffer(Id, u32, u32, u32, u32, u32);
        2 Resize(u32);
    }
    Buffer {
        destroy 0;
    }
    Surface {
        destroy 0;
        ignore 4 7 8 10;
        1 Attach(Id);
        2 Damage(i32, i32, i32, i32);
        3 Frame(Id);
        5 SetInputRegion(Option<Id>);
        6 Commit;
        9 DamageBuffer(i32, i32, i32, i32);
    }
    Region {
        destroy 0;
        ignore 2;
        1 Add(i32, i32, i32, i32);
    }
    Seat {
        destroy 3;
        0 GetPointer(Id);
        1 GetKeyboard(Id);
    }
    Pointer {
        destroy 1;
        0 SetCursor((), Id);
    }
    Keyboard {
        destroy 0;
    }
    Output {
        destroy 0;
    }
    DataDeviceManager {
        0 CreateDataSource(Id);
        1 GetDataDevice(Id, ());
    }
    DataDevice {
        destroy 2;
    }
    DataSource {
        destroy 1;
    }
    WmBase {
        destroy 0;
        3 Pong(u32);
        1 CreatePositioner(Id);
        2 GetXdgSurface(Id, Id);
    }
    Positioner {
        destroy 0;
        ignore 7 8 9;
        1 SetSize(i32, i32);
        2 SetAnchorArea(i32, i32, i32, i32);
        3 SetAnchor(u32);
        4 SetGravity(u32);
        5 SetAdjustment(u32);
        6 SetOffset(i32, i32);
    }
    XdgSurface {
        destroy 0;
        ignore 4;
        1 GetToplevel(Id);
        2 GetPopup(Id, Id, Id);
        3 SetWindowArea(i32, i32, i32, i32);
    }
    Toplevel {
        destroy 0;
        ignore 1 4 6 7 8;
        2 SetTitle(&'a [u8]);
        3 SetApp(&'a [u8]);
        5 StartMove((), ());
        9 SetMaximized;
        10 UnsetMaximized;
        11 SetFullscreen(());
        12 UnsetFullscreen;
        13 SetMinimized;
    }
    Popup {
        destroy 0;
        ignore 1;
        2 Reposition(Id, u32);
    }
    Activation {
        1 GetToken(Id);
        2 Activate(());
    }
    ActivationToken {
        destroy 4;
        ignore 0 1 2;
        3 CommitToken;
    }
    Decorations {
        destroy 0;
        1 GetDecoration(Id, ());
    }
    Decoration {
        destroy 0;
        1 WishForFrame(());
        2 ForgetWish;
    }
    Drm {}
    GraphicsBuffers {
        destroy 0;
        1 CreateParameters(Id);
    }
    RelativePointers {
        destroy 0;
        1 GetRelativePointer(Id, ());
    }
    RelativePointer {
        destroy 0;
    }
    PointerConstraints {
        destroy 0;
        1 LockPointer(Id, Id);
        2 ConfinePointer(Id);
    }
    PointerLock {
        destroy 0;
        ignore 1 2;
    }
    PointerConfinement {
        destroy 0;
        ignore 1;
    }
    BufferParameters {
        destroy 0;
        1 AddPlane(u32, u32, u32, (), ());
        2 CreateLater;
        3 CreateNow(Id, u32, u32, u32, ());
    }
}

events! {
    display {
        0 error(object_id: Id, code: u32, message: &str);
        1 delete_id(id: Id);
    }
    registry {
        0 global(name: u32, interface: &str, version: u32);
    }
    callback {
        0 done(data: u32);
    }
    shm {
        0 format(format: u32);
    }
    buffer {
        0 release();
    }
    surface {
        0 enter(output: Id);
    }
    seat {
        0 capabilities(capabilities: u32);
        1 name(name: &str);
    }
    pointer {
        0 enter(serial: u32, surface: Id, x: Fixed, y: Fixed);
        1 leave(serial: u32, surface: Id);
        2 motion(ms: u32, x: Fixed, y: Fixed);
        3 button(serial: u32, ms: u32, button: u32, state: u32);
        4 axis(ms: u32, axis: u32, value: Fixed);
        5 frame();
        6 axis_source(source: u32);
        8 axis_discrete(axis: u32, steps: i32);
    }
    keyboard {
        0 keymap(format: u32, size: u32);
        1 enter(serial: u32, surface: Id, keys: &[u32]);
        2 leave(serial: u32, surface: Id);
        3 key(serial: u32, ms: u32, key: u32, state: u32);
        4 modifiers(serial: u32, pressed: u32, latched: u32, locked: u32, group: u32);
        5 repeat_info(rate: i32, delay: i32);
    }
    output {
        0 geometry(place: [i32; 2], size_mm: [u32; 2], subpixel: u32, make: &str, model: &str, transform: u32);
        1 mode(flags: u32, width: u32, height: u32, refresh: u32);
        2 done();
        3 scale(factor: i32);
        4 name(name: &str);
        5 description(description: &str);
    }
    xdg_surface {
        0 configure(serial: u32);
    }
    wm_base {
        0 ping(serial: u32);
    }
    toplevel {
        0 configure(width: u32, height: u32, states: &[u32]);
        1 close();
    }
    popup {
        0 configure(place: [i32; 2], size: [i32; 2]);
        1 popup_done();
        2 repositioned(token: u32);
    }
    activation_token {
        0 done(token: Token);
    }
    decoration {
        0 configure(mode: u32);
    }
    drm {
        0 device(path: &str);
        1 format(format: u32);
        3 capabilities(capabilities: u32);
    }
    graphics_buffers {
        0 format(format: u32);
        1 modifier(format: u32, high: u32, low: u32);
    }
    buffer_parameters {
        1 failed();
    }
    relative_pointer {
        0 motion(us_high: u32, us_low: u32, x: Fixed, y: Fixed, raw_x: Fixed, raw_y: Fixed);
    }
    pointer_lock {
        0 locked();
        1 unlocked();
    }
}
