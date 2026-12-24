use crate::bindings::vmm_user_ok;

/// Copies, so that the program cannot change the bytes between their check and their use.
pub fn read(address: u64, out: &mut [u8]) -> bool {
    // SAFETY: only looks at the running program's page tables.
    let is_readable = unsafe { vmm_user_ok(address, out.len() as u64) } != 0;
    if is_readable {
        let from = core::ptr::with_exposed_provenance::<u8>(address as usize);
        // SAFETY: the program may read this range, so it is mapped, and `out` is kernel memory.
        unsafe { from.copy_to_nonoverlapping(out.as_mut_ptr(), out.len()) };
    }
    is_readable
}
