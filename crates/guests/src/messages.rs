#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fixed,
    LowestPriority,
    Smi,
    Nmi,
    Init,
    Startup,
    External,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    Named { number: u8, is_logical: bool },
    Sender,
    Everyone,
    Others,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    pub vector: u8,
    pub kind: Kind,
    pub audience: Audience,
    pub is_level: bool,
    pub is_asserted: bool,
}

pub fn kind_of(bits: u32) -> Kind {
    match bits & 7 {
        0 => Kind::Fixed,
        1 => Kind::LowestPriority,
        2 => Kind::Smi,
        4 => Kind::Nmi,
        5 => Kind::Init,
        6 => Kind::Startup,
        7 => Kind::External,
        _ => Kind::Unknown,
    }
}

impl Message {
    pub fn from_device(address: u64, data: u32) -> Self {
        Self {
            vector: data as u8,
            kind: kind_of(data >> 8),
            audience: Audience::Named { number: (address >> 12) as u8, is_logical: address >> 2 & 1 != 0 },
            is_level: data >> 15 & 1 != 0,
            is_asserted: true,
        }
    }
}
