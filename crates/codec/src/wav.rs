use core::ops::Range;

pub struct Wav {
    pub channels: u16,
    pub rate: u32,
    pub samples: Range<usize>,
}

pub fn parse(data: &[u8]) -> Option<Wav> {
    if data.get(..4)? != b"RIFF" || data.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut format, mut samples) = (None, None);
    let mut at = 12;
    while let Some(&[k0, k1, k2, k3, l0, l1, l2, l3]) = data.get(at..).and_then(|rest| rest.first_chunk()) {
        let start = at + 8;
        let len = (u32::from_le_bytes([l0, l1, l2, l3]) as usize).min(data.len() - start);
        let chunk = &data[start..start + len];
        match (&[k0, k1, k2, k3], chunk.first_chunk::<16>()) {
            (b"fmt ", Some(chunk)) => format = Some(*chunk),
            (b"data", _) => samples = Some(start..start + len),
            _ => {}
        }
        at = start + len + (len & 1);
    }
    let [_, _, channels, 0, r0, r1, r2, r3, .., 16, 0] = format? else { return None };
    let rate = u32::from_le_bytes([r0, r1, r2, r3]);
    let known = (1..=2).contains(&channels) && (1..=i32::MAX as u32).contains(&rate);
    known.then_some(Wav { channels: u16::from(channels), rate, samples: samples? })
}

impl Wav {
    pub fn frames_at(&self, rate: u32, data: &[u8]) -> impl Iterator<Item = [i16; 2]> {
        let samples = &data[self.samples.clone()];
        let sample = |at: usize| i16::from_le_bytes([samples[at * 2], samples[at * 2 + 1]]);
        let channels = usize::from(self.channels);
        let count = samples.len() / 2 / channels;
        let (from, to) = (self.rate as usize, rate as usize);
        (0..count * to / from).map(move |frame| {
            let left = (frame * from / to).min(count - 1) * channels;
            [sample(left), sample(left + channels - 1)]
        })
    }
}
