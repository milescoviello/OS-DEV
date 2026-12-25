#[expect(clippy::crate_in_macro_def, reason = "each crate checks its exports against its own bindings")]
#[macro_export]
macro_rules! export {
    ($(fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        #[cfg_attr(not(test), unsafe(no_mangle))]
        extern "C" fn $name($($arg: $ty),*) $(-> $ret)? $body
        $crate::export!(@check $name($($ty),*) $(-> $ret)?);
    )*};
    ($(unsafe fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        #[cfg_attr(not(test), unsafe(no_mangle))]
        unsafe extern "C" fn $name($($arg: $ty),*) $(-> $ret)? {
            // SAFETY: the C header says what each pointer must point to, and output never overlaps other arguments
            // unless a cipher works in place.
            unsafe { $body }
        }
        $crate::export!(@check $name($($ty),*) $(-> $ret)?);
    )*};
    (@check $name:ident($($ty:ty),*) $(-> $ret:ty)?) => {
        const _: [unsafe extern "C" fn($($ty),*) $(-> $ret)?; 2] = [$name, crate::bindings::$name];
    };
}
