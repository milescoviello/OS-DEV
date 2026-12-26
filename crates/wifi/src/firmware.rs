use crate::word;

const MAGIC: u32 = 0x0A4C_5749;
const HEADER: usize = 88;
/// Marks the end of the first processor's sections. The 7260 has only one.
const NEXT_PROCESSOR: u32 = 0xFFFF_CCCC;

const NORMAL_SECTION: u32 = 19;
const FIRST_SECTION: u32 = 20;
const CALIBRATION: u32 = 22;
const RADIO: u32 = 23;
const CAPABILITIES: u32 = 30;
const SCAN_CHANNELS: u32 = 31;

const NORMAL: u32 = 0;
const FIRST: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    Normal,
    First,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section<'a> {
    pub address: u32,
    pub data: &'a [u8],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Calibration {
    pub flow: u32,
    pub event: u32,
}

#[derive(Clone, Copy)]
pub struct Firmware<'a> {
    entries: &'a [u8],
    pub radio: u32,
    pub most_scan_channels: usize,
    capabilities: u32,
    calibrations: [Calibration; 2],
}

#[derive(Clone, Copy)]
struct Entries<'a>(&'a [u8]);

impl<'a> Iterator for Entries<'a> {
    type Item = (u32, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let (kind, len) = (word(self.0)?, word(self.0.get(4..)?)? as usize);
        let rest = &self.0[8..];
        let data = rest.get(..len)?;
        self.0 = rest.get(len.next_multiple_of(4)..).unwrap_or_default();
        Some((kind, data))
    }
}

impl<'a> Firmware<'a> {
    pub fn read(file: &'a [u8]) -> Option<Self> {
        const USUAL_SCAN_CHANNELS: usize = 40;
        if word(file)? != 0 || word(file.get(4..)?)? != MAGIC {
            return None;
        }
        let mut firmware = Self {
            entries: file.get(HEADER..)?,
            radio: 0,
            most_scan_channels: USUAL_SCAN_CHANNELS,
            capabilities: 0,
            calibrations: [Calibration::default(); 2],
        };
        for (kind, data) in Entries(firmware.entries) {
            let words = [0, 4, 8].map(|at| data.get(at..).and_then(word));
            match (kind, words) {
                (RADIO, [Some(radio), ..]) => firmware.radio = radio,
                (SCAN_CHANNELS, [Some(most), ..]) => firmware.most_scan_channels = most as usize,
                (CAPABILITIES, [Some(0), Some(first), _]) => firmware.capabilities = first,
                (CALIBRATION, [Some(NORMAL), Some(flow), Some(event)]) => {
                    firmware.calibrations[NORMAL as usize] = Calibration { flow, event };
                }
                (CALIBRATION, [Some(FIRST), Some(flow), Some(event)]) => {
                    firmware.calibrations[FIRST as usize] = Calibration { flow, event };
                }
                _ => {}
            }
        }
        let has_both = [Image::Normal, Image::First].into_iter().all(|image| firmware.sections(image).next().is_some());
        has_both.then_some(firmware)
    }

    pub fn sections(&self, image: Image) -> impl Iterator<Item = Section<'a>> {
        let wanted = if image == Image::Normal { NORMAL_SECTION } else { FIRST_SECTION };
        let sections = Entries(self.entries).filter(move |(kind, _)| *kind == wanted);
        sections
            .filter_map(|(_, data)| Some(Section { address: word(data)?, data: &data[4..] }))
            .take_while(|section| section.address != NEXT_PROCESSOR)
    }

    pub fn calibration(&self, image: Image) -> Calibration {
        self.calibrations[if image == Image::Normal { NORMAL } else { FIRST } as usize]
    }

    pub fn has(&self, capability: u32) -> bool {
        self.capabilities >> capability & 1 != 0
    }

    pub fn senders(&self) -> u32 {
        self.radio >> 16 & 0xF
    }

    pub fn receivers(&self) -> u32 {
        self.radio >> 20 & 0xF
    }
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    fn entry(kind: u32, words: &[u32], rest: &[u8]) -> Vec<u8> {
        let len = (words.len() * 4 + rest.len()) as u32;
        let head = [kind, len].into_iter().chain(words.iter().copied()).flat_map(u32::to_le_bytes);
        let mut entry: Vec<u8> = head.chain(rest.iter().copied()).collect();
        entry.resize(entry.len().next_multiple_of(4), 0);
        entry
    }

    fn file(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut file: Vec<u8> = [0, MAGIC].into_iter().flat_map(u32::to_le_bytes).collect();
        file.resize(HEADER, 0);
        file.extend(entries.concat());
        file
    }

    #[test]
    fn a_file_gives_the_sections_of_each_image() {
        let file = file(&[
            entry(NORMAL_SECTION, &[0x80_0000], b"data!"),
            entry(NORMAL_SECTION, &[0], b"code"),
            entry(NORMAL_SECTION, &[NEXT_PROCESSOR], b"skipped"),
            entry(NORMAL_SECTION, &[9], b"of another processor"),
            entry(FIRST_SECTION, &[7], b"first"),
            entry(CALIBRATION, &[1, 2, 3], b""),
            entry(RADIO, &[0x33_0018], b""),
            entry(CAPABILITIES, &[0, 1 << 12], b""),
            entry(CAPABILITIES, &[1, 1 << 13], b""),
        ]);
        let firmware = Firmware::read(&file).unwrap();
        let sections: Vec<_> =
            firmware.sections(Image::Normal).map(|section| (section.address, section.data)).collect();
        assert_eq!(sections, [(0x80_0000, &b"data!"[..]), (0, b"code")]);
        assert_eq!(firmware.sections(Image::First).count(), 1);
        assert_eq!(firmware.calibration(Image::First), Calibration { flow: 2, event: 3 });
        assert_eq!((firmware.senders(), firmware.receivers()), (3, 3));
        assert_eq!((firmware.has(12), firmware.has(13)), (true, false));
    }

    #[test]
    fn any_other_file_is_refused() {
        let whole = file(&[entry(NORMAL_SECTION, &[0], b"code"), entry(FIRST_SECTION, &[0], b"code")]);
        assert!(Firmware::read(&whole).is_some());
        for len in 0..whole.len() {
            assert!(Firmware::read(&whole[..len]).is_none(), "{len} bytes");
        }
        let mut wrong = whole.clone();
        wrong[4] ^= 1;
        assert!(Firmware::read(&wrong).is_none());
    }
}
