use alloc::vec::Vec;

use crate::icons::{Icon, Icons, Picture};
use crate::text::{Line, Text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    Program(&'static str),
    Installed(usize),
    Machine,
    Files,
    Welcome,
    About,
    Restart,
    PowerOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Installed,
    Tools,
    Media,
    Games,
    Demos,
    System,
}

pub const GROUPS: [(Group, &str); 6] = [
    (Group::Installed, "Installed"),
    (Group::Tools, "Tools"),
    (Group::Media, "Media"),
    (Group::Games, "Games"),
    (Group::Demos, "Demos"),
    (Group::System, "System"),
];

#[derive(Clone)]
pub struct Installed {
    pub id: Line,
    pub name: Line,
    pub command: Text<255>,
    pub icon: Text<255>,
    pub directory: Text<255>,
    pub needs: Text<255>,
    pub is_for_terminal: bool,
}

pub struct App {
    pub name: &'static str,
    pub opens: Opens,
    pub icon: Icon,
    pub group: Group,
}

#[derive(Clone, Copy)]
pub enum Shown {
    Own(Icon),
    Installed(usize),
}

macro_rules! apps {
    ($($group:ident: $($name:literal $program:literal $icon:ident)*;)*) => {
        const PROGRAMS: &[App] = &[$($(App {
            name: $name,
            opens: Opens::Program($program),
            icon: Icon::$icon,
            group: Group::$group,
        }),*),*];
    };
}

apps! {
    Tools: "Browser" "webview" Browser "Terminal" "shell" Terminal "Editor" "editor" Editor "Calculator" "gcalc" Calculator
        "Spreadsheet" "sheet" Table "Graphing Calculator" "plot" Calculator "Calendar" "gcal" Calendar "Clock" "aclock" Clock
        "Stopwatch" "gsw" Clock "Countdown" "gtimer" Clock "To-Do" "gtodo" Editor "Clipboard" "gclip" Editor
        "Characters" "gfont" Editor "Colour Picker" "gcolor" Brush "Unit Converter" "gconv" Calculator
        "Number Converter" "gbase" Calculator "Passwords" "gpass" Tool "Regex Tester" "gregex" Code
        "JSON Viewer" "gjson" Code "Diff Viewer" "gdiff" Code "Archives" "garc" Tool "Checksums" "ghash" Tool
        "Hex Editor" "hexedit" Code "Forth" "forth" Code;
    Media: "Pictures" "imgview" Picture "Paint" "gpaint" Brush "Jukebox" "jukebox" Music "Piano" "piano" Music
        "Sequencer" "gseq" Music "Metronome" "gmetro" Music;
    Games: "2048" "2048" Game "15 Puzzle" "fifteen" Game "Adventure" "adv" Game "Asteroids" "asteroids" Game
        "Battleship" "battleship" Game "Blackjack" "bj" Game "Breakout" "breakout" Game "Checkers" "checkers" Game
        "Chess" "chess" Game "Columns" "columns" Game "Connect 4" "c4" Game "DOOM" "doom" Game
        "Dots and Boxes" "dotsbox" Game "Flappy" "flappy" Game "FreeCell" "freecell" Game "Frogger" "frogger" Game
        "Game Boy" "gb" Game "Gems" "gems" Game "Gomoku" "gomoku" Game "Half-Life" "halflife" Game
        "Hangman" "hangman" Game "Lights Out" "lights" Game "Lunar Lander" "lander" Game "Mancala" "mancala" Game
        "Mastermind" "mastermind" Game "Maze" "maze" Game "Memory" "memory" Game "Mines" "mines" Game
        "Missile Command" "missile" Game "NES" "nes" Game "Pac-Man" "pacman" Game "Pig" "pig" Game "Pong" "pong" Game
        "Quake" "quake" Game "Raycaster" "raycast" Game "Reversi" "reversi" Game "Simon" "simon" Game
        "Snake" "snake" Game "Sokoban" "sokoban" Game "Solitaire" "solitaire" Game "Space Invaders" "spaceinv" Game
        "Spider" "spider" Game "Sudoku" "sudoku" Game "Tetris" "tetris" Game "Tic-Tac-Toe" "ttt" Game
        "Tron" "tron" Game "Typing" "typing" Game "Video Poker" "vpoker" Game "Wordle" "wordle" Game
        "Yahtzee" "yahtzee" Game;
    Demos: "3D Engine" "scene3d" Demo "Binary Clock" "bclock" Demo "Demoscene" "demoscene" Demo
        "Fireworks" "gfire" Demo "Gauges" "gauges" Demo "Graphics Demo" "gfxdemo" Demo "Life" "life" Demo
        "Mandelbrot" "mandel" Demo "Matrix" "matrix" Demo "Terrain" "terrain" Demo;
    System: "Monitor" "sysgraph" Monitor "Tasks" "taskman" Monitor "Kernel Tests" "featuretest" Tool;
}

const PAGES: [App; 4] = [
    App { name: "Files", opens: Opens::Files, icon: Icon::Folder, group: Group::System },
    App { name: "System Info", opens: Opens::Machine, icon: Icon::Information, group: Group::System },
    App { name: "Welcome", opens: Opens::Welcome, icon: Icon::Information, group: Group::System },
    App { name: "About", opens: Opens::About, icon: Icon::Information, group: Group::System },
];

pub const MOST_PINNED: usize = 7;

#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub name: &'a [u8],
    pub shown: Shown,
    pub opens: Opens,
}

