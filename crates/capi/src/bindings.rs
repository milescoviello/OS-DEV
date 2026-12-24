unsafe extern "C" {
    pub fn aes128_gcm_encrypt(
        out: *mut u8,
        tag: *mut u8,
        in_: *const u8,
        len: usize,
        aad: *const u8,
        aadlen: usize,
        key: *const u8,
        iv: *const u8,
    );
    pub fn aes128_gcm_decrypt(
        out: *mut u8,
        in_: *const u8,
        len: usize,
        aad: *const u8,
        aadlen: usize,
        tag: *const u8,
        key: *const u8,
        iv: *const u8,
    ) -> core::ffi::c_int;
    pub fn chacha20poly1305_encrypt(
        out: *mut u8,
        tag: *mut u8,
        in_: *const u8,
        len: usize,
        aad: *const u8,
        aadlen: usize,
        key: *const u8,
        nonce: *const u8,
    );
    pub fn chacha20poly1305_decrypt(
        out: *mut u8,
        in_: *const u8,
        len: usize,
        aad: *const u8,
        aadlen: usize,
        tag: *const u8,
        key: *const u8,
        nonce: *const u8,
    ) -> core::ffi::c_int;
    pub fn chacha20_keystream(out: *mut u8, len: usize, key: *const u8, counter: u32, nonce: *const u8);
    pub fn ecdsa_p256_verify_der(
        pub_: *const u8,
        publen: usize,
        hash: *const u8,
        der: *const u8,
        derlen: usize,
    ) -> core::ffi::c_int;
    pub fn ecdsa_p384_verify_der(
        pub_: *const u8,
        publen: usize,
        hash: *const u8,
        der: *const u8,
        derlen: usize,
    ) -> core::ffi::c_int;
    pub fn hmac_sha256(key: *const u8, klen: usize, msg: *const u8, mlen: usize, out: *mut u8);
    pub fn hkdf_extract(salt: *const u8, saltlen: usize, ikm: *const u8, ikmlen: usize, prk: *mut u8);
    pub fn hkdf_expand_label(
        secret: *const u8,
        label: *const core::ffi::c_char,
        context: *const u8,
        ctxlen: usize,
        out: *mut u8,
        L: usize,
    ) -> core::ffi::c_int;
    pub fn tls13_derive_secret(
        secret: *const u8,
        label: *const core::ffi::c_char,
        thash: *const u8,
        out: *mut u8,
    ) -> core::ffi::c_int;
    pub fn rsa_pubkey_parse(
        der: *const u8,
        len: usize,
        n: *mut *const u8,
        nl: *mut usize,
        e: *mut *const u8,
        el: *mut usize,
    ) -> core::ffi::c_int;
    pub fn rsa_pkcs1_sha256_verify(
        n: *const u8,
        nl: usize,
        e: *const u8,
        el: usize,
        sig: *const u8,
        sl: usize,
        hash: *const u8,
    ) -> core::ffi::c_int;
    pub fn rsa_pkcs1_sha384_verify(
        n: *const u8,
        nl: usize,
        e: *const u8,
        el: usize,
        sig: *const u8,
        sl: usize,
        hash: *const u8,
    ) -> core::ffi::c_int;
    pub fn rsa_pss_sha256_verify(
        n: *const u8,
        nl: usize,
        e: *const u8,
        el: usize,
        sig: *const u8,
        sl: usize,
        hash: *const u8,
    ) -> core::ffi::c_int;
    pub fn sha1_hash(data: *const u8, len: usize, out: *mut u8);
    pub fn sha256(data: *const u8, len: usize, out: *mut u8);
    pub fn sha512(msg: *const u8, len: usize, out: *mut u8);
    pub fn sha384(msg: *const u8, len: usize, out: *mut u8);
    pub fn url_split(
        url: *const core::ffi::c_char,
        host: *mut core::ffi::c_char,
        hostsz: core::ffi::c_int,
    ) -> *const core::ffi::c_char;
    pub fn url_host_port(
        hostport: *const core::ffi::c_char,
        host: *mut core::ffi::c_char,
        hostsz: core::ffi::c_int,
        defport: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn url_request_path(path: *const core::ffi::c_char, out: *mut core::ffi::c_char, outsz: core::ffi::c_int);
    pub fn resolve_img_url(
        base: *const core::ffi::c_char,
        src: *const core::ffi::c_char,
        srcl: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        outsz: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn x25519(q: *mut u8, scalar: *const u8, point: *const u8) -> core::ffi::c_int;
    pub fn x25519_base(pub_: *mut u8, secret: *const u8) -> core::ffi::c_int;
}
