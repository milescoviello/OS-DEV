#![cfg_attr(not(test), no_std)]
#![expect(clippy::macro_metavars_in_unsafe, reason = "`export!` functions say unsafe where they are written")]

extern crate alloc;

#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
#[rustfmt::skip]
mod bindings;
#[cfg(feature = "browser")]
mod browser;
mod codec;
mod crypto;
#[cfg(feature = "deflate")]
mod deflate;
mod export;
mod font;
mod image;
#[cfg(feature = "js")]
mod js;
pub mod memory;
#[cfg(feature = "tls")]
mod tls;
