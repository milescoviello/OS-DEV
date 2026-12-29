use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::host::Memory;
use crate::popup::Positioner;
use crate::protocol::Interface;
use crate::text::Title;
use crate::wire::{Id, NO_OBJECT};

const MOST: usize = 512;
const DEEPEST: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Toplevel,
    Popup,
    Subsurface,
    Cursor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Argb,
    Xrgb,
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub start: usize,
    pub width: u32,
    pub height: u32,
    pub row_bytes: u32,
    pub format: Format,
}

#[derive(Clone)]
pub struct Content<M> {
    pub memory: M,
    pub layout: Layout,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy)]
pub enum Input {
    Everywhere,
    Nowhere,
    Inside(Area),
}

pub struct Surface<M> {
    pub content: Option<Content<M>>,
    pub attached: Id,
    pub is_newly_attached: bool,
    /// The client gets this buffer back when another one takes its place. It would draw into the shown picture before.
    pub shown_buffer: Id,
    pub damage: Area,
    pub role: Option<Role>,
    pub role_object: Id,
    pub frame: Id,
    pub parent: Id,
    pub place: [i32; 2],
    pub window_area: Option<Area>,
    pub input: Input,
}

pub struct Pool<M> {
    pub memory: Option<M>,
    pub bytes: usize,
}

pub struct Plane<M> {
    pub memory: M,
    pub start: u32,
    pub row_bytes: u32,
}

pub enum Kind<M> {
    Stateless(Interface),
    Seat { version: u32 },
    Surface(Box<Surface<M>>),
    Pool(Pool<M>),
    Buffer(Option<Content<M>>),
    BufferParameters(Option<Plane<M>>),
    PointerLock { surface: Id, is_active: bool },
    XdgSurface { surface: Id },
    Toplevel { xdg_surface: Id, title: Title, app: Title },
    Popup { xdg_surface: Id, order: u32, is_told_to_close: bool },
    Subsurface { surface: Id },
    Positioner(Box<Positioner>),
    Region(Option<Area>),
}

pub struct Object<M> {
    pub id: Id,
    pub kind: Kind<M>,
}

/// The place in this list decides which of two overlapping subsurfaces is in front, so a new object takes the first
/// free one.
pub struct Objects<M>(Vec<Option<Object<M>>>);

impl Area {
    pub const EMPTY: Self = Self { x: 0, y: 0, width: 0, height: 0 };

    pub fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub fn and(self, other: Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let right = self.x.saturating_add(self.width).min(other.x.saturating_add(other.width));
        let bottom = self.y.saturating_add(self.height).min(other.y.saturating_add(other.height));
        Self { x, y, width: right.saturating_sub(x).max(0), height: bottom.saturating_sub(y).max(0) }
    }

    pub fn moved_by(self, [right, down]: [i32; 2]) -> Self {
        Self { x: self.x.wrapping_add(right), y: self.y.wrapping_add(down), ..self }
    }

    pub fn has(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x.wrapping_add(self.width) && y < self.y.wrapping_add(self.height)
    }

    pub fn around(self, other: Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = self.x.wrapping_add(self.width).max(other.x.wrapping_add(other.width));
        let bottom = self.y.wrapping_add(self.height).max(other.y.wrapping_add(other.height));
        Self { x, y, width: right.wrapping_sub(x), height: bottom.wrapping_sub(y) }
    }
}

impl<M> Surface<M> {
    pub fn new() -> Self {
        Self {
            content: None,
            attached: NO_OBJECT,
            is_newly_attached: false,
            shown_buffer: NO_OBJECT,
            damage: Area::EMPTY,
            role: None,
            role_object: NO_OBJECT,
            frame: NO_OBJECT,
            parent: NO_OBJECT,
            place: [0, 0],
            window_area: None,
            input: Input::Everywhere,
        }
    }

    pub fn size(&self) -> Option<[u32; 2]> {
        self.content.as_ref().map(|content| [content.layout.width, content.layout.height])
    }

    /// A client draws the shadow of its window into the same picture, around the window.
    pub fn width_of_shadow(&self) -> [i32; 2] {
        self.window_area.map_or([0, 0], |area| [area.x, area.y])
    }

