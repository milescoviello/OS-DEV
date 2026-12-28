#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    pub base: u64,
    pub limit: u32,
    pub selector: u16,
    pub kind: u8,
    pub is_present: bool,
    pub privilege: u8,
    pub is_32_bit: bool,
    pub is_code_or_data: bool,
    pub is_64_bit: bool,
    pub counts_pages: bool,
    pub is_available: bool,
    pub is_unusable: bool,
}

const UNUSABLE: u32 = 1 << 16;

impl Segment {
    pub const BYTES: usize = 24;

    pub fn from_bytes(bytes: &[u8; Self::BYTES]) -> Self {
        let [
            b0,
            b1,
            b2,
            b3,
            b4,
            b5,
            b6,
            b7,
            l0,
            l1,
            l2,
            l3,
            s0,
            s1,
            kind,
            present,
            privilege,
            db,
            s,
            l,
            g,
            avl,
            unusable,
            _,
        ] = *bytes;
        Self {
            base: u64::from_le_bytes([b0, b1, b2, b3, b4, b5, b6, b7]),
            limit: u32::from_le_bytes([l0, l1, l2, l3]),
            selector: u16::from_le_bytes([s0, s1]),
            kind: kind & 0xF,
            is_present: present != 0,
            privilege: privilege & 3,
            is_32_bit: db != 0,
            is_code_or_data: s != 0,
            is_64_bit: l != 0,
            counts_pages: g != 0,
            is_available: avl != 0,
            is_unusable: unusable != 0,
        }
    }

    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        bytes[..8].copy_from_slice(&self.base.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.limit.to_le_bytes());
        bytes[12..14].copy_from_slice(&self.selector.to_le_bytes());
        let rest = [
            self.kind,
            self.is_present.into(),
            self.privilege,
            self.is_32_bit.into(),
            self.is_code_or_data.into(),
            self.is_64_bit.into(),
            self.counts_pages.into(),
            self.is_available.into(),
            self.is_unusable.into(),
        ];
        bytes[14..23].copy_from_slice(&rest);
        bytes
    }

    pub fn rights(&self) -> u32 {
        if self.is_unusable || !self.is_present {
            return UNUSABLE;
        }
        let bits = [
            (4, self.is_code_or_data),
            (7, self.is_present),
            (12, self.is_available),
            (13, self.is_64_bit),
            (14, self.is_32_bit),
            (15, self.counts_pages),
        ];
        let bits: u32 = bits.iter().map(|&(bit, is_set)| u32::from(is_set) << bit).sum();
        bits | u32::from(self.kind) | u32::from(self.privilege) << 5
    }

    pub fn from_parts(selector: u16, base: u64, limit: u32, rights: u32) -> Self {
        let has = |bit: u32| rights >> bit & 1 != 0;
        Self {
            base,
            limit,
            selector,
            kind: rights as u8 & 0xF,
            is_present: has(7) && !has(16),
            privilege: (rights >> 5) as u8 & 3,
            is_32_bit: has(14),
            is_code_or_data: has(4),
            is_64_bit: has(13),
            counts_pages: has(15),
            is_available: has(12),
            is_unusable: has(16),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_survives_both_forms() {
        let code = Segment::from_parts(0x10, 0, 0xFFFF_FFFF, 0xA09B);
        assert!(code.is_64_bit && code.counts_pages && code.is_present && code.is_code_or_data && !code.is_32_bit);
        assert_eq!((code.kind, code.rights()), (0xB, 0xA09B));
        assert_eq!(Segment::from_bytes(&code.to_bytes()), code);
        assert_eq!(Segment { is_present: false, ..code }.rights(), UNUSABLE);
        assert_eq!(code.to_bytes()[8..], [0xFF, 0xFF, 0xFF, 0xFF, 0x10, 0, 0xB, 1, 0, 0, 1, 1, 1, 0, 0, 0]);
    }
}
