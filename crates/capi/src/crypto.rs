use core::ffi::{c_char, c_int};

use crypto::gcm::Gcm;
use crypto::rsa::PublicKey;
use crypto::{Invalid, chacha20poly1305, ecdsa, hkdf, sha1::sha1, sha2, x25519};

use crate::export;
use crate::memory::{array, copied, slice, text, zeroed};

fn status(result: Result<(), Invalid>) -> c_int {
    if result.is_ok() { 0 } else { -1 }
}

export! {
    unsafe fn sha1_hash(data: *const u8, len: usize, out: *mut u8) {
        out.cast::<[u8; 20]>().write(sha1(slice(data, len)))
    }
    unsafe fn sha256(data: *const u8, len: usize, out: *mut u8) {
        out.cast::<[u8; 32]>().write(sha2::sha256(slice(data, len)))
    }
    unsafe fn sha384(data: *const u8, len: usize, out: *mut u8) {
        out.cast::<[u8; 48]>().write(sha2::sha384(slice(data, len)))
    }
    unsafe fn sha512(data: *const u8, len: usize, out: *mut u8) {
        out.cast::<[u8; 64]>().write(sha2::sha512(slice(data, len)))
    }

    unsafe fn hmac_sha256(key: *const u8, klen: usize, msg: *const u8, mlen: usize, out: *mut u8) {
        out.cast::<[u8; 32]>().write(hkdf::hmac(slice(key, klen), slice(msg, mlen)))
    }
    unsafe fn hkdf_extract(salt: *const u8, saltlen: usize, ikm: *const u8, ikmlen: usize, prk: *mut u8) {
        prk.cast::<[u8; 32]>().write(hkdf::extract(slice(salt, saltlen), slice(ikm, ikmlen)))
    }
    unsafe fn hkdf_expand_label(
        secret: *const u8, label: *const c_char, context: *const u8, ctxlen: usize, out: *mut u8, len: usize,
    ) -> c_int {
        let (secret, label, context) = (array(secret), text(label), slice(context, ctxlen));
        status(hkdf::expand_label(secret, label, context, zeroed(out, len)))
    }
    unsafe fn tls13_derive_secret(secret: *const u8, label: *const c_char, thash: *const u8, out: *mut u8) -> c_int {
        let result = hkdf::derive_secret(array(secret), text(label), array(thash));
        status(result.map(|derived| out.cast::<[u8; 32]>().write(derived)))
    }

    unsafe fn aes128_gcm_encrypt(
        out: *mut u8, tag: *mut u8, input: *const u8, len: usize, aad: *const u8, aadlen: usize, key: *const u8,
        iv: *const u8,
    ) {
        let (gcm, nonce) = (Gcm::new(array(key)), array(iv));
        tag.cast::<[u8; 16]>().write(gcm.seal(copied(input, out, len), slice(aad, aadlen), nonce));
    }
    unsafe fn aes128_gcm_decrypt(
        out: *mut u8, input: *const u8, len: usize, aad: *const u8, aadlen: usize, tag: *const u8, key: *const u8,
        iv: *const u8,
    ) -> c_int {
        let (gcm, aad, nonce, tag) = (Gcm::new(array(key)), slice(aad, aadlen), array(iv), array(tag));
        status(gcm.open(copied(input, out, len), aad, nonce, tag))
    }
    unsafe fn chacha20poly1305_encrypt(
        out: *mut u8, tag: *mut u8, input: *const u8, len: usize, aad: *const u8, aadlen: usize, key: *const u8,
        nonce: *const u8,
    ) {
        let data = copied(input, out, len);
        tag.cast::<[u8; 16]>().write(chacha20poly1305::seal(data, slice(aad, aadlen), array(key), array(nonce)));
    }
    unsafe fn chacha20poly1305_decrypt(
        out: *mut u8, input: *const u8, len: usize, aad: *const u8, aadlen: usize, tag: *const u8, key: *const u8,
        nonce: *const u8,
    ) -> c_int {
        let (aad, key, nonce, tag) = (slice(aad, aadlen), array(key), array(nonce), array(tag));
        status(chacha20poly1305::open(copied(input, out, len), aad, key, nonce, tag))
    }
    unsafe fn chacha20_keystream(out: *mut u8, len: usize, key: *const u8, counter: u32, nonce: *const u8) {
        chacha20poly1305::keystream(zeroed(out, len), array(key), counter, array(nonce))
    }

    unsafe fn x25519(q: *mut u8, scalar: *const u8, point: *const u8) -> c_int {
        q.cast::<[u8; 32]>().write(x25519::x25519(array(scalar), array(point)));
        0
    }
    unsafe fn x25519_base(public: *mut u8, secret: *const u8) -> c_int {
        public.cast::<[u8; 32]>().write(x25519::public_key(array(secret)));
        0
    }

    unsafe fn ecdsa_p256_verify_der(
        key: *const u8, keylen: usize, hash: *const u8, der: *const u8, derlen: usize,
    ) -> c_int {
        status(ecdsa::verify_p256_der(slice(key, keylen), array(hash), slice(der, derlen)))
    }
    unsafe fn ecdsa_p384_verify_der(
        key: *const u8, keylen: usize, hash: *const u8, der: *const u8, derlen: usize,
    ) -> c_int {
        status(ecdsa::verify_p384_der(slice(key, keylen), array(hash), slice(der, derlen)))
    }

    unsafe fn rsa_pubkey_parse(
        der: *const u8, len: usize, n: *mut *const u8, nl: *mut usize, e: *mut *const u8, el: *mut usize,
    ) -> c_int {
        let key = PublicKey::from_der(slice(der, len));
        status(key.map(|key| {
            n.write(key.modulus.as_ptr());
            nl.write(key.modulus.len());
            e.write(key.exponent.as_ptr());
            el.write(key.exponent.len());
        }))
    }
    unsafe fn rsa_pkcs1_sha256_verify(
        n: *const u8, nl: usize, e: *const u8, el: usize, sig: *const u8, sl: usize, hash: *const u8,
    ) -> c_int {
        let (key, sig, hash) =
            (PublicKey { modulus: slice(n, nl), exponent: slice(e, el) }, slice(sig, sl), array(hash));
        status(key.verify_pkcs1_sha256(sig, hash))
    }
    unsafe fn rsa_pkcs1_sha384_verify(
        n: *const u8, nl: usize, e: *const u8, el: usize, sig: *const u8, sl: usize, hash: *const u8,
    ) -> c_int {
        let (key, sig, hash) =
            (PublicKey { modulus: slice(n, nl), exponent: slice(e, el) }, slice(sig, sl), array(hash));
        status(key.verify_pkcs1_sha384(sig, hash))
    }
    unsafe fn rsa_pss_sha256_verify(
        n: *const u8, nl: usize, e: *const u8, el: usize, sig: *const u8, sl: usize, hash: *const u8,
    ) -> c_int {
        let (key, sig, hash) =
            (PublicKey { modulus: slice(n, nl), exponent: slice(e, el) }, slice(sig, sl), array(hash));
        status(key.verify_pss_sha256(sig, hash))
    }
}
