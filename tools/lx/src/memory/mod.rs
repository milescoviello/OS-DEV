mod copies;
mod file_pages;
mod files;
mod large;
mod places;
mod shared_files;
mod sharing;

pub use copies::*;
pub use file_pages::lxpages;
pub use files::*;
pub use large::lxlarge;
pub use places::*;
pub use shared_files::*;
pub use sharing::*;

pub const PAGE: usize = 4096;
pub const MIB: usize = 1 << 20;
