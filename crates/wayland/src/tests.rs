mod machine;
mod pictures;
mod rules;

use std::vec::Vec;

use testkit::{Recording, Rng};

use crate::{Area, Change, Format, MOST_WINDOWS, Server};
use machine::{FILE_BYTES, FILES, Machine};

const SESSIONS: u64 = 60;
const STEPS: usize = 400;
const IDS: usize = 64;
const MOST_ENDS: usize = 48;
const PLENTY: usize = 1 << 15;
const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;

const REQUESTS: [&str; 108] = [
    "C0ns",
    "C0ns",
    "C1nr",
    "H0npfyS_",
    "H0npfyS_",
    "p0nbL_",
    "p0nbL_",
    "p0nbL_",
    "p1!",
    "p2S_",
    "b0!",
    "s0!",
    "s1obi_i_",
    "s1obi_i_",
    "s1obi_i_",
    "s1obi_i_",
    "s1z_i_i_",
    "s2i_i_i_i_",
    "s3N_",
    "s3N_",
    "s4or",
    "s5or",
    "s5z_",
    "s6",
    "s6",
    "s6",
    "s6",
    "s6",
    "s6",
    "s7i_",
    "s8i_",
    "s9i_i_i_i_",
    "s9i_i_i_i_",
    "s9i_i_i_i_",
    "sai_i_",
    "r0!",
    "r1i_i_i_i_",
    "r1i_i_i_i_",
    "r2i_i_i_i_",
    "B0!",
    "B1nceses",
    "B1nceses",
    "c0!",
    "c1i_i_",
    "c1i_i_",
    "c2os",
    "c3os",
    "c4",
    "c5",
    "S0nm",
    "S1nk",
    "S2N_",
    "S3!",
    "m0i_osi_i_",
    "m0i_z_i_i_",
    "m1!",
    "k0!",
    "O0!",
    "D0nw",
    "D1nvoS",
    "w0t_",
    "w1!",
    "w2i_",
    "v0z_z_z_i_",
    "v1owi_",
    "v2!",
    "W0!",
    "W1nq",
    "W2nxes",
    "W2nxes",
    "W3i_",
    "q0!",
    "q1i_i_",
    "q2i_i_i_i_",
    "q3i_",
    "q4i_",
    "q5i_",
    "q6i_i_",
    "x0!",
    "x1nt",
    "x1nt",
    "x2nuoxoq",
    "x3i_i_i_i_",
    "x4i_",
    "t0!",
    "t1ot",
    "t2t_",
    "t2t_",
    "t3t_",
    "t7i_i_",
    "t9",
    "ta",
    "tbz_",
    "tc",
    "td",
    "u0!",
    "u1oSi_",
    "u2oqi_",
    "A0",
    "A1nT",
    "A2t_os",
    "T0i_oS",
    "T1t_",
    "T2os",
    "T3",
    "T4!",
    "G0i_",
    "?0",
];

struct Client {
    kinds: [u8; IDS],
}

struct Session<'a> {
    server: &'a mut Server<Machine>,
    rng: Rng,
    clients: Vec<Client>,
}

impl Client {
    fn new_id(&mut self, rng: &mut Rng, kind: u8) -> u32 {
        let mut id = 2 + rng.below(IDS as u32 - 2);
        for _ in 0..1000 {
            if self.kinds[id] == 0 {
                break;
            }
            id = 2 + rng.below(IDS as u32 - 2);
        }
        self.kinds[id] = kind;
        id as u32
    }

    fn known_id(&self, rng: &mut Rng, kind: u8) -> u32 {
        let start = rng.below(IDS as u32);
        let known = (0..IDS).map(|step| (start + step) % IDS).find(|&id| self.kinds[id] == kind);
        known.unwrap_or(0) as u32
    }
}

fn put(message: &mut Vec<u8>, word: u32) {
    message.extend(word.to_le_bytes());
}

