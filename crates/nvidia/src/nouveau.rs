use crate::Description;

pub const DRIVER: [&[u8]; 3] = [b"nouveau", b"0", b"nVidia Riva/TNT/GeForce/Quadro/Tesla/Tegra K1+ (OS-DEV)"];
/// Mesa refuses an older one and asks for nothing newer.
pub const VERSION: [i32; 3] = [1, 3, 1];

const HEADER: usize = 32;
const COUNT: usize = 25;
const INFORMATION: usize = 104;
const DEVICE: u32 = 0x0080;
const CLASSES: [u32; 6] = [0xC06F, 0xC197, 0xC1C0, 0x902D, 0xA140, 0xC0B5];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Invalid,
    Unknown,
}

pub fn parameter(card: &Description, ids: u32, number: u64) -> Option<u64> {
    const PCI_EXPRESS: u64 = 2;
    Some(match number {
        3 => u64::from(ids & 0xFFFF),
        4 => u64::from(ids >> 16),
        5 => PCI_EXPRESS,
        8 => card.memory_bytes(),
        9 => 0,
        11 => card.chip().into(),
        15 => 1,
        _ => return None,
    })
}

fn describe(card: &Description, out: &mut [u8]) {
    const PCI_EXPRESS: u8 = 3;
    const PASCAL: u8 = 0x0A;
    let mut set = |at: usize, bytes: &[u8]| out[at..][..bytes.len()].copy_from_slice(bytes);
    let memory = card.memory_bytes().to_le_bytes();
    set(1, &[PCI_EXPRESS]);
    set(2, &(card.chip() as u16).to_le_bytes());
    set(4, &[card.identity as u8, PASCAL]);
    set(8, &memory);
    set(16, &memory);
    set(24, &[0; 80]);
    set(24, b"GP108");
    set(40, b"GeForce GT 1030 (OS-DEV nvgpu)");
}

fn list_classes(data: &mut [u8]) {
    let Some(room) = data.get_mut(COUNT) else { return };
    let most = core::mem::replace(room, CLASSES.len() as u8);
    let entries = data.get_mut(HEADER..).unwrap_or_default().as_chunks_mut::<8>().0;
    for (entry, class) in entries.iter_mut().take(most.into()).zip(CLASSES) {
        *entry = u64::from(class).to_le_bytes();
    }
}

pub fn use_object(card: &Description, data: &mut [u8]) -> Result<(), Refusal> {
    const LIST_CLASSES: u8 = 1;
    const CREATE: u8 = 2;
    const REMOVE: u8 = 3;
    const CALL: u8 = 4;
    const DESCRIBE: u8 = 0;
    match data.get(1) {
        Some(&LIST_CLASSES) => list_classes(data),
        Some(&CREATE) => {
            let class = data.get(52..56).ok_or(Refusal::Invalid)?;
            if class != DEVICE.to_le_bytes() {
                return Err(Refusal::Unknown);
            }
        }
        Some(&REMOVE) => {}
        Some(&CALL) if data.len() < HEADER => return Err(Refusal::Invalid),
        Some(&CALL) if data[COUNT] == DESCRIBE && data.len() >= HEADER + INFORMATION => {
            describe(card, &mut data[HEADER..])
        }
        _ => return Err(Refusal::Unknown),
    }
    Ok(())
}
