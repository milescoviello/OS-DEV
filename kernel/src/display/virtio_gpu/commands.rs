use super::{ANSWER_ROOM, Gpu, HEADER};
use crate::shared::Buffer;

const DISPLAY_INFO: u32 = 0x100;
const CREATE_2D: u32 = 0x101;
const REMOVE: u32 = 0x102;
const SET_SCANOUT: u32 = 0x103;
const FLUSH: u32 = 0x104;
const TRANSFER_2D: u32 = 0x105;
const ATTACH_MEMORY: u32 = 0x106;
const CAPSET_INFO: u32 = 0x108;
const CAPSET: u32 = 0x109;
const CREATE_CONTEXT: u32 = 0x200;
const REMOVE_CONTEXT: u32 = 0x201;
const ATTACH_TO_CONTEXT: u32 = 0x202;
const DETACH_FROM_CONTEXT: u32 = 0x203;
const CREATE_3D: u32 = 0x204;
const TRANSFER_TO_HOST: u32 = 0x205;
const TRANSFER_FROM_HOST: u32 = 0x206;
const SUBMIT: u32 = 0x207;

const DONE: u32 = 0x1100;
const DISPLAY_INFO_FOLLOWS: u32 = 0x1101;
const CAPSET_INFO_FOLLOWS: u32 = 0x1102;
const CAPSET_FOLLOWS: u32 = 0x1103;

const BGRX: u32 = 2;
const SCANOUT: u32 = 0;
const SCANOUTS: usize = 16;
const NO_CONTEXT: u32 = 0;
const LONGEST_NAME: usize = 64;
const LARGEST_CAPSET: usize = 4096;
const SUBMIT_HEADER: usize = HEADER + 8;
pub const LARGEST_SUBMIT: usize = 1 << 20;
pub const SUBMIT_ROOM: usize = SUBMIT_HEADER + LARGEST_SUBMIT;
pub const MOST_PIECES: usize = 4096;

const _: () = assert!(HEADER + LARGEST_CAPSET <= ANSWER_ROOM);

type Rect = [u32; 4];

pub struct Transfer {
    pub is_to_host: bool,
    pub corner_and_size: [u32; 6],
    pub offset: u64,
    pub level: u32,
    pub row_bytes: u32,
    pub layer_bytes: u32,
}

fn halves(value: u64) -> [u32; 2] {
    [value as u32, (value >> 32) as u32]
}

fn write_header(request: &Buffer, kind: u32, context: u32) {
    for (index, word) in [kind, 0, 0, 0, context, 0].into_iter().enumerate() {
        request.write(index * 4, word);
    }
}

impl Gpu {
    fn command(&mut self, kind: u32, context: u32, words: impl IntoIterator<Item = u32>, answer_len: usize) -> u32 {
        write_header(&self.request, kind, context);
        let mut len = HEADER;
        for word in words {
            self.request.write(len, word);
            len += size_of::<u32>();
        }
        self.transport.run(&self.request, len, answer_len).unwrap_or(0)
    }

    fn simple(&mut self, kind: u32, context: u32, words: impl IntoIterator<Item = u32>) -> Option<()> {
        (self.command(kind, context, words, HEADER) == DONE).then_some(())
    }

    pub fn display_size(&mut self) -> Option<([u32; 2], bool)> {
        const ENTRY: usize = 24;
        let kind = self.command(DISPLAY_INFO, NO_CONTEXT, [], HEADER + SCANOUTS * ENTRY);
        let [width, height, enabled] = [8, 12, 16].map(|at| self.transport.answer.read::<u32>(HEADER + at));
        (kind == DISPLAY_INFO_FOLLOWS).then_some(([width, height], enabled != 0))
    }

    pub fn create_2d(&mut self, resource: u32, [width, height]: [u32; 2]) -> Option<()> {
        self.simple(CREATE_2D, NO_CONTEXT, [resource, BGRX, width, height])
    }

