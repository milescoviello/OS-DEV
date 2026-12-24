#![cfg_attr(not(test), no_std)]

#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
mod bindings;
#[macro_use]
mod export;
#[cfg(not(test))]
mod panic;
mod port;
mod speaker;
