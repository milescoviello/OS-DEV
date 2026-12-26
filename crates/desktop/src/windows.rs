use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::files::Folder;
use crate::icons::Icon;
use crate::paint::{Area, LETTER, LINE};

pub const MOST: usize = 16;
pub const WORKSPACES: usize = 4;
pub const TITLE_HEIGHT: i32 = 26;
const CLOSE_BUTTON: i32 = 14;
const GRIP: i32 = 16;

#[derive(Clone)]
pub enum Content<P> {
    Welcome,
    About,
    Machine,
    Files(Box<Folder>),
    Program(P),
    Client(usize),
}

#[derive(Clone)]
pub struct Window<P> {
    pub area: Area,
    pub content: Content<P>,
    pub restores_to: Option<Area>,
    pub is_hidden: bool,
    pub fits_client_size: [i32; 2],
    pub asked_client_size: [i32; 2],
}

impl<P: Copy> Window<P> {
    pub fn new(area: Area, content: Content<P>) -> Self {
        Self { area, content, restores_to: None, is_hidden: false, fits_client_size: [0, 0], asked_client_size: [0, 0] }
    }

    pub fn icon(&self) -> Icon {
        match self.content {
            Content::Files(_) => Icon::Folder,
            Content::Machine => Icon::Bars,
            Content::Welcome | Content::About => Icon::Information,
            Content::Program(_) | Content::Client(_) => Icon::Program,
        }
    }

    pub fn program(&self) -> Option<P> {
        if let Content::Program(program) = self.content { Some(program) } else { None }
    }

    pub fn client(&self) -> Option<usize> {
        if let Content::Client(client) = self.content { Some(client) } else { None }
    }

    pub fn least_size(&self) -> [i32; 2] {
        match self.content {
            Content::Welcome => [360, 290],
            Content::About => [300, 196],
            Content::Machine => [320, 272],
            Content::Files(_) | Content::Client(_) => [170, 110],
            Content::Program(_) => [24 * LETTER + 14, 6 * LINE + TITLE_HEIGHT + 14],
        }
    }

    pub fn title_bar(&self) -> Area {
        Area { height: TITLE_HEIGHT, ..self.area }
    }

    pub fn close_button(&self) -> Area {
        Area::new(self.area.right() - 21, self.area.y + 6, CLOSE_BUTTON, CLOSE_BUTTON)
    }

    pub fn grip(&self) -> Area {
        Area::new(self.area.right() - GRIP, self.area.bottom() - GRIP, GRIP, GRIP)
    }

    pub fn canvas(&self) -> Area {
        let Area { x, y, width, height } = self.area;
        Area::new(x + 6, y + TITLE_HEIGHT + 6, width - 14, height - TITLE_HEIGHT - 14)
    }

    pub fn picture_room(&self) -> [i32; 2] {
        [self.area.width - 12, self.area.height - TITLE_HEIGHT - 12]
    }

    pub fn put(&mut self, area: Area) {
        self.restores_to = self.restores_to.or(Some(self.area));
        self.area = area;
    }

    pub fn fill_or_restore(&mut self, area: Area) {
        match self.restores_to.take() {
            Some(before) => self.area = before,
            None => self.put(area),
        }
    }
}

/// The last window of a workspace is in front.
pub struct Windows<P> {
    workspaces: [Vec<Window<P>>; WORKSPACES],
    current: usize,
}

impl<P: Copy> Windows<P> {
    pub fn new() -> Self {
        Self { workspaces: [const { Vec::new() }; WORKSPACES], current: 0 }
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn count_in(&self, workspace: usize) -> usize {
        self.workspaces[workspace].len()
    }

    pub fn list(&self) -> &[Window<P>] {
        &self.workspaces[self.current]
    }

    pub fn list_mut(&mut self) -> &mut [Window<P>] {
        &mut self.workspaces[self.current]
    }

    pub fn everywhere(&self) -> impl Iterator<Item = &Window<P>> {
        self.workspaces.iter().flatten()
    }

    pub fn remove_everywhere(&mut self, mut is_over: impl FnMut(&Window<P>) -> bool) {
        self.workspaces.iter_mut().for_each(|windows| windows.retain(|window| !is_over(window)));
    }

    pub fn len(&self) -> usize {
        self.list().len()
    }

    pub fn has_room(&self) -> bool {
        self.len() < MOST
    }

    pub fn open(&mut self, window: Window<P>) {
        if self.has_room() {
            self.workspaces[self.current].push(window);
        }
    }

    pub fn remove(&mut self, index: usize) {
        self.workspaces[self.current].remove(index);
    }

    pub fn front(&self) -> Option<&Window<P>> {
        self.list().last()
    }

    pub fn front_mut(&mut self) -> Option<&mut Window<P>> {
        self.list_mut().last_mut()
    }

    pub fn raise(&mut self, index: usize) {
        self.list_mut()[index..].rotate_left(1);
        if let Some(window) = self.front_mut() {
            window.is_hidden = false;
        }
    }

    pub fn hide(&mut self, index: usize) -> bool {
        let is_another_seen = self.list().iter().filter(|window| !window.is_hidden).count() > 1;
        if is_another_seen {
            let windows = self.list_mut();
            windows[index].is_hidden = true;
            windows[..=index].rotate_right(1);
        }
        is_another_seen
    }

    pub fn focused(&self) -> Option<usize> {
        self.list().iter().rposition(|window| !window.is_hidden)
    }

    pub fn at(&self, place: [i32; 2]) -> Option<usize> {
        self.list().iter().rposition(|window| !window.is_hidden && window.area.has(place))
    }

    pub fn go_to(&mut self, workspace: usize) {
        self.current = workspace;
    }

    pub fn send_front_to(&mut self, workspace: usize) {
        if workspace != self.current
            && self.count_in(workspace) < MOST
            && let Some(window) = self.workspaces[self.current].pop()
        {
            self.workspaces[workspace].push(window);
        }
    }
}
