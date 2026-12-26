use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::host::Memory;
use crate::protocol::Interface;
use crate::text::Title;
use crate::wire::{Id, NO_OBJECT};

const MOST: usize = 512;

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

#[derive(Clone, Copy)]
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
    pub role: Option<Role>,
    pub role_object: Id,
    pub frame: Id,
    pub parent: Id,
    pub place: [i32; 2],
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
    Toplevel { xdg_surface: Id, title: Title },
    Popup { xdg_surface: Id },
    Subsurface { surface: Id },
    Positioner { size: [u32; 2] },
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
            role: None,
            role_object: NO_OBJECT,
            frame: NO_OBJECT,
            parent: NO_OBJECT,
            place: [0, 0],
            input: Input::Everywhere,
        }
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
            Self::Positioner { .. } => Interface::Positioner,
            Self::Region(_) => Interface::Region,
        }
    }

    fn link(&mut self) -> Option<&mut Id> {
        match self {
            Self::XdgSurface { surface: link } | Self::Subsurface { surface: link } => Some(link),
            Self::Toplevel { xdg_surface: link, .. } | Self::Popup { xdg_surface: link } => Some(link),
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
            Kind::Toplevel { xdg_surface, .. } | Kind::Popup { xdg_surface } => of_xdg(*xdg_surface),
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

    pub fn visit_from_back<'a>(&'a self, root: Id, mut visit: impl FnMut(Id, &'a Surface<M>, [i32; 2]) -> bool) {
        const DEEPEST: usize = 4;
        const MOST_PARENTS: usize = 16;
        if self.surface(root).is_some_and(|surface| !visit(root, surface, [0, 0])) {
            return;
        }
        let mut parents = [(root, [0_i32; 2]); MOST_PARENTS];
        let mut count = 1;
        for _ in 0..DEEPEST {
            let mut children = [(NO_OBJECT, [0, 0]); MOST_PARENTS];
            let mut found = 0;
            for (id, surface) in self.surfaces().filter(|(_, surface)| surface.parent != NO_OBJECT) {
                let parent = parents[..count].iter().find(|(parent, _)| *parent == surface.parent);
                let Some(&(_, [x, y])) = parent else { continue };
                let place = [x.wrapping_add(surface.place[0]), y.wrapping_add(surface.place[1])];
                if let Some(child) = children.get_mut(found) {
                    *child = (id, place);
                    found += 1;
                }
                if !visit(id, surface, place) {
                    return;
                }
            }
            (parents, count) = (children, found);
        }
    }

    fn has_content_below(&self, id: Id) -> bool {
        let children = |id| self.surfaces().filter(move |(_, surface)| surface.parent == id);
        children(id).any(|(child, surface)| {
            surface.content.is_some() || children(child).any(|(_, surface)| surface.content.is_some())
        })
    }

    /// The surface that is the client's window. GTK gives a window no picture of its own and draws into a subsurface.
    pub fn window(&self) -> Option<Id> {
        let rank = |(id, surface): (Id, &Surface<M>)| {
            let has_content = surface.content.is_some();
            let rank = match surface.role {
                Some(Role::Toplevel) if has_content || self.has_content_below(id) => 3,
                None if has_content => 2,
                Some(Role::Popup | Role::Subsurface) if has_content => 1,
                _ => return None,
            };
            Some((rank, core::cmp::Reverse(id)))
        };
        self.surfaces().filter_map(rank).max().map(|(_, core::cmp::Reverse(id))| id)
    }
}
