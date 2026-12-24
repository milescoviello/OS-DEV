macro_rules! export {
    ($($vis:vis fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        #[cfg_attr(not(test), unsafe(no_mangle))]
        $vis extern "C" fn $name($($arg: $ty),*) $(-> $ret)? $body

        const _: [unsafe extern "C" fn($($ty),*) $(-> $ret)?; 2] = [$name, crate::bindings::$name];
    )*};
}
