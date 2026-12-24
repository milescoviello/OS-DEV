#![cfg_attr(not(test), no_std)]

extern crate capi;

#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
mod bindings;
#[cfg(not(test))]
mod panic;
mod port;
mod speaker;
