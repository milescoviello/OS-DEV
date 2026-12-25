use draw::Surface;

use crate::icons::{self, Icon};
use crate::layout::Layout;
use crate::paint::{Area, Paint, color};

#[derive(Clone, Copy)]
pub enum Opens {
    Program(&'static str),
    Machine,
    Files,
    Welcome,
    About,
    Restart,
    PowerOff,
}

const ITEMS: [(&str, Opens); 104] = [
    ("Browser", Opens::Program("webview")),
    ("Shell", Opens::Program("shell")),
    ("Clock", Opens::Program("clock")),
    ("Analog Clock", Opens::Program("aclock")),
    ("Calc", Opens::Program("calc")),
    ("Spreadsheet", Opens::Program("sheet")),
    ("Graphing Calc", Opens::Program("plot")),
    ("Paint (gfx)", Opens::Program("gpaint")),
    ("JSON Viewer", Opens::Program("gjson")),
    ("Regex Tester", Opens::Program("gregex")),
    ("Diff Viewer", Opens::Program("gdiff")),
    ("Archive Browser", Opens::Program("garc")),
    ("Hash / Checksum", Opens::Program("ghash")),
    ("System Monitor", Opens::Program("sysgraph")),
    ("Task Manager", Opens::Program("taskman")),
    ("Calendar (gfx)", Opens::Program("gcal")),
    ("Gauges", Opens::Program("gauges")),
    ("Stopwatch", Opens::Program("gsw")),
    ("Binary Clock", Opens::Program("bclock")),
    ("Char Map", Opens::Program("gfont")),
    ("Countdown", Opens::Program("gtimer")),
    ("Image Viewer", Opens::Program("imgview")),
    ("Calculator", Opens::Program("gcalc")),
    ("Colour Picker", Opens::Program("gcolor")),
    ("Fireworks", Opens::Program("gfire")),
    ("Metronome", Opens::Program("gmetro")),
    ("Unit Convert", Opens::Program("gconv")),
    ("Base Convert", Opens::Program("gbase")),
    ("Password Gen", Opens::Program("gpass")),
    ("Clipboard", Opens::Program("gclip")),
    ("To-Do", Opens::Program("gtodo")),
    ("Sequencer", Opens::Program("gseq")),
    ("Snake", Opens::Program("snake")),
    ("Editor", Opens::Program("editor")),
    ("2048", Opens::Program("2048")),
    ("Life", Opens::Program("life")),
    ("Mines", Opens::Program("mines")),
    ("Tetris", Opens::Program("tetris")),
    ("Breakout", Opens::Program("breakout")),
    ("Sudoku", Opens::Program("sudoku")),
    ("Maze", Opens::Program("maze")),
    ("Mandelbrot", Opens::Program("mandel")),
    ("Hangman", Opens::Program("hangman")),
    ("Adventure", Opens::Program("adv")),
    ("Tic-Tac-Toe", Opens::Program("ttt")),
    ("Blackjack", Opens::Program("bj")),
    ("Typing", Opens::Program("typing")),
    ("Simon", Opens::Program("simon")),
    ("Connect 4", Opens::Program("c4")),
    ("Wordle", Opens::Program("wordle")),
    ("Graphics Demo", Opens::Program("gfxdemo")),
    ("3D Engine", Opens::Program("scene3d")),
    ("Terrain", Opens::Program("terrain")),
    ("Demoscene", Opens::Program("demoscene")),
    ("DOOM", Opens::Program("doom")),
    ("Quake", Opens::Program("quake")),
    ("NES", Opens::Program("nes")),
    ("Reversi", Opens::Program("reversi")),
    ("Lights Out", Opens::Program("lights")),
    ("15 Puzzle", Opens::Program("fifteen")),
    ("Mastermind", Opens::Program("mastermind")),
    ("Pong", Opens::Program("pong")),
    ("Half-Life", Opens::Program("halflife")),
    ("Memory", Opens::Program("memory")),
    ("Sokoban", Opens::Program("sokoban")),
    ("Battleship", Opens::Program("battleship")),
    ("Pig", Opens::Program("pig")),
    ("Raycaster", Opens::Program("raycast")),
    ("Tron", Opens::Program("tron")),
    ("Space Invaders", Opens::Program("spaceinv")),
    ("Asteroids", Opens::Program("asteroids")),
    ("Flappy", Opens::Program("flappy")),
    ("Game Boy", Opens::Program("gb")),
    ("Lunar Lander", Opens::Program("lander")),
    ("Yahtzee", Opens::Program("yahtzee")),
    ("Checkers", Opens::Program("checkers")),
    ("Gomoku", Opens::Program("gomoku")),
    ("Frogger", Opens::Program("frogger")),
    ("Chess", Opens::Program("chess")),
    ("Video Poker", Opens::Program("vpoker")),
    ("Mancala", Opens::Program("mancala")),
    ("Dots and Boxes", Opens::Program("dotsbox")),
    ("Missile Command", Opens::Program("missile")),
    ("Pac-Man", Opens::Program("pacman")),
    ("Solitaire", Opens::Program("solitaire")),
    ("Gems", Opens::Program("gems")),
    ("Columns", Opens::Program("columns")),
    ("FreeCell", Opens::Program("freecell")),
    ("Spider", Opens::Program("spider")),
    ("Paint", Opens::Program("paint")),
    ("Piano", Opens::Program("piano")),
    ("Jukebox", Opens::Program("jukebox")),
    ("Matrix", Opens::Program("matrix")),
    ("Calendar", Opens::Program("calendar")),
    ("Timer", Opens::Program("timer")),
    ("Kernel tests", Opens::Program("featuretest")),
    ("Forth", Opens::Program("forth")),
    ("Hex Edit", Opens::Program("hexedit")),
    ("System Info", Opens::Machine),
    ("Files", Opens::Files),
    ("Welcome", Opens::Welcome),
    ("About", Opens::About),
    ("Restart", Opens::Restart),
    ("Shut Down", Opens::PowerOff),
];

pub const COUNT: usize = ITEMS.len();
const COLUMNS: usize = 5;
pub const ROWS: usize = COUNT.div_ceil(COLUMNS);
const ITEM_WIDTH: i32 = 150;
pub const ITEM_HEIGHT: i32 = 24;

pub fn item(index: usize) -> Opens {
    ITEMS[index].1
}

pub fn next_with_letter(selected: usize, letter: u8) -> Option<usize> {
    let starts = |index: &usize| ITEMS[*index].0.as_bytes()[0].eq_ignore_ascii_case(&letter);
    (1..=COUNT).map(|step| (selected + step) % COUNT).find(starts)
}

fn area(layout: &Layout) -> Area {
    let height = ROWS as i32 * ITEM_HEIGHT + 4;
    Area::new(layout.start_button().x, layout.taskbar_top() - height, COLUMNS as i32 * ITEM_WIDTH, height)
}

pub fn at(layout: &Layout, place: [i32; 2]) -> Option<usize> {
    let area = area(layout);
    let (right, down) = (place[0] - area.x, place[1] - area.y - 4);
    let index = right / ITEM_WIDTH * ROWS as i32 + down / ITEM_HEIGHT;
    let index = area.has(place).then(|| usize::try_from(index).ok()).flatten()?;
    (index < COUNT).then_some(index)
}

fn icon(opens: Opens) -> Icon {
    match opens {
        Opens::Files => Icon::Folder,
        Opens::Machine => Icon::Bars,
        Opens::Welcome | Opens::About => Icon::Information,
        Opens::Program(_) | Opens::Restart | Opens::PowerOff => Icon::Program,
    }
}

pub fn draw_selection(surface: &mut Surface, area: Area) {
    let Area { x, y, width, height } = area;
    surface.bar(x, y, width, height, color::SELECTED);
    surface.bar(x, y, 2, height, color::MAGENTA);
}

pub fn draw(surface: &mut Surface, layout: &Layout, selected: usize) {
    let area = area(layout);
    surface.bar(area.x, area.y, area.width, area.height, color::PANEL);
    surface.bar(area.x, area.y, area.width, 2, color::CYAN);
    for column in 1..COLUMNS as i32 {
        surface.bar(area.x + column * ITEM_WIDTH, area.y + 4, 1, area.height - 8, color::BORDER);
    }
    surface.glowing_border(area, color::CYAN);
    surface.corners(area.grown(2), 10);
    for (index, (label, opens)) in ITEMS.into_iter().enumerate() {
        let x = area.x + (index / ROWS) as i32 * ITEM_WIDTH;
        let y = area.y + 4 + (index % ROWS) as i32 * ITEM_HEIGHT;
        let is_selected = index == selected;
        if is_selected {
            draw_selection(surface, Area::new(x + 2, y, ITEM_WIDTH - 4, ITEM_HEIGHT));
        }
        icons::draw(surface, icon(opens), x + 8, y + (ITEM_HEIGHT - icons::SIZE) / 2);
        let color = if is_selected { color::TEXT } else { color::DIM_TEXT };
        surface.label(x + 28, y + 2, label.as_bytes(), color);
    }
}
