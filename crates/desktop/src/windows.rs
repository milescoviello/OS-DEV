use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::apps::Opens;
use crate::files::Folder;
use crate::paint::{Area, LETTER, LINE};

pub const MOST: usize = 16;
pub const WORKSPACES: usize = 4;
pub const TITLE_HEIGHT: i32 = 36;
pub const RADIUS: i32 = 12;
const BUTTON: [i32; 2] = [34, 26];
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Hide,
    Fill,
    Close,
}

pub const BUTTONS: [Button; 3] = [Button::Hide, Button::Fill, Button::Close];

#[derive(Clone)]
pub struct Window<P> {
    pub area: Area,
    pub content: Content<P>,
    pub app: Option<Opens>,
    pub restores_to: Option<Area>,
    pub has_whole_screen: bool,
    pub is_hidden: bool,
    pub fits_client_size: [i32; 2],
    pub asked_client_size: [i32; 2],
    pub opened_at: u64,
    pub shows_failure: bool,
    pub is_closing: bool,
    pub draws_own_frame: bool,
}

/// What a client draws reaches to the edge, like its own frame would.
const fn margins<P>(content: &Content<P>) -> [i32; 3] {
    match content {
        Content::Client(_) => [1, TITLE_HEIGHT, 1],
        _ => [10, TITLE_HEIGHT + 4, 10],
    }
}

impl<P: Copy> Window<P> {
    pub fn new(area: Area, content: Content<P>) -> Self {
        Self {
            area,
            content,
            app: None,
            restores_to: None,
            has_whole_screen: false,
            is_hidden: false,
            fits_client_size: [0, 0],
            asked_client_size: [0, 0],
            opened_at: 0,
            shows_failure: false,
            is_closing: false,
            draws_own_frame: false,
        }
    }

    pub fn size_around(content: &Content<P>, [width, height]: [i32; 2]) -> [i32; 2] {
        let [beside, above, below] = margins(content);
        [width + 2 * beside, height + above + below]
    }

    fn margins(&self) -> [i32; 3] {
        match self.draws_own_frame {
            true => [i32::from(self.restores_to.is_none()); 3],
            false => margins(&self.content),
        }
    }

    fn has_frame(&self) -> bool {
        !self.has_whole_screen && !self.draws_own_frame
    }

    pub fn program(&self) -> Option<P> {
        if let Content::Program(program) = self.content { Some(program) } else { None }
    }

    pub fn client(&self) -> Option<usize> {
        if let Content::Client(client) = self.content { Some(client) } else { None }
    }

    pub fn page_size(content: &Content<P>) -> [i32; 2] {
        match content {
            Content::Welcome => [470, 318],
            Content::About => [330, 246],
            Content::Machine => [380, 330],
            _ => [620, 380],
        }
    }

    pub fn least_size(&self) -> [i32; 2] {
        match &self.content {
            Content::Files(_) => [380, 240],
            Content::Client(_) => [200, 120],
            Content::Program(_) => Self::size_around(&self.content, [24 * LETTER, 6 * LINE]),
            page => Self::page_size(page),
        }
    }

    pub fn radius(&self) -> i32 {
        if self.restores_to.is_some() { 0 } else { RADIUS }
    }

    pub fn title_bar(&self) -> Area {
        Area { height: if self.has_frame() { TITLE_HEIGHT } else { 0 }, ..self.area }
    }

    pub fn button(&self, button: Button) -> Area {
        let from_right = (BUTTONS.len() as i32 - button as i32) * (BUTTON[0] + 2) + 4;
        Area::new(self.area.right() - from_right, self.area.y + 5, BUTTON[0], BUTTON[1])
    }

    pub fn button_at(&self, place: [i32; 2]) -> Option<Button> {
        BUTTONS.into_iter().find(|&button| self.has_frame() && self.button(button).has(place))
    }

    pub fn grip(&self) -> Area {
        Area::new(self.area.right() - GRIP, self.area.bottom() - GRIP, GRIP, GRIP)
    }

    pub fn canvas(&self) -> Area {
        if self.has_whole_screen {
            return self.area;
        }
        let (Area { x, y, width, height }, [beside, above, below]) = (self.area, self.margins());
        Area::new(x + beside, y + above, width - 2 * beside, height - above - below)
    }

    /// The corners let through what is below them.
    pub fn hides(&self, part: Area) -> bool {
        let (Area { x, y, width, height }, radius) = (self.area, self.radius());
        let across = Area::new(x, y + radius, width, height - 2 * radius);
        let down = Area::new(x + radius, y, width - 2 * radius, height);
        !self.is_hidden && (across.holds(part) || down.holds(part))
    }

    /// The first picture of a client can be a single dot, which is no size to come back to.
    pub fn put(&mut self, area: Area) {
        let least = self.least_size();
        let is_usable = self.area.width >= least[0] && self.area.height >= least[1];
        let usual = area.in_the_middle_of([area.width * 4 / 5, area.height * 4 / 5]);
        self.restores_to = self.restores_to.or(Some(if is_usable { self.area } else { usual }));
        self.area = area;
    }

    pub fn restore(&mut self) -> bool {
        self.has_whole_screen = false;
        self.restores_to.take().map(|before| self.area = before).is_some()
    }

    pub fn fill_or_restore(&mut self, area: Area) {
        if !self.restore() {
            self.put(area);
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

    pub fn everywhere_mut(&mut self) -> impl Iterator<Item = &mut Window<P>> {
        self.workspaces.iter_mut().flatten()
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

    pub fn hide(&mut self, index: usize) {
        let windows = self.list_mut();
        windows[index].is_hidden = true;
        windows[..=index].rotate_right(1);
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