pub struct Catalog {
    installed: Vec<(Installed, Option<Picture>)>,
    icons: Icons,
}

fn own() -> impl Iterator<Item = &'static App> {
    PROGRAMS.iter().chain(&PAGES)
}

impl App {
    fn item<'a>(&'static self) -> Item<'a> {
        Item { name: self.name.as_bytes(), shown: Shown::Own(self.icon), opens: self.opens }
    }
}

pub fn position(text: &[u8], part: &[u8]) -> Option<usize> {
    text.windows(part.len().max(1)).position(|start| start.eq_ignore_ascii_case(part))
}

fn last_name(path: &[u8]) -> &[u8] {
    path.rsplit(|&byte| byte == b'/').next().unwrap_or(path)
}

impl Installed {
    fn is_called(&self, name: &[u8]) -> bool {
        let program = self.command.get().split(|&byte| byte == b' ').next().unwrap_or_default();
        [self.id.get(), last_name(self.id.get()), last_name(program), self.name.get()]
            .iter()
            .any(|known| known.eq_ignore_ascii_case(last_name(name)))
    }
}

impl Catalog {
    pub fn new() -> Self {
        Self { installed: Vec::new(), icons: Icons::new() }
    }

    pub fn icons(&self) -> &Icons {
        &self.icons
    }

    pub fn add(&mut self, new: Installed, picture: Option<Picture>) {
        const MOST: usize = 200;
        let place = self
            .installed
            .partition_point(|(known, _)| known.name.get().to_ascii_lowercase() < new.name.get().to_ascii_lowercase());
        let is_known = self.installed.iter().any(|(known, _)| known.id == new.id);
        if !is_known && self.installed.len() < MOST && self.installed.try_reserve(1).is_ok() {
            self.installed.insert(place, (new, picture));
        }
    }

    pub fn installed(&self, index: usize) -> Option<&Installed> {
        self.installed.get(index).map(|(installed, _)| installed)
    }

    pub fn has_installed(&self) -> bool {
        !self.installed.is_empty()
    }

