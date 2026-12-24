use core::arch::asm;

pub struct Port(u16);

impl Port {
    /// # Safety
    /// The caller owns the device behind `address`, and no access to it can corrupt memory.
    pub const unsafe fn new(address: u16) -> Self {
        Self(address)
    }

    pub fn write(&self, value: u8) {
        // SAFETY: `new` made the caller vouch for this port.
        unsafe { asm!("out dx, al", in("dx") self.0, in("al") value, options(nomem, nostack, preserves_flags)) }
    }

    pub fn read(&self) -> u8 {
        let value;
        // SAFETY: `new` made the caller vouch for this port.
        unsafe { asm!("in al, dx", in("dx") self.0, out("al") value, options(nomem, nostack, preserves_flags)) }
        value
    }
}
