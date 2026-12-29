use core::fmt::{self, Write};

pub struct Embedded {
    name: &'static str,
    title: &'static str,
    image: &'static [u8],
}

macro_rules! programs {
    ($($name:literal $title:literal $file:literal)*) => {
        #[cfg(feature = "programs")]
        static ALL: &[Embedded] = &[$(Embedded {
            name: $name,
            title: $title,
            image: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../build/", $file, ".elf")),
        },)*];
    };
}

#[cfg(not(feature = "programs"))]
static ALL: &[Embedded] = &[];

programs! {
    "shell" "Shell" "shell"
    "clock" "Clock" "clock"
    "calc" "Calc" "calc"
    "snake" "Snake" "snake"
    "editor" "Editor" "editor"
    "2048" "2048" "g2048"
    "life" "Life" "life"
    "tetris" "Tetris" "tetris"
    "breakout" "Breakout" "breakout"
    "mines" "Mines" "mines"
    "sudoku" "Sudoku" "sudoku"
    "calendar" "Calendar" "calendar"
    "timer" "Timer" "timer"
    "mandel" "Mandelbrot" "mandel"
    "piano" "Piano" "piano"
    "maze" "Maze" "maze"
    "adv" "Adventure" "adv"
    "matrix" "Matrix" "matrix"
    "paint" "Paint" "paint"
    "hangman" "Hangman" "hangman"
    "jukebox" "Jukebox" "jukebox"
    "ttt" "Tic-Tac-Toe" "ttt"
    "bj" "Blackjack" "bj"
    "typing" "Typing Test" "typing"
    "simon" "Simon" "simon"
    "c4" "Connect Four" "c4"
    "wordle" "Wordle" "wordle"
    "pietest" "PIE Test" "pietest"
    "gfxdemo" "Graphics Demo" "gfxdemo"
    "scene3d" "3D Engine" "scene3d"
    "terrain" "Terrain" "terrain"
    "demoscene" "Demoscene" "demoscene"
    "doom" "DOOM" "doom"
    "quake" "Quake" "quake"
    "nes" "NES" "nes"
    "reversi" "Reversi" "reversi"
    "lights" "Lights Out" "lights"
    "fifteen" "15 Puzzle" "fifteen"
    "mastermind" "Mastermind" "mastermind"
    "pong" "Pong" "pong"
    "halflife" "Half-Life" "halflife"
    "memory" "Memory" "memory"
    "sokoban" "Sokoban" "sokoban"
    "battleship" "Battleship" "battleship"
    "pig" "Pig" "pig"
    "raycast" "Raycaster" "raycast"
    "tron" "Tron" "tron"
    "spaceinv" "Space Invaders" "spaceinv"
    "asteroids" "Asteroids" "asteroids"
    "flappy" "Flappy" "flappy"
    "gb" "Game Boy" "gb"
    "lander" "Lunar Lander" "lander"
    "yahtzee" "Yahtzee" "yahtzee"
    "checkers" "Checkers" "checkers"
    "gomoku" "Gomoku" "gomoku"
    "frogger" "Frogger" "frogger"
    "chess" "Chess" "chess"
    "vpoker" "Video Poker" "vpoker"
    "mancala" "Mancala" "mancala"
    "dotsbox" "Dots and Boxes" "dotsbox"
    "missile" "Missile Command" "missile"
    "pacman" "Pac-Man" "pacman"
    "solitaire" "Solitaire" "solitaire"
    "gems" "Gems" "gems"
    "columns" "Columns" "columns"
    "freecell" "FreeCell" "freecell"
    "spider" "Spider" "spider"
    "forth" "Forth" "forth"
    "hexedit" "Hex Editor" "hexedit"
    "sheet" "Spreadsheet" "sheet"
    "plot" "Graphing Calculator" "plot"
    "gpaint" "Paint" "gpaint"
    "gjson" "JSON Viewer" "gjson"
    "gregex" "Regex Tester" "gregex"
    "gdiff" "Diff Viewer" "gdiff"
    "garc" "Archive Browser" "garc"
    "ghash" "Hash / Checksum" "ghash"
    "aclock" "Analog Clock" "aclock"
    "sysgraph" "System Monitor" "sysgraph"
    "taskman" "Task Manager" "taskman"
    "gcal" "Calendar (gfx)" "gcal"
    "gauges" "Gauges" "gauges"
    "gsw" "Stopwatch" "gsw"
    "bclock" "Binary Clock" "bclock"
    "gfont" "Char Map" "gfont"
    "gtimer" "Countdown" "gtimer"
    "imgview" "Image Viewer" "imgview"
    "jsrun" "JavaScript" "jsrun"
    "imgdec" "Image decoder" "imgdec"
    "httpget" "HTTPS fetch" "httpget"
    "webview" "Browser" "webview"
    "gcalc" "Calculator" "gcalc"
    "gcolor" "Colour Picker" "gcolor"
    "gfire" "Fireworks" "gfire"
    "gmetro" "Metronome" "gmetro"
    "gconv" "Unit Convert" "gconv"
    "gbase" "Base Convert" "gbase"
    "gpass" "Password Gen" "gpass"
    "gclip" "Clipboard" "gclip"
    "gtodo" "To-Do" "gtodo"
    "gseq" "Sequencer" "gseq"
    "cc" "C Compiler" "cc"
    "crash" "Crash (core-dump demo)" "crash"
    "crashinfo" "Core-dump reader" "crashinfo"
    "httpd" "in-guest HTTP server" "httpd"
    "badcalls" "Bad pointers" "badcalls"
    "featuretest" "Kernel features" "featuretest"
    "sharedheap" "Shared heap" "sharedheap"
}

impl Embedded {
    pub fn title(&self) -> &'static [u8] {
        self.title.as_bytes()
    }

    pub fn image(&self) -> &'static [u8] {
        self.image
    }
}

pub fn find(name: &[u8]) -> Option<&'static Embedded> {
    ALL.iter().find(|program| program.name.as_bytes() == name)
}

pub fn name_with_title(title: &[u8]) -> Option<&'static str> {
    ALL.iter().find(|program| program.title() == title).map(|program| program.name)
}

pub fn print_names(out: &mut dyn Write) -> fmt::Result {
    ALL.iter()
        .enumerate()
        .try_for_each(|(index, program)| write!(out, "{}{}", if index > 0 { " " } else { "" }, program.name))
}
