use terminal::Terminal;
use terminal::editor::{Editor, History, Step};
use testkit::{Fold, Recording, Rng};

const NAMES: [&[u8]; 10] =
    [b"README.TXT", b"readme.old", b"src/", b"sr", b"SRC2/", b"notes.txt", b"Notes/", b"a", b"ab", b"abc"];

fn pick<T: Copy>(rng: &mut Rng, from: &[T]) -> T {
    from[rng.below(from.len() as u32)]
}

fn sequence(rng: &mut Rng) -> Vec<u8> {
    let count = rng.below(4);
    let mut out = b"\x1b[".to_vec();
    for i in 0..count {
        let most = if rng.below(3) != 0 { 12 } else { 110 };
        let number = rng.below(most);
        out.extend(format!("{}{number}", if i > 0 { ";" } else { "" }).bytes());
    }
    out.push(pick(rng, b"ABCDEFGHJKLMPSTXdfmnrsu@hlcHHJKmmm"));
    out
}

fn color(rng: &mut Rng) -> Vec<u8> {
    if rng.below(2) != 0 {
        let kind = if rng.below(2) != 0 { 38 } else { 48 };
        return format!("\x1b[{kind};5;{}m", rng.below(300)).into_bytes();
    }
    let kind = if rng.below(2) != 0 { 38 } else { 48 };
    let [red, green, blue] = [(); 3].map(|()| rng.below(256));
    format!("\x1b[1;{kind};2;{red};{green};{blue}m").into_bytes()
}

fn piece(rng: &mut Rng, has_covers: bool) -> Vec<u8> {
    match rng.below(13) {
        0..=4 => (0..1 + rng.below(20)).map(|_| 32 + rng.below(95) as u8).collect(),
        5 | 6 => vec![pick(rng, b"\n\n\n\n\r\t\t\x08\x07\x0B")],
        7 | 8 => sequence(rng),
        9 => color(rng),
        10 => {
            let mode = pick(rng, &[7, 25, 2004, 1, 1049, 1047][..if has_covers { 6 } else { 4 }]);
            format!("\x1b[?{mode}{}", if rng.below(2) != 0 { 'h' } else { 'l' }).into_bytes()
        }
        11 => match pick(rng, b"78DEMMDE=(\\") {
            b'(' if rng.below(8) == 0 => b"\x1bc".to_vec(),
            b'(' => b"\x1b(B".to_vec(),
            other => vec![0x1B, other],
        },
        _ if rng.below(3) == 0 => pick(
            rng,
            &[
                &b"\x1b]0;title\x07"[..],
                b"\x1bPtmux;x\x1b\\",
                b"\x1b_apc\x1b\\",
                b"\x1b]8;;\x1bx\x1b\\",
                b"\x1b[>4;2m",
                b"\x1b[=1c",
            ],
        )
        .to_vec(),
        _ => {
            let start = pick(rng, &[0x2500, 0xA0, 0x2190, 0x2580, 0x41]);
            let glyph = char::from_u32(start + rng.below(0x60) as u32).unwrap().to_string().into_bytes();
            if rng.below(8) != 0 { glyph } else { glyph[..1].to_vec() }
        }
    }
}

fn fold_screen(fold: &mut Fold, terminal: &mut Terminal) {
    let (columns, lines) = terminal.size();
    let (kept, back) = terminal.kept();
    for look in [back, kept, kept / 2] {
        terminal.look_at_newest();
        terminal.look_further_back(look);
        for row in 0..lines {
            for column in 0..columns {
                let cell = terminal.cell(row, column);
                fold.number(cell.glyph);
                fold.number(cell.color);
                fold.number(cell.background.map_or(0, |color| color + 1));
            }
        }
    }
    terminal.look_at_newest();
    terminal.look_further_back(back);
    let (x, y) = terminal.cursor();
    [x, y, kept, back].into_iter().for_each(|number| fold.number(number as i64));
    fold.number(terminal.hides_caret());
    fold.number(terminal.marks_pastes());
}

fn new_terminal(columns: i32, lines: i32) -> Terminal {
    let mut terminal = Terminal::new();
    terminal.resize(columns, lines);
    terminal
}

