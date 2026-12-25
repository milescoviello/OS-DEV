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

macro_rules! accesses {
    ($value:ty, $register:tt) => {
        impl Port<$value> {
            pub fn write(&self, value: $value) {
                // SAFETY: `new` made the caller vouch for this port.
                unsafe {
                    asm!(concat!("out dx, ", $register), in("dx") self.0, in($register) value,
                        options(nomem, nostack, preserves_flags));
                }
            }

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

accesses!(u8, "al");
accesses!(u32, "eax");