    fn installed_item(&self, index: usize) -> Item<'_> {
        Item {
            name: self.installed[index].0.name.get(),
            shown: Shown::Installed(index),
            opens: Opens::Installed(index),
        }
    }

    fn installed_items(&self) -> impl Iterator<Item = Item<'_>> {
        (0..self.installed.len()).map(|index| self.installed_item(index))
    }

    pub fn in_group(&self, group: Group) -> impl Iterator<Item = Item<'_>> {
        let installed = self.installed_items().filter(move |_| group == Group::Installed);
        installed.chain(own().filter(move |app| app.group == group).map(|app| app.item()))
    }

    pub fn found<'a>(&'a self, text: &'a [u8]) -> impl Iterator<Item = Item<'a>> {
        let all = || self.installed_items().chain(own().map(|app| app.item()));
        let starts = all().filter(|item| position(item.name, text) == Some(0));
        starts.chain(all().filter(|item| position(item.name, text).is_some_and(|place| place > 0)))
    }

    pub fn item(&self, opens: Opens) -> Option<Item<'_>> {
        match opens {
            Opens::Installed(index) => (index < self.installed.len()).then(|| self.installed_item(index)),
            _ => own().find(|app| app.opens == opens).map(|app| app.item()),
        }
    }

    pub fn installed_called(&self, name: &[u8]) -> Option<Opens> {
        self.installed.iter().position(|(installed, _)| installed.is_called(name)).map(Opens::Installed)
    }

    pub fn program_called(name: &[u8]) -> Option<Opens> {
        let is_it = |app: &&App| matches!(app.opens, Opens::Program(known) if known.as_bytes() == name);
        PROGRAMS.iter().find(is_it).map(|app| app.opens)
    }

    pub fn pinned(&self) -> impl Iterator<Item = Item<'_>> {
        let browser = self.installed_called(b"firefox").unwrap_or(Opens::Program("webview"));
        let first = [Some(browser), Some(Opens::Program("shell")), self.installed_called(b"claude")];
        let rest = [Opens::Files, Opens::Program("editor"), Opens::Program("sysgraph"), Opens::Program("gcalc")];
        let all = first.into_iter().flatten().chain(rest).take(MOST_PINNED);
        all.filter_map(|opens| self.item(opens))
    }

    pub fn draw(&self, surface: &mut draw::Surface, shown: Shown, [x, y]: [i32; 2], side: usize) {
        match shown {
            Shown::Own(icon) => self.icons.draw(surface, icon, x, y, side),
            Shown::Installed(index) => match self.installed.get(index) {
                Some((_, Some(picture))) => picture.draw(surface, x, y, side),
                _ => self.icons.draw(surface, Icon::Program, x, y, side),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(id: &[u8], name: &[u8], command: &[u8]) -> Installed {
        Installed {
            id: Line::new(id),
            name: Line::new(name),
            command: Text::new(command),
            icon: Text::EMPTY,
            directory: Text::EMPTY,
            needs: Text::EMPTY,
            is_for_terminal: false,
        }
    }

    fn names<'a>(items: impl Iterator<Item = Item<'a>>) -> Vec<&'a [u8]> {
        items.map(|item| item.name).collect()
    }

    #[test]
    fn firefox_is_first_once_it_is_installed() {
        let mut catalog = Catalog::new();
        assert_eq!(names(catalog.pinned())[..3], [&b"Browser"[..], b"Terminal", b"Files"]);
        catalog.add(installed(b"org.kde.kcalc", b"KCalc", b"kcalc"), None);
        catalog.add(installed(b"firefox", b"Firefox", b"/usr/bin/firefox %u"), None);
        catalog.add(installed(b"firefox", b"Firefox again", b"firefox"), None);
        assert_eq!(names(catalog.pinned())[..3], [&b"Firefox"[..], b"Terminal", b"Files"]);
        assert_eq!(names(catalog.in_group(Group::Installed)), [&b"Firefox"[..], b"KCalc"]);
        assert_eq!(catalog.installed_called(b"org.kde.kcalc"), Some(Opens::Installed(1)));
    }

    #[test]
    fn what_starts_with_the_text_is_found_first() {
        let catalog = Catalog::new();
        let found = names(catalog.found(b"cal"));
        assert_eq!(found, [&b"Calculator"[..], b"Calendar", b"Graphing Calculator", b"Mancala"]);
        assert_eq!(names(catalog.found(b"nothing like it")), [&[0; 0][..]; 0]);
    }

    #[test]
    fn every_program_is_there_once() {
        let programs: Vec<&str> = PROGRAMS
            .iter()
            .filter_map(|app| if let Opens::Program(name) = app.opens { Some(name) } else { None })
            .collect();
        assert!(programs.iter().enumerate().all(|(index, name)| !programs[..index].contains(name)));
        assert!(PROGRAMS.iter().all(|app| Catalog::program_called(b"none") != Some(app.opens)));
    }
}
