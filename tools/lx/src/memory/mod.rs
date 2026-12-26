mod copies;
mod files;
mod places;
mod sharing;

pub use copies::*;
pub use files::*;
pub use places::*;
pub use sharing::*;

pub const PAGE: usize = 4096;
pub const MIB: usize = 1 << 20;