    fn place_on_parent(&self) -> [i32; 2] {
        let shadow = if self.role == Some(Role::Popup) { self.width_of_shadow() } else { [0, 0] };
        [0, 1].map(|axis| self.place[axis].wrapping_sub(shadow[axis]))
    }
}

impl<M> Kind<M> {
    pub fn interface(&self) -> Interface {
        match self {
            Self::Stateless(interface) => *interface,
            Self::Seat { .. } => Interface::Seat,
            Self::Surface(_) => Interface::Surface,
            Self::Pool(_) => Interface::ShmPool,
            Self::Buffer(_) => Interface::Buffer,
            Self::BufferParameters(_) => Interface::BufferParameters,
            Self::PointerLock { .. } => Interface::PointerLock,
            Self::XdgSurface { .. } => Interface::XdgSurface,
            Self::Toplevel { .. } => Interface::Toplevel,
            Self::Popup { .. } => Interface::Popup,
            Self::Subsurface { .. } => Interface::Subsurface,
            Self::Positioner(_) => Interface::Positioner,
            Self::Region(_) => Interface::Region,
        }
    }

    fn link(&mut self) -> Option<&mut Id> {
        match self {
            Self::XdgSurface { surface: link } | Self::Subsurface { surface: link } => Some(link),
            Self::Toplevel { xdg_surface: link, .. } | Self::Popup { xdg_surface: link, .. } => Some(link),
            _ => None,
        }
    }
}

impl<M: Memory> Objects<M> {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn iter(&self) -> impl Iterator<Item = &Object<M>> {
        self.0.iter().flatten()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Object<M>> {
        self.0.iter_mut().flatten()
    }

    pub fn add(&mut self, id: Id, kind: Kind<M>) -> bool {
        if id == NO_OBJECT {
            return false;
        }
        if let Some(free) = self.0.iter_mut().find(|place| place.is_none()) {
            *free = Some(Object { id, kind });
            return true;
        }
        let has_room = self.0.len() < MOST && self.0.try_reserve(1).is_ok();
        if has_room {
            self.0.push(Some(Object { id, kind }));
        }
        has_room
    }

    pub fn get(&self, id: Id) -> Option<&Kind<M>> {
        self.iter().find(|object| object.id == id).map(|object| &object.kind)
    }

    pub fn get_mut(&mut self, id: Id) -> Option<&mut Kind<M>> {
        self.iter_mut().find(|object| object.id == id).map(|object| &mut object.kind)
    }

    pub fn surface(&self, id: Id) -> Option<&Surface<M>> {
        if let Some(Kind::Surface(surface)) = self.get(id) { Some(surface) } else { None }
    }

    pub fn surface_mut(&mut self, id: Id) -> Option<&mut Surface<M>> {
        if let Some(Kind::Surface(surface)) = self.get_mut(id) { Some(surface) } else { None }
    }

    pub fn surfaces(&self) -> impl Iterator<Item = (Id, &Surface<M>)> {
        self.iter().filter_map(|object| match &object.kind {
            Kind::Surface(surface) => Some((object.id, &**surface)),
            _ => None,
        })
    }

    pub fn surfaces_mut(&mut self) -> impl Iterator<Item = &mut Surface<M>> {
        self.iter_mut().filter_map(|object| match &mut object.kind {
            Kind::Surface(surface) => Some(&mut **surface),
            _ => None,
        })
    }

    pub fn surface_with_role(&self, kind: &Kind<M>) -> Option<Id> {
        let of_xdg = |id| match self.get(id) {
            Some(Kind::XdgSurface { surface }) => Some(*surface),
            _ => None,
        };
        let id = match kind {
            Kind::XdgSurface { surface } | Kind::Subsurface { surface } => Some(*surface),
            Kind::Toplevel { xdg_surface, .. } | Kind::Popup { xdg_surface, .. } => of_xdg(*xdg_surface),
            _ => None,
        };
        id.filter(|&id| self.surface(id).is_some())
    }

    pub fn remove(&mut self, id: Id) {
        for object in self.iter_mut() {
            if let Some(link) = object.kind.link().filter(|link| **link == id) {
                *link = NO_OBJECT;
            }
        }
        if let Some(place) = self.0.iter_mut().find(|place| place.as_ref().is_some_and(|object| object.id == id)) {
            *place = None;
        }
    }

