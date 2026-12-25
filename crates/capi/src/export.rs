/// Tests get functions that a panic can leave, because the C ABI would end the test program instead.
#[expect(clippy::crate_in_macro_def, reason = "each crate checks its exports against its own bindings")]
#[macro_export]
macro_rules! export {
    ($(fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        #[cfg(not(test))]
        #[unsafe(no_mangle)]
        pub extern "C" fn $name($($arg: $ty),*) $(-> $ret)? $body
        #[cfg(test)]
        pub extern "C-unwind" fn $name($($arg: $ty),*) $(-> $ret)? $body
        $crate::export!(@check $name($($ty),*) $(-> $ret)?);
    )*};
    ($(unsafe fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        #[cfg(not(test))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $ty),*) $(-> $ret)? {
            // SAFETY: the C header says what each pointer must point to, and output never overlaps other arguments
            // unless a cipher works in place.
            unsafe { $body }
        }
        #[cfg(test)]
        pub unsafe extern "C-unwind" fn $name($($arg: $ty),*) $(-> $ret)? {
            // SAFETY: as above.
            unsafe { $body }
        }
        $crate::export!(@check $name($($ty),*) $(-> $ret)?);
    )*};
    (@check $name:ident($($ty:ty),*) $(-> $ret:ty)?) => {
        #[cfg(not(test))]
        const _: [unsafe extern "C" fn($($ty),*) $(-> $ret)?; 2] = [$name, crate::bindings::$name];
        #[cfg(test)]
        const _: unsafe extern "C-unwind" fn($($ty),*) $(-> $ret)? = $name;
    };
}