    pub fn attach_memory(&mut self, resource: u32, pieces: &[(u64, u32)]) -> Option<()> {
        if pieces.is_empty() || pieces.len() > MOST_PIECES {
            return None;
        }
        let words = pieces.iter().flat_map(|&(address, len)| {
            let [low, high] = halves(address);
            [low, high, len, 0]
        });
        self.simple(ATTACH_MEMORY, NO_CONTEXT, [resource, pieces.len() as u32].into_iter().chain(words))
    }

    pub fn show_on_display(&mut self, resource: u32, [width, height]: [u32; 2]) -> Option<()> {
        self.simple(SET_SCANOUT, NO_CONTEXT, [0, 0, width, height, SCANOUT, resource])
    }

    pub fn transfer_2d(&mut self, resource: u32, [x, y, width, height]: Rect, offset: u64) -> Option<()> {
        let [low, high] = halves(offset);
        self.simple(TRANSFER_2D, NO_CONTEXT, [x, y, width, height, low, high, resource, 0])
    }

    pub fn flush(&mut self, resource: u32, [x, y, width, height]: Rect) -> Option<()> {
        self.simple(FLUSH, NO_CONTEXT, [x, y, width, height, resource, 0])
    }

    pub fn capset_info(&mut self, index: u32) -> Option<[u32; 3]> {
        let kind = self.command(CAPSET_INFO, NO_CONTEXT, [index, 0], HEADER + 16);
        (kind == CAPSET_INFO_FOLLOWS).then(|| [0, 4, 8].map(|at| self.transport.answer.read(HEADER + at)))
    }

    pub fn capset(&mut self, id: u32, version: u32, out: &mut [u8]) -> Option<usize> {
        let len = out.len().min(LARGEST_CAPSET);
        let kind = self.command(CAPSET, NO_CONTEXT, [id, version], HEADER + len);
        (kind == CAPSET_FOLLOWS).then(|| {
            self.transport.answer.copy_to(HEADER, &mut out[..len]);
            len
        })
    }

    pub fn create_context(&mut self, context: u32, name: &[u8]) -> Option<()> {
        let mut text = [0; LONGEST_NAME];
        let len = name.len().min(LONGEST_NAME - 1);
        text[..len].copy_from_slice(&name[..len]);
        let text = text.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word));
        self.simple(CREATE_CONTEXT, context, [len as u32, 0].into_iter().chain(text))
    }

    pub fn remove_context(&mut self, context: u32) -> Option<()> {
        self.simple(REMOVE_CONTEXT, context, [])
    }

    pub fn attach_to_context(&mut self, context: u32, resource: u32, is_attached: bool) -> Option<()> {
        let kind = if is_attached { ATTACH_TO_CONTEXT } else { DETACH_FROM_CONTEXT };
        self.simple(kind, context, [resource, 0])
    }

    /// The description is what the program that draws asked for: kind, format, use, size, layers, levels and samples.
    pub fn create_3d(&mut self, context: u32, resource: u32, description: [u32; 10]) -> Option<()> {
        self.simple(CREATE_3D, context, [resource].into_iter().chain(description).chain([0]))
    }

    pub fn remove(&mut self, resource: u32) -> Option<()> {
        self.simple(REMOVE, NO_CONTEXT, [resource, 0])
    }

    pub fn transfer_3d(&mut self, context: u32, resource: u32, transfer: &Transfer) -> Option<()> {
        let kind = if transfer.is_to_host { TRANSFER_TO_HOST } else { TRANSFER_FROM_HOST };
        let rest = [resource, transfer.level, transfer.row_bytes, transfer.layer_bytes];
        self.simple(kind, context, transfer.corner_and_size.into_iter().chain(halves(transfer.offset)).chain(rest))
    }

    pub fn submit(&mut self, context: u32, request: &Buffer, commands: &[u8]) -> Option<()> {
        write_header(request, SUBMIT, context);
        request.write(HEADER, commands.len() as u32);
        request.write(HEADER + 4, 0u32);
        request.copy_from(SUBMIT_HEADER, commands);
        (self.transport.run(request, SUBMIT_HEADER + commands.len(), HEADER) == Some(DONE)).then_some(())
    }
}
