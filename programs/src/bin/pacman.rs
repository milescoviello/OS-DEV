#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, pressed};
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, sleep_ms, uptime_ms};

const COLUMNS: usize = 19;
const MAP: [&[u8; COLUMNS]; 13] = [
    b"###################",
    b"#O...............O#",
    b"#.##.##.###.##.##.#",
    b"#.................#",
    b"#.##.#.#####.#.##.#",
    b"#....#..GGG..#....#",
    b"#.##.#.#####.#.##.#",
    b"#.................#",
    b"#.##.##.###.##.##.#",
    b"#.................#",
    b"#.##.##.....##.##.#",
    b"#O.......P.......O#",
    b"###################",
];
const YOU: Place = Place { x: 9, y: 11 };
const HOMES: [Place; 4] = [Place { x: 8, y: 5 }, Place { x: 9, y: 5 }, Place { x: 10, y: 5 }, Place { x: 9, y: 5 }];
const WAYS: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];
const STEP_MS: u64 = 150;
const TICK_MS: u32 = 15;
const FRIGHT: u32 = 45;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Place {
    x: i32,
    y: i32,
}

impl Place {
    fn next(self, [across, down]: [i32; 2]) -> Self {
        Self { x: self.x + across, y: self.y + down }
    }

    fn distance(self, other: Self) -> i32 {
        (self.x - other.x).pow(2) + (self.y - other.y).pow(2)
    }
}

#[derive(Clone, Copy)]
struct Ghost {
    place: Place,
    direction: [i32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Plays,
    Lost,
    Won,
}

struct Game {
    maze: [[u8; COLUMNS]; MAP.len()],
    you: Place,
    direction: [i32; 2],
    wanted: [i32; 2],
    ghosts: [Ghost; HOMES.len()],
    score: u32,
    lives: u32,
    fright: u32,
    ticks: u32,
    state: State,
    message: &'static str,
}

impl Game {
    fn new() -> Self {
        let empty = |cell| if matches!(cell, b'P' | b'G') { b' ' } else { cell };
        let mut game = Self {
            maze: MAP.map(|row| row.map(empty)),
            you: YOU,
            direction: [0; 2],
            wanted: [0; 2],
            ghosts: HOMES.map(|place| Ghost { place, direction: [0; 2] }),
            score: 0,
            lives: 3,
            fright: 0,
            ticks: 0,
            state: State::Plays,
            message: "Eat the dots! (arrows)",
        };
        game.go_home();
        game
    }

    fn go_home(&mut self) {
        (self.you, self.direction, self.wanted, self.fright) = (YOU, [0; 2], [0; 2], 0);
        for (index, (ghost, place)) in self.ghosts.iter_mut().zip(HOMES).enumerate() {
            *ghost = Ghost { place, direction: [if index % 2 == 1 { 1 } else { -1 }, 0] };
        }
    }

    fn is_wall(&self, place: Place) -> bool {
        let row = usize::try_from(place.y).ok().and_then(|y| self.maze.get(y));
        row.and_then(|row| row.get(usize::try_from(place.x).ok()?)).is_none_or(|&cell| cell == b'#')
    }

    fn walk(&mut self) {
        if self.wanted != [0; 2] && !self.is_wall(self.you.next(self.wanted)) {
            self.direction = self.wanted;
        }
        let next = self.you.next(self.direction);
        if self.direction == [0; 2] || self.is_wall(next) {
            return;
        }
        self.you = next;
        let cell = &mut self.maze[next.y as usize][next.x as usize];
        match core::mem::replace(cell, b' ') {
            b'.' => {
                self.score += 10;
                beep(900, 8);
            }
            b'O' => {
                self.score += 50;
                self.fright = FRIGHT;
                beep(500, 40);
            }
            _ => {}
        }
        if !self.maze.as_flattened().iter().any(|cell| matches!(cell, b'.' | b'O')) {
            (self.state, self.message) = (State::Won, "You cleared the maze - YOU WIN!");
        }
    }

