use terminal::editor::{Editor, History, Step};
use terminal::keys::{INTERRUPT, Keys, MOST_PASTED, UP, sequence_of, without_control_mark};
use terminal::{MOST_COLUMNS, Terminal};

fn after(text: &str) -> (Terminal, Vec<u8>) {
    let mut terminal = Terminal::new();
    terminal.resize(24, 6);
    let mut answers = Vec::new();
    terminal.write(text.as_bytes(), &mut |answer| answers.extend(answer)).unwrap();
    (terminal, answers)
}

fn row(terminal: &Terminal, row: usize) -> String {
    let line: String = (0..terminal.size().0).map(|column| char::from(terminal.cell(row, column).glyph)).collect();
    line.trim_end().to_string()
}

#[test]
fn a_screen_nobody_wrote_to_is_empty() {
    let mut terminal = Terminal::new();
    let looks_empty = |terminal: &Terminal| {
        let (columns, lines) = terminal.size();
        let is_blank = |row| (0..columns).all(|column| terminal.cell(row, column).glyph == b' ');
        (0..=lines).all(is_blank) && terminal.caret() == Some((0, 0, b' '))
    };
    assert!(looks_empty(&terminal));
    terminal.resize(24, 6);
    assert!(looks_empty(&terminal));
    terminal.select_word(0, 0);
    terminal.start_selection(0, 0);
    terminal.extend_selection(1, 5);
    assert_eq!(terminal.selected_text(&mut [0; 64]), Some(1));
    terminal.clear();
    assert!(looks_empty(&terminal));
}

#[test]
fn text_and_cursor_after_what_programs_send() {
    let cases = [
        ("a line that fits does not scroll", "TOP\n\x1b[6;1H123456789012345678901234", 0, "TOP", (23, 5)),
        ("the next character wraps and scrolls", "\x1b[6;1H123456789012345678901234A", 5, "A", (1, 5)),
        ("a long colour leaves no text", "\x1b[38;2;255;255;255;48;2;0;0;0mZ", 0, "Z", (1, 0)),
        ("a full-screen program covers the screen", "PRIMARY\n\x1b[?1049h", 0, "", (0, 0)),
        ("and uncovers it", "PRIMARY\n\x1b[?1049hALT\x1b[?1049l", 0, "PRIMARY", (0, 1)),
        ("the cursor goes back to where it was saved", "\x1b[3;5H\x1b[s\x1b[1;1H\x1b[u", 2, "", (4, 2)),
        ("a region scrolls alone", "R0\nR1\nR2\nR3\nR4\x1b[2;4r\x1b[4;1H\n", 1, "R2", (0, 3)),
        ("and leaves the line below", "R0\nR1\nR2\nR3\nR4\x1b[2;4r\x1b[4;1H\n", 4, "R4", (0, 3)),
        ("a tab goes to the next stop", "ab\tc", 0, "ab      c", (9, 0)),
        ("a bell shows nothing", "x\x07y", 0, "xy", (2, 0)),
        ("erasing backwards", "ABCDE\x1b[1;3H\x1b[1J", 0, "   DE", (2, 0)),
        ("deleting a character", "ABCDE\x1b[1;2H\x1b[P", 0, "ACDE", (1, 0)),
        ("inserting two", "ABCDE\x1b[1;2H\x1b[2@", 0, "A  BCDE", (1, 0)),
        ("inserting a line", "R0\nR1\nR2\x1b[2;1H\x1b[L", 2, "R1", (0, 1)),
        ("deleting a line", "R0\nR1\nR2\x1b[1;1H\x1b[M", 0, "R1", (0, 0)),
        ("a character set changes nothing", "\x1b(Bok", 0, "ok", (2, 0)),
        ("hidden strings show nothing", "\x1bPtmux;x\x1b\\\x1b_apc\x1b\\\x1b]0;title\x07ok", 0, "ok", (2, 0)),
        ("a private sequence is not a colour", "\x1b[3;3H\x1b[>4;2mX", 2, "  X", (3, 2)),
        ("a huge number stops at the edge", "\x1b[99999999999999C\x1b[2147483647B", 0, "", (23, 5)),
    ];
    for (rule, text, line, wanted, cursor) in cases {
        let (terminal, _) = after(text);
        assert_eq!((row(&terminal, line).as_str(), terminal.cursor()), (wanted, cursor), "{rule}");
    }
}

