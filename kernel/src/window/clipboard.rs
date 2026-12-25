use crate::lock::Lock;

pub const MOST: usize = 2047;

struct Clipboard {
    text: [u8; MOST],
    len: usize,
}

static CLIPBOARD: Lock<Clipboard> = Lock::new(Clipboard { text: [0; MOST], len: 0 });

pub fn write(text: &[u8]) {
    let mut clipboard = CLIPBOARD.lock();
    let len = text.len().min(MOST);
    clipboard.text[..len].copy_from_slice(&text[..len]);
    clipboard.len = len;
}

pub fn read(out: &mut [u8]) -> usize {
    let clipboard = CLIPBOARD.lock();
    let len = clipboard.len.min(out.len());
    out[..len].copy_from_slice(&clipboard.text[..len]);
    len
}
