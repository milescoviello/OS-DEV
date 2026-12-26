#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod address;
mod browser;
mod document;
mod dom;
mod form;
mod home;
mod html;
mod input;
mod layout;
mod markdown;
mod network;
mod paint;
mod parse;
mod picture;
mod platform;
mod pointer;
mod script;
mod sheet;
mod style;
mod surface;
mod table;
mod tag;
mod token;
mod value;

pub use browser::{Browser, Certificate, Wanted};
pub use network::{Loaded, load};
pub use platform::{HttpRequest, Platform, Post};
pub use surface::Surface;
