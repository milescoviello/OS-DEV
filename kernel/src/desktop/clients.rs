use core::ffi::{CStr, c_int};
use core::mem::MaybeUninit;

use desktop::Line;
use desktop::system::{Client, Clients};
use draw::{Layer, Surface};

use super::Kernel;
use crate::bindings::{
    WL_MAXCLIENT, wl_client_extent, wl_client_layers, wl_client_pid, wl_client_title_of, wl_client_used,
    wl_client_window_ready, wl_content_dirty, wl_layer, wl_post_axis, wl_post_button, wl_post_key, wl_post_motion,
    wl_post_pointer_leave, wl_set_focus_client, wl_set_pointer_client,
};

const MOST_LAYERS: usize = 24;
const ARGB8888: u32 = 0;
const PIXEL: usize = size_of::<u32>();
const LINUX_LEFT_BUTTON: u32 = 0x110;

fn layer(layer: &wl_layer) -> Option<Layer<'_>> {
    let [width, height, row] = [layer.w, layer.h, layer.stride].map(|size| size as usize);
    if layer.px.is_null() || !row.is_multiple_of(PIXEL) || row < width * PIXEL {
        return None;
    }
    // SAFETY: the compositor checked that the client's memory holds this many rows, and keeps it mapped while the
    // client is there. A client that draws meanwhile shows a half-drawn picture.
    let pixels = unsafe { core::slice::from_raw_parts(layer.px, row / PIXEL * height) };
    Some(Layer { pixels, size: [width, height], row: row / PIXEL, has_alpha: layer.format == ARGB8888 })
}

impl Clients for Kernel {
    const MOST_CLIENTS: usize = WL_MAXCLIENT as usize;

    fn client(&self, index: usize) -> Option<Client> {
        let index = index as c_int;
        let (mut width, mut height) = (0, 0);
        // SAFETY: the compositor takes any number for a client, and both sizes can be written.
        unsafe {
            if wl_client_used(index) == 0 {
                return None;
            }
            let has_window = wl_client_window_ready(index) != 0;
            if has_window {
                wl_client_extent(index, &mut width, &mut height);
            }
            let size = [width, height].map(|size| i32::try_from(size).unwrap_or(0));
            Some(Client { process: wl_client_pid(index), has_window, size })
        }
    }

    fn client_title(&self, index: usize) -> Line {
        // SAFETY: the compositor answers with a C string that lasts.
        Line::new(unsafe { CStr::from_ptr(wl_client_title_of(index as c_int)) }.to_bytes())
    }

    fn draw_client(&self, index: usize, surface: &mut Surface, x: i32, y: i32) -> bool {
        let mut layers = [const { MaybeUninit::<wl_layer>::uninit() }; MOST_LAYERS];
        // SAFETY: there is room for this many layers, and the compositor answers with how many it wrote.
        let layers = unsafe {
            let count = wl_client_layers(index as c_int, layers.as_mut_ptr().cast(), MOST_LAYERS as c_int);
            layers[..count.max(0) as usize].assume_init_ref()
        };
        for wayland in layers {
            if let Some(layer) = layer(wayland) {
                surface.draw_layer(x + wayland.x, y + wayland.y, &layer);
            }
        }
        !layers.is_empty()
    }

    fn take_client_change(&mut self) -> bool {
        // SAFETY: looks at a counter.
        unsafe { wl_content_dirty() != 0 }
    }

    fn focus_client(&mut self, index: usize) {
        // SAFETY: keeps a number.
        unsafe { wl_set_focus_client(index as c_int) }
    }

    fn set_client_under_pointer(&mut self, index: Option<usize>) {
        // SAFETY: keeps a number.
        unsafe { wl_set_pointer_client(index.map_or(-1, |index| index as c_int)) }
    }

    fn pointer_left_client(&mut self) {
        // SAFETY: sends an event to the clients that are there.
        unsafe { wl_post_pointer_leave() }
    }

    fn pointer_moved_in_client(&mut self, x: i32, y: i32) {
        // SAFETY: as above.
        unsafe { wl_post_motion(x, y) }
    }

    fn press_button_in_client(&mut self, x: i32, y: i32, button: u32, is_pressed: bool) {
        // SAFETY: as above.
        unsafe { wl_post_button(x, y, LINUX_LEFT_BUTTON + (button >> 1), is_pressed.into()) }
    }

    fn turn_wheel_in_client(&mut self, x: i32, y: i32, down: i32) {
        // SAFETY: as above.
        unsafe { wl_post_axis(x, y, down) }
    }

    fn press_key_in_client(&mut self, code: u8, is_pressed: bool) {
        // SAFETY: as above.
        unsafe { wl_post_key(code.into(), is_pressed.into()) }
    }
}