fn put_text(message: &mut Vec<u8>, rng: &mut Rng) {
    const TEXTS: [&str; 5] =
        ["", "a", "Page title", "xyz", "a title that is much longer than the sixty-four bytes there is room for"];
    let text = TEXTS[rng.below(5)];
    let len = text.len() + 1;
    put(message, if rng.below(30) != 0 { len } else { 5000 + len } as u32);
    message.extend(text.bytes());
    message.resize(message.len() + len.next_multiple_of(4) - text.len(), 0);
}

fn small(rng: &mut Rng, limit: u32) -> u32 {
    rng.below(limit) as u32
}

impl Session<'_> {
    fn host(&mut self) -> &mut Machine {
        self.server.host_mut()
    }

    fn put_argument(&mut self, client: usize, message: &mut Vec<u8>, what: u8, kind: u8) {
        const SIZES: [u32; 6] = [4096, 8192, 16384, 30000, 65536, 100_000];
        let rng = &mut self.rng;
        let ids = &mut self.clients[client];
        match what {
            b'n' => put(message, ids.new_id(rng, kind)),
            b'N' => put(message, 200 + small(rng, 1000)),
            b'o' => {
                let id = if rng.below(25) != 0 { ids.known_id(rng, kind) } else { small(rng, IDS as u32) };
                put(message, id);
            }
            b'e' => put(message, ids.known_id(rng, kind)),
            b'z' => put(message, 0),
            b'i' => put(message, small(rng, 200).wrapping_sub(40)),
            b't' => put_text(message, rng),
            b'S' => put(message, SIZES[rng.below(6)]),
            b'f' => {
                if rng.below(12) != 0 && self.server.host_mut().ends[client].files.len() < 8 {
                    let file = rng.below(FILES as u32);
                    self.server.host_mut().ends[client].files.push_back(file);
                }
            }
            b'L' => {
                let width = 1 + small(rng, 40);
                let extra = u32::from(rng.below(4) == 0);
                put(message, small(rng, 20) * 256);
                put(message, width);
                put(message, 1 + small(rng, 40));
                put(message, if rng.below(15) != 0 { width * 4 + extra * 32 } else { width * 3 });
                let format = if rng.below(15) != 0 { small(rng, 2) } else { 7 };
                put(message, format);
            }
            _ => unreachable!("no such argument"),
        }
    }

    fn finish_message(&mut self, client: usize, mut message: Vec<u8>, object: u32, opcode: u32) {
        let second = (message.len() as u32) << 16 | opcode;
        message[..4].copy_from_slice(&object.to_le_bytes());
        message[4..8].copy_from_slice(&second.to_le_bytes());
        if self.rng.below(150) == 0 {
            let place = 4 + self.rng.below(4);
            message[place] ^= 1 << self.rng.below(8);
            self.host().ends[client].is_closed = true;
        }
        self.host().ends[client].receive(&message);
    }

    fn request(&mut self, client: usize, object: u32, opcode: u32, arguments: &[u32]) {
        let mut message = Vec::from([0; 8]);
        arguments.iter().for_each(|&argument| put(&mut message, argument));
        self.finish_message(client, message, object, opcode);
    }

    fn send_request(&mut self, client: usize) {
        for _ in 0..20 {
            let request = REQUESTS[self.rng.below(REQUESTS.len() as u32)].as_bytes();
            let object = self.clients[client].known_id(&mut self.rng, request[0]);
            if object == 0 {
                continue;
            }
            let mut message = Vec::from([0; 8]);
            if request[2..] == *b"!" {
                self.clients[client].kinds[object as usize] = 0;
            } else {
                for &[what, kind] in request[2..].as_chunks().0 {
                    self.put_argument(client, &mut message, what, kind);
                }
            }
            let opcode = char::from(request[1]).to_digit(16).unwrap();
            return self.finish_message(client, message, object, opcode);
        }
    }

    fn new_id(&mut self, client: usize, kind: u8) -> u32 {
        self.clients[client].new_id(&mut self.rng, kind)
    }

    fn known_id(&mut self, client: usize, kind: u8) -> u32 {
        self.clients[client].known_id(&mut self.rng, kind)
    }

    fn open_window(&mut self, client: usize) {
        let [surface, role, window, pool, buffer, child, link, region] =
            *b"sxtpbscr".each_ref().map(|&kind| self.new_id(client, kind)).as_array().unwrap();
        let (width, height) = (10 + small(&mut self.rng, 60), 10 + small(&mut self.rng, 60));
        let file = self.rng.below(FILES as u32);
        self.host().files[file].room.set(FILE_BYTES);
        if self.host().ends[client].files.len() < 8 {
            self.host().ends[client].files.push_back(file);
        }
        let compositor = self.known_id(client, b'C');
        self.request(client, compositor, 0, &[surface]);
        let shell = self.known_id(client, b'W');
        self.request(client, shell, 2, &[role, surface]);
        self.request(client, role, 1, &[window]);
        let mut message = Vec::from([0; 8]);
        put_text(&mut message, &mut self.rng);
        self.finish_message(client, message, window, 2);
        let shm = self.known_id(client, b'H');
        self.request(client, shm, 0, &[pool, FILE_BYTES as u32]);
        let start = small(&mut self.rng, 8) * 64;
        let format = small(&mut self.rng, 2);
        self.request(client, pool, 0, &[buffer, start, width, height, width * 4, format]);
        self.request(client, surface, 1, &[buffer, 0, 0]);
        let callback = 700 + small(&mut self.rng, 100);
        self.request(client, surface, 3, &[callback]);
        self.request(client, surface, 6, &[]);
        for (opcode, kind) in [(0, b'm'), (1, b'k')] {
            let seat = self.known_id(client, b'S');
            let id = self.new_id(client, kind);
            self.request(client, seat, opcode, &[id]);
        }
        let compositor = self.known_id(client, b'C');
        self.request(client, compositor, 0, &[child]);
        let subcompositor = self.known_id(client, b'B');
        self.request(client, subcompositor, 1, &[link, child, surface]);
        let place = [small(&mut self.rng, 20), small(&mut self.rng, 20)];
        self.request(client, link, 1, &place);
        let compositor = self.known_id(client, b'C');
        self.request(client, compositor, 1, &[region]);
        if self.rng.below(3) != 0 {
            let area = [10, 10, 30, 30].map(|limit| small(&mut self.rng, limit));
            self.request(client, region, 1, &area);
        }
        if self.rng.below(2) != 0 {
            self.request(client, child, 5, &[region]);
        }
        self.request(client, child, 1, &[buffer, 0, 0]);
        self.request(client, child, 6, &[]);
    }

    fn bind_globals(&mut self, client: usize) {
        self.request(client, DISPLAY, 1, &[REGISTRY]);
        self.clients[client].kinds[REGISTRY as usize] = b'R';
        for (kind, name) in b"CBDHOSWAG".iter().zip(1..) {
            if self.rng.below(10) == 0 {
                continue;
            }
            let version = 1 + small(&mut self.rng, 7);
            let id = self.new_id(client, *kind);
            self.request(client, REGISTRY, 0, &[name, 6, u32::from_le_bytes(*b"name"), 0, version, id]);
        }
        self.request(client, DISPLAY, 0, &[500]);
        if self.rng.below(4) != 0 {
            self.open_window(client);
        }
    }

    fn change_connections(&mut self) {
        let count = self.clients.len();
        if self.rng.below(3) == 0 {
            let end = self.rng.below(count as u32 + 1);
            if end < count {
                self.host().ends[end].is_closed = true;
            }
        } else if count < MOST_ENDS {
            let piece = 1 + self.rng.below(4000);
            self.host().connect(PLENTY, piece);
            self.clients.push(Client { kinds: [0; IDS] });
            self.bind_globals(count);
        }
    }

    fn press_something(&mut self) {
        const HELD: [u32; 8] = [42, 54, 29, 97, 56, 100, 125, 126];
        let place = [70, 70].map(|limit| self.rng.below(limit) as i32 - 5);
        let kind = self.rng.below(9);
        let value = self.rng.next_u64() as u32;
        let (is_pressed, client) = (value >> 8 & 1 == 1, (value % 5).checked_sub(1).map(|client| client as usize));
        match kind {
            0 => self.server.focus(client),
            1 => self.server.put_pointer_over(client),
            2 => self.server.leave_pointer(),
            3 | 4 => self.server.move_pointer(place),
            5 => self.server.press_button(place, 0x110 + value % 3, is_pressed),
            6 => self.server.turn_wheel(place, (value % 7) as i32 - 3),
            7 => self.server.press_key(1 + value % 100, is_pressed),
            _ => self.server.press_key(HELD[value as usize % 8], is_pressed),
        }
    }

    fn act(&mut self) {
        let passed = self.rng.below(20) as u64;
        self.host().now += passed;
        match self.rng.below(40) {
            0 => self.change_connections(),
            1..8 => self.press_something(),
            8 => self.server.tick(),
            9 => {
                let file = self.rng.below(FILES as u32);
                let room = 4096 << self.rng.below(5);
                self.host().files[file].room.set(room);
            }
            _ if self.clients.is_empty() => {}
            _ => {
                let count = self.clients.len();
                let client = if self.rng.below(8) != 0 {
                    count - 1 - self.rng.below(count.min(3) as u32)
                } else {
                    self.rng.below(count as u32)
                };
                let room = if self.rng.below(6) != 0 { PLENTY } else { self.rng.below(60) };
                let piece = if self.rng.below(4) != 0 { PLENTY } else { 1 + self.rng.below(30) };
                let end = &mut self.host().ends[client];
                (end.room, end.piece) = (room, piece);
                (0..1 + self.rng.below(6)).for_each(|_| self.send_request(client));
            }
        }
    }

    fn look(&mut self) {
        self.host().fold_sent();
        for index in 0..MOST_WINDOWS {
            let mut layers = Vec::new();
            self.server.visit_layers(index, |layer| {
                let layout = layer.layout;
                let place = layer.memory.index() * FILE_BYTES + layout.start;
                layers.push(("layer", [layer.x.into(), layer.y.into(), place as i64]));
                let row = i64::from(layout.row_bytes) * 2 + i64::from(layout.format == Format::Argb);
                layers.push(("size", [layout.width.into(), layout.height.into(), row]));
            });
            let [width, height] = self.server.size(index).map(i64::from);
            let is_used = self.server.process(index).is_some();
            let process = self.server.process(index).unwrap_or(0);
            let title = Vec::from(self.server.title(index));
            let state = [is_used.into(), self.server.has_window(index).into(), process.into()];
            let host = self.host();
            host.note(b"client", state);
            host.note(&title, [width, height, layers.len() as i64 / 2]);
            layers.into_iter().for_each(|(what, numbers)| host.note(what.as_bytes(), numbers));
        }
        for index in 0..MOST_WINDOWS {
            while let Some(change) = self.server.take_change(index) {
                let Area { x, y, width, height } = match change {
                    Change::Window => Area::EMPTY,
                    Change::Part(area) => area,
                };
                self.host().note(b"change", [index as i64, x.into(), y.into()]);
                self.host().note(b"to", [width.into(), height.into(), 0]);
            }
        }
        let counts = self.server.counts();
        self.host().note(b"counts", [counts.commits.into(), counts.clients.into(), counts.messages.into()]);
    }
}

#[test]
fn works_like_the_c() {
    let mut recording = Recording::open("wayland");
    let mut server = Server::new(Machine::new());
    for seed in 0..SESSIONS {
        let mut rng = Rng::new(seed);
        for file in 0..FILES {
            server.host_mut().files[file].room.set(4096 << rng.below(5));
        }
        server.host_mut().ends.clear();
        server.host_mut().has_render_node = seed % 2 == 1;
        let mut session = Session { server: &mut server, rng, clients: Vec::new() };
        for step in 0..STEPS {
            session.act();
            session.server.poll();
            session.look();
            if step % 20 == 19 {
                recording.check_fold("steps", &mut session.host().fold);
            }
        }
        session.host().ends.iter_mut().for_each(|end| (end.is_closed, end.piece) = (true, PLENTY));
        (0..70).for_each(|_| session.server.poll());
        session.look();
        server.host_mut().fold_users();
        recording.check_fold("end", &mut server.host_mut().fold);
    }
    recording.finish();
}