    fn next_popup(&self, before: u32) -> Option<(u32, Id)> {
        let popups = self.iter().filter_map(|object| match object.kind {
            Kind::Popup { order, .. } if order > before => Some((order, self.surface_with_role(&object.kind)?)),
            _ => None,
        });
        popups.min()
    }

    pub fn take_newest_open_popup(&mut self) -> Option<Id> {
        let open = self.iter_mut().filter_map(|object| match &mut object.kind {
            Kind::Popup { order, is_told_to_close, .. } if !*is_told_to_close => {
                Some((*order, object.id, is_told_to_close))
            }
            _ => None,
        });
        let (_, id, is_told_to_close) = open.max_by_key(|(order, ..)| *order)?;
        *is_told_to_close = true;
        Some(id)
    }

    pub fn place_in(&self, window: Id, id: Id) -> Option<[i32; 2]> {
        const MOST_PARENTS: usize = 2 * DEEPEST;
        let (mut at, mut place) = (id, [0_i32; 2]);
        for _ in 0..=MOST_PARENTS {
            if at == window {
                return Some(place);
            }
            let surface = self.surface(at)?;
            let [x, y] = surface.place_on_parent();
            (at, place) = (surface.parent, [place[0].wrapping_add(x), place[1].wrapping_add(y)]);
        }
        None
    }

    pub fn visit_from_back<'a>(&'a self, window: Id, mut visit: impl FnMut(Id, &'a Surface<M>, [i32; 2]) -> bool) {
        let mut goes_on = self.visit_without_popups(window, [0, 0], &mut visit);
        let mut before = 0;
        while goes_on && let Some((order, popup)) = self.next_popup(before) {
            before = order;
            if let Some(place) = self.place_in(window, popup).filter(|_| popup != window) {
                goes_on = self.visit_without_popups(popup, place, &mut visit);
            }
        }
    }

    pub fn visit_without_popups<'a>(
        &'a self,
        root: Id,
        place: [i32; 2],
        mut visit: impl FnMut(Id, &'a Surface<M>, [i32; 2]) -> bool,
    ) -> bool {
        const MOST_PARENTS: usize = 16;
        if self.surface(root).is_some_and(|surface| !visit(root, surface, place)) {
            return false;
        }
        let mut parents = [(root, place); MOST_PARENTS];
        let mut count = 1;
        for _ in 0..DEEPEST {
            let mut children = [(NO_OBJECT, [0, 0]); MOST_PARENTS];
            let mut found = 0;
            let is_child = |surface: &Surface<M>| surface.parent != NO_OBJECT && surface.role != Some(Role::Popup);
            for (id, surface) in self.surfaces().filter(|(_, surface)| is_child(surface)) {
                let parent = parents[..count].iter().find(|(parent, _)| *parent == surface.parent);
                let Some(&(_, [x, y])) = parent else { continue };
                let place = [x.wrapping_add(surface.place[0]), y.wrapping_add(surface.place[1])];
                if let Some(child) = children.get_mut(found) {
                    *child = (id, place);
                    found += 1;
                }
                if !visit(id, surface, place) {
                    return false;
                }
            }
            (parents, count) = (children, found);
        }
        true
    }

    pub fn has_toplevel(&self) -> bool {
        self.surfaces().any(|(_, surface)| surface.role == Some(Role::Toplevel))
    }

    /// GTK gives a window no picture of its own and draws into a subsurface.
    pub fn has_picture(&self, id: Id) -> bool {
        self.surface(id).is_some_and(|surface| surface.content.is_some()) || self.has_content_below(id)
    }

    fn has_content_below(&self, id: Id) -> bool {
        let children = |id| self.surfaces().filter(move |(_, surface)| surface.parent == id);
        children(id).any(|(child, surface)| {
            surface.content.is_some() || children(child).any(|(_, surface)| surface.content.is_some())
        })
    }

    pub fn window(&self) -> Option<Id> {
        let rank = |(id, surface): (Id, &Surface<M>)| {
            let rank = match surface.role {
                _ if surface.content.is_none() => return None,
                None => 2,
                Some(Role::Popup | Role::Subsurface) => 1,
                Some(_) => return None,
            };
            Some((rank, core::cmp::Reverse(id)))
        };
        self.surfaces().filter_map(rank).max().map(|(_, core::cmp::Reverse(id))| id)
    }
}
