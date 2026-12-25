use core::arch::asm;
use core::marker::PhantomData;

pub struct Port<T>(u16, PhantomData<T>);

impl<T> Port<T> {
    /// # Safety
    /// The caller owns the device behind `address`, and no access to it can corrupt memory.
    pub const unsafe fn new(address: u16) -> Self {
        Self(address, PhantomData)
    }
}

macro_rules! writes {
    ($value:ty, $register:tt) => {
        impl Port<$value> {
            pub fn write(&self, value: $value) {
                // SAFETY: `new` made the caller vouch for this port.
                unsafe {
                    asm!(concat!("out dx, ", $register), in("dx") self.0, in($register) value,
                        options(nomem, nostack, preserves_flags));
                }
            }
        }
    };
}

macro_rules! reads {
    ($value:ty, $register:tt) => {
        impl Port<$value> {
            pub fn read(&self) -> $value {
                let value;
                // SAFETY: `new` made the caller vouch for this port.
                unsafe {
                    asm!(concat!("in ", $register, ", dx"), in("dx") self.0, out($register) value,
                        options(nomem, nostack, preserves_flags));
                }
                value
            }
        }
    };
}

writes!(u8, "al");
reads!(u8, "al");
writes!(u16, "ax");
reads!(u16, "ax");
writes!(u32, "eax");
reads!(u32, "eax");

impl Port<u16> {
    pub fn read_into(&self, out: &mut [u8]) {
        assert!(out.len().is_multiple_of(2));
        // SAFETY: `new` made the caller vouch for this port, and `out` has room for the words.
        unsafe {
            asm!("rep insw", in("dx") self.0, inout("rdi") out.as_mut_ptr() => _, inout("rcx") out.len() / 2 => _,
                options(nostack, preserves_flags));
        }
    }

    pub fn write_from(&self, data: &[u8]) {
        assert!(data.len().is_multiple_of(2));
        // SAFETY: as in `read_into`, with words that are only read.
        unsafe {
            asm!("rep outsw", in("dx") self.0, inout("rsi") data.as_ptr() => _, inout("rcx") data.len() / 2 => _,
                options(nostack, preserves_flags, readonly));
        }
    }
}