fn select_some(rng: &mut Rng, fold: &mut Fold, terminal: &mut Terminal) {
    let place = |rng: &mut Rng| (rng.below(70) as i32 - 5, rng.below(180) as i32 - 5);
    let (row, column) = place(rng);
    let is_new = if rng.below(2) != 0 {
        terminal.select_word(row, column)
    } else {
        terminal.start_selection(row, column);
        let (row, column) = place(rng);
        terminal.extend_selection(row, column)
    };
    let mut text = [0; 2047];
    let len = if is_new { terminal.selected_text(&mut text) } else { None }.unwrap_or(0);
    fold.bytes(&text[..len]);
}

#[test]
fn programs_draw_the_same_screens_as_with_the_c() {
    let mut recording = Recording::open("terminal");
    let (mut rng, mut fold) = (Rng::new(49), Fold::default());
    for i in 0..1500 {
        let has_covers = i % 3 != 0;
        let (columns, lines) = (20 + rng.below(150) as i32, 4 + rng.below(56) as i32);
        let mut terminal = new_terminal(columns, lines);
        for _ in 0..20 + rng.below(300) {
            let bytes = piece(&mut rng, has_covers);
            terminal.write(&bytes, &mut |answer| answer.iter().for_each(|&byte| fold.number(byte))).unwrap();
            match rng.below(60) {
                0 => {
                    terminal.look_at_part(rng.below(110) as i32 - 5, 100);
                }
                1 => select_some(&mut rng, &mut fold, &mut terminal),
                2 => terminal.set_color(rng.below(20) as u8),
                3 if !has_covers => {
                    let (columns, lines) = terminal.size();
                    let columns = columns as i32 - rng.below(9) as i32;
                    terminal.resize(columns, lines as i32 - rng.below(4) as i32);
                }
                4 if rng.below(4) == 0 => terminal.clear(),
                _ => {}
            }
        }
        fold_screen(&mut fold, &mut terminal);
        if i % 100 == 99 {
            recording.check_fold(&format!("screens {}", i / 100), &mut fold);
        }
    }
    lines(&mut recording, &mut rng, &mut fold);
    recording.finish();
}

fn key(rng: &mut Rng) -> u8 {
    const CONTROLS: [u8; 24] = [
        0x7F, 8, 0x11, 0x12, 0x13, 0x13, 0x13, 0x14, 0x81, 0x85, 0x8B, 0x95, 0x97, 0x84, 0x88, 0x82, 0x86, 0x8E, 0x90,
        9, 9, 9, 0x8C, 0x9A,
    ];
    match rng.below(8) {
        0..=2 => pick(rng, &CONTROLS),
        3 => 32 + rng.below(95) as u8,
        _ => pick(rng, b"rsnab R./2"),
    }
}

fn read_line(terminal: &mut Terminal, history: &mut History, room: usize, keys: &[u8]) -> Option<Vec<u8>> {
    let mut editor = Editor::new(terminal, history, room).unwrap();
    for &key in keys {
        match editor.take(terminal, history, key) {
            Step::More => {}
            Step::WantsNames => editor.complete(terminal, &NAMES),
            Step::Interrupted | Step::Done => return Some(editor.text().to_vec()),
        }
    }
    None
}

fn lines(recording: &mut Recording, rng: &mut Rng, fold: &mut Fold) {
    for i in 0..1500 {
        let (columns, lines) = (24 + rng.below(50) as i32, 6 + rng.below(18) as i32);
        let mut terminal = new_terminal(columns, lines);
        let mut history = History::new();
        for _ in 0..1 + rng.below(8) {
            let room = if rng.below(4) != 0 { 300 } else { 1 + rng.below(40) };
            let count = rng.below(120);
            terminal.write(b"\x1b[33m$ \x1b[0m", &mut |_| {}).unwrap();
            let mut keys: Vec<u8> = (0..count).map(|_| key(rng)).collect();
            keys.push(if rng.below(12) != 0 { b'\n' } else { 0x83 });
            let text = read_line(&mut terminal, &mut history, room, &keys).unwrap();
            fold.number(text.len() as i64);
            fold.bytes(&text);
        }
        fold_screen(fold, &mut terminal);
        let mut shown = String::new();
        for (number, line) in history.lines().enumerate() {
            shown += &format!("  {}  {}\n", number + 1, line.escape_ascii());
        }
        fold.bytes(shown.replace("\\\\", "\\").replace("\\\"", "\"").replace("\\'", "'").as_bytes());
        if i % 100 == 99 {
            recording.check_fold(&format!("lines {}", i / 100), fold);
        }
    }
}
