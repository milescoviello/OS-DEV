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