    fn move_ghost(&mut self, index: usize, random: &mut Random) {
        let Ghost { place, direction } = self.ghosts[index];
        let back = direction.map(|step| -step);
        let mut best = None;
        for way in WAYS.into_iter().filter(|&way| way != back && !self.is_wall(place.next(way))) {
            let distance = place.next(way).distance(self.you);
            let value = if self.fright > 0 { distance } else { -distance } + random.below(3) as i32;
            if best.is_none_or(|(most, _)| value > most) {
                best = Some((value, way));
            }
        }
        let way = best.map(|(_, way)| way).or_else(|| WAYS.into_iter().find(|&way| !self.is_wall(place.next(way))));
        if let Some(direction) = way {
            self.ghosts[index] = Ghost { place: place.next(direction), direction };
        }
    }

    fn meet_ghosts(&mut self) {
        for (index, home) in HOMES.into_iter().enumerate() {
            if self.ghosts[index].place != self.you {
                continue;
            }
            if self.fright == 0 {
                return self.lose_life();
            }
            self.ghosts[index] = Ghost { place: home, direction: [1, 0] };
            self.score += 200;
            beep(1400, 60);
        }
    }

    fn lose_life(&mut self) {
        self.lives -= 1;
        beep(140, 250);
        if self.lives == 0 {
            (self.state, self.message) = (State::Lost, "Game over.  r = play again");
        } else {
            self.message = "Caught!  ";
            self.go_home();
        }
    }

    fn step(&mut self, random: &mut Random) {
        self.ticks += 1;
        self.walk();
        if self.state == State::Plays {
            self.meet_ghosts();
        }
        if self.state != State::Plays {
            return;
        }
        let ghosts_move = if self.fright > 0 { self.ticks.is_multiple_of(2) } else { !self.ticks.is_multiple_of(4) };
        if ghosts_move {
            (0..self.ghosts.len()).for_each(|index| self.move_ghost(index, random));
        }
        self.meet_ghosts();
        self.fright = self.fright.saturating_sub(1);
    }

    fn cell(&self, x: usize, y: usize) -> (u8, Color) {
        let place = Place { x: x as i32, y: y as i32 };
        if place == self.you {
            return (b'C', Sky);
        }
        if self.ghosts.iter().any(|ghost| ghost.place == place) {
            return if self.fright > 0 { (b'&', Lime) } else { (b'M', Gold) };
        }
        match self.maze[y][x] {
            cell @ b'#' => (cell, White),
            cell @ b'.' => (cell, Grey),
            cell => (cell, Mint),
        }
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "  Pac-Man");
        print!(in Green, "  score ");
        print!(in Red, "{}", self.score);
        print!(in Green, "  lives ");
        print!(in Gold, "{}", self.lives);
        print!(in Green, "  best ");
        print!(in Sky, "{}\n", best.best);
        for y in 0..MAP.len() {
            print!(" ");
            print_cells((0..COLUMNS).map(|x| self.cell(x, y)));
            print!("\n");
        }
        ulib::set_color(if self.state == State::Plays { Green } else { Red });
        print!("  {}", self.message);
        print!(in Green, "\n  arrows steer   r reset   q quit\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut best = Score::load("PACMAN.HI");
    let mut game = Game::new();
    game.show(&best);
    let mut last = uptime_ms();
    loop {
        for key in pressed() {
            match key {
                b'q' | b'Q' => return,
                b'r' | b'R' => {
                    game = Game::new();
                    game.show(&best);
                    last = uptime_ms();
                }
                UP => game.wanted = [0, -1],
                DOWN => game.wanted = [0, 1],
                LEFT => game.wanted = [-1, 0],
                RIGHT => game.wanted = [1, 0],
                _ => {}
            }
        }
        let now = uptime_ms();
        if game.state == State::Plays && now - last >= STEP_MS {
            last = now;
            game.step(&mut random);
            if game.state != State::Plays {
                best.raise_to(game.score);
            }
            game.show(&best);
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