#[test]
fn colours_and_answers() {
    let color = |text: &str| {
        let cell = after(text).0.cell(0, 0);
        (cell.color, cell.background)
    };
    assert_eq!(color("\x1b[31mr"), (2, None));
    assert_eq!(color("\x1b[31m\x1b[1mb"), (13, None), "bold after a colour makes it brighter");
    assert_eq!(color("\x1b[32m\x1b[7mi"), (1, Some(0)));
    assert_eq!(color("\x1b[41mr"), (0, Some(2)));
    assert_eq!(color("\x1b[101mr"), (0, Some(13)), "bright backgrounds have their own colours");
    assert_eq!(after("\x1b[4;3H\x1b[6n").1, b"\x1b[4;3R");
}

#[test]
fn lines_that_leave_the_screen_can_be_looked_at() {
    let (mut terminal, _) = after("\x1b[31mRED\x1b[0m\n\n\n\n\n\n\n");
    assert!(terminal.look_further_back(4));
    assert_eq!((row(&terminal, 0).as_str(), terminal.cell(0, 0).color), ("RED", 2));
    terminal.write(b"\x1b[3J", &mut |_| {}).unwrap();
    assert_eq!(terminal.kept(), (0, 0));
}

fn type_line(terminal: &mut Terminal, keys: &[u8]) -> (Step, Vec<u8>) {
    let mut history = History::new();
    let mut editor = Editor::new(terminal, &history, 100).unwrap();
    let last = keys.iter().map(|&key| editor.take(terminal, &mut history, key)).last().unwrap();
    (last, editor.text().to_vec())
}

#[test]
fn clearing_the_screen_after_the_line_scrolled_keeps_the_cursor_on_it() {
    const CLEAR: u8 = 0x8C;
    let (mut terminal, _) = after("\x1b[6;20H");
    let start_of_line = 0x81;
    let keys = [&[b'x'; 40][..], &[start_of_line, CLEAR, b'y']].concat();
    type_line(&mut terminal, &keys);
    assert!(terminal.cursor().1 < 6 && (0..6).any(|line| row(&terminal, line).contains('y')));
}

#[test]
fn an_interrupted_line_is_empty() {
    let (mut terminal, _) = after("$ ");
    assert_eq!(type_line(&mut terminal, &[b'l', b's', INTERRUPT]), (Step::Interrupted, Vec::new()));
    assert_eq!(row(&terminal, 0), "$ ls^C");
}

#[test]
fn pasted_text_comes_before_typed_keys_and_can_be_marked() {
    let mut keys = Keys::new();
    keys.push(b'z');
    keys.paste(b"ab", true);
    let all: Vec<u8> = std::iter::from_fn(|| keys.take()).collect();
    assert_eq!(all, b"\x1b[200~ab\x1b[201~z");
    keys.paste(&[b'x'; 5000], true);
    assert_eq!(keys.len(), MOST_PASTED);
    (0..1000).for_each(|_| keys.push(b'k'));
    assert_eq!(keys.len(), MOST_PASTED + 127);
    keys.forget_typed();
    assert_eq!(keys.len(), MOST_PASTED);
}

#[test]
fn control_keys_have_their_own_codes() {
    assert_eq!(sequence_of(UP), Some(&b"\x1b[A"[..]));
    assert_eq!([0x83, b'a', 0x80, 0xF0].map(without_control_mark), [Some(3), Some(b'a'), None, None]);
}

#[test]
fn every_byte_is_safe_at_every_size() {
    const BYTES: &[u8] = b"\x1b\x1b\x1b\x1b[[[[;0123456789HABCDJKLMPSTXrmhlnsu@?\n\t\x08 x";
    let mut rng = testkit::Rng::new(7);
    for _ in 0..300 {
        let mut terminal = Terminal::new();
        for _ in 0..40 {
            terminal.resize(rng.below(200) as i32, rng.below(70) as i32);
            let text: Vec<u8> = (0..60).map(|_| BYTES[rng.below(BYTES.len() as u32)]).collect();
            terminal.write(&text, &mut |_| {}).unwrap();
            terminal.look_further_back(rng.below(90));
            (0..56).for_each(|row| assert!(terminal.cell(row, MOST_COLUMNS - 1).color < 16));
        }
    }
}
