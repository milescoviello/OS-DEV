#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::*;
use ulib::console::read_line;
use ulib::{print, set_color};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Key,
    Sword,
    Torch,
    Gold,
}

const ITEMS: [(Item, &str); 4] =
    [(Item::Key, "key"), (Item::Sword, "sword"), (Item::Torch, "torch"), (Item::Gold, "gold")];

struct Room {
    name: &'static str,
    description: &'static str,
    ways: [Option<usize>; 4],
    item: Option<Item>,
}

const CAVE: usize = 5;
const ROOMS: [Room; 6] = [
    Room {
        name: "Entrance",
        description: "A cold stone entrance. A passage leads east.",
        ways: [None, None, Some(1), None],
        item: None,
    },
    Room {
        name: "Hall",
        description: "A torchlit hall. Ways lead west, north, east, and down.",
        ways: [Some(2), Some(4), Some(3), Some(0)],
        item: None,
    },
    Room {
        name: "Library",
        description: "Dusty shelves line a quiet library. Stairs lead down.",
        ways: [None, Some(1), None, None],
        item: Some(Item::Key),
    },
    Room {
        name: "Armory",
        description: "An old armory, racks mostly bare. A door leads west.",
        ways: [None, None, None, Some(1)],
        item: Some(Item::Sword),
    },
    Room {
        name: "Cellar",
        description: "A damp cellar. A dark tunnel yawns to the east; stairs lead up.",
        ways: [Some(1), None, Some(CAVE), None],
        item: Some(Item::Torch),
    },
    Room {
        name: "Cave",
        description: "By your torchlight, a heap of GOLD glitters!",
        ways: [None, None, None, Some(4)],
        item: Some(Item::Gold),
    },
];

struct Game {
    room: usize,
    carried: Vec<Item>,
}

fn name(item: Item) -> &'static str {
    ITEMS[item as usize].1
}

fn print_name(item: Item) {
    print!(in Yellow, "{}", name(item));
    set_color(Green);
}

impl Game {
    fn is_dark(&self) -> bool {
        self.room == CAVE && !self.carried.contains(&Item::Torch)
    }

    fn item_here(&self) -> Option<Item> {
        ROOMS[self.room].item.filter(|item| !self.carried.contains(item))
    }

    fn describe(&self) {
        let Room { name, description, .. } = &ROOMS[self.room];
        print!("\n");
        print!(in Cyan, "{name}");
        print!(in Green, "\n");
        if self.is_dark() {
            return print!("It is too dark to see anything. You need a light.\n");
        }
        print!("{description}\n");
        if let Some(item) = self.item_here() {
            print!("You see a ");
            print_name(item);
            print!(" here.\n");
        }
    }

    fn take(&mut self) {
        if self.is_dark() {
            return print!("You grope in the dark and find nothing.\n");
        }
        let Some(item) = self.item_here() else { return print!("There is nothing here to take.\n") };
        self.carried.push(item);
        print!("You take the ");
        print_name(item);
        print!(".\n");
        if item == Item::Gold {
            print!(in Lime, "\n*** You hoist the gold and stride out, rich. You win! ***\n");
            print!(in Green, "(type 'quit', or 'look' to linger)\n");
        }
    }

    fn list_carried(&self) {
        print!("You are carrying:");
        let carried = ITEMS.into_iter().filter(|(item, _)| self.carried.contains(item));
        for (index, (item, _)) in carried.enumerate() {
            print!("{}", if index > 0 { ", " } else { " " });
            print_name(item);
        }
        print!("{}", if self.carried.is_empty() { " nothing.\n" } else { "\n" });
    }

    fn go(&mut self, way: usize) {
        let Some(room) = ROOMS[self.room].ways[way] else { return print!("You can't go that way.\n") };
        self.room = room;
        self.describe();
    }
}

fn run() {
    let mut game = Game { room: 0, carried: Vec::new() };
    print!(in Cyan, "  == The Cellar of Gold ==\n");
    print!(in Green, "A tiny text adventure. Type 'help' for commands.\n");
    game.describe();
    let mut room = [0; 39];
    loop {
        print!(in Lime, "\n> ");
        set_color(Green);
        match read_line(&mut room) {
            b"" => {}
            b"n" | b"north" => game.go(0),
            b"s" | b"south" => game.go(1),
            b"e" | b"east" => game.go(2),
            b"w" | b"west" => game.go(3),
            b"look" | b"l" => game.describe(),
            b"take" | b"get" | b"t" => game.take(),
            b"i" | b"inv" | b"inventory" => game.list_carried(),
            b"help" | b"h" | b"?" => print!("commands: n s e w, look, take, i (inventory), help, quit\n"),
            b"quit" | b"q" => return,
            _ => print!("I don't understand that.\n"),
        }
    }
}

ulib::main!(run);
