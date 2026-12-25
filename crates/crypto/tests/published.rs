use crypto::aes::Aes128;
use crypto::gcm::Gcm;
use crypto::rsa::PublicKey;
use crypto::sha2::{sha256, sha384, sha512};
use crypto::{chacha20poly1305, ecdsa, hkdf, sha1::sha1, x25519};
use testkit::hex;

type Verify<'a> = dyn Fn(&[u8]) -> Result<(), crypto::Invalid> + 'a;

const SIGNATURES: &str = include_str!("../../../tests/crypto/sigvectors.h");

fn signature_vector(name: &str) -> Vec<u8> {
    let define = SIGNATURES.split("#define ").find(|define| define.split_whitespace().next() == Some(name)).unwrap();
    hex(&define.split('"').skip(1).step_by(2).collect::<String>())
}

fn block<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().unwrap()
}

#[test]
fn sha1_digests() {
    for (message, digest) in [
        ("", "da39a3ee5e6b4b0d3255bfef95601890afd80709"),
        ("abc", "a9993e364706816aba3e25717850c26c9cd0d89d"),
        ("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq", "84983e441c3bd26ebaae4aa1f95129e5e54670f1"),
        ("The quick brown fox jumps over the lazy dog", "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"),
        ("dGhlIHNhbXBsZSBub25jZQ==258EAFA5-E914-47DA-95CA-C5AB0DC85B11", "b37a4f2cc0624f1690f64606cf385945b2bec4ea"),
    ] {
        assert_eq!(sha1(message.as_bytes()), *hex(digest), "{message}");
    }
}

#[test]
fn sha2_digests() {
    assert_eq!(sha256(b"abc"), *hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    let digest = "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7";
    assert_eq!(sha384(b"abc"), *hex(digest));
    let digest = "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
                  2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f";
    assert_eq!(sha512(b"abc"), *hex(digest));
}

#[test]
fn key_derivation() {
    let mac = hkdf::hmac(b"Jefe", b"what do ya want for nothing?");
    assert_eq!(mac, *hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"), "RFC 4231 case 2");

    let secret = hkdf::extract(&hex("000102030405060708090a0b0c"), &[0x0B; 22]);
    assert_eq!(secret, *hex("077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5"), "RFC 5869 case 1");
    let mut out = [0; 42];
    hkdf::expand(&secret, &hex("f0f1f2f3f4f5f6f7f8f9"), &mut out).unwrap();
    let expected = "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865";
    assert_eq!(out, *hex(expected), "RFC 5869 case 1");

    let early = hkdf::extract(&[0; 32], &[0; 32]);
    assert_eq!(early, *hex("33ad0a1c607ec03b09e6cd9893680ce210adf300aa1f2660e1b22e10f170f92a"), "RFC 8448");
    let derived = hkdf::derive_secret(&early, b"derived", &sha256(b"")).unwrap();
    assert_eq!(derived, *hex("6f2615a108c702c5678f54fc9dbab69716c076189c48250cebeac3576c3611ba"), "RFC 8448");
}

#[test]
fn aes_block_and_counter_mode() {
    let mut state = block("00112233445566778899aabbccddeeff");
    Aes128::new(&block("000102030405060708090a0b0c0d0e0f")).encrypt(&mut state);
    assert_eq!(state, *hex("69c4e0d86a7b0430d8cdb78070b4c55a"), "FIPS 197");

    let aes = Aes128::new(&block("2b7e151628aed2a6abf7158809cf4f3c"));
    let start = block("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
    let plain = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51\
                     30c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710");
    let mut data = plain.clone();
    aes.apply_counter(&mut data, &start, 0);
    let expected = "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff\
                    5ae4df3edbd5d35e5b4f09020db03eab1e031dda2fbe03d1792170a0f3009cee";
    assert_eq!(data, hex(expected), "NIST SP 800-38A F.5.1");
    for (i, half) in data.chunks_mut(32).enumerate() {
        aes.apply_counter(half, &start, 2 * i as u64);
    }
    assert_eq!(data, plain, "a part in the middle uses its own counter");
}

#[test]
fn gcm_vectors() {
    let gcm = Gcm::new(&[0; 16]);
    assert_eq!(gcm.seal(&mut [], &[], &[0; 12]), *hex("58e2fccefa7e3061367f1d57a4e7455a"), "case 1");
    let mut data = [0; 16];
    let tag = gcm.seal(&mut data, &[], &[0; 12]);
    assert_eq!(data, *hex("0388dace60b6a392f328c2b971b2fe78"), "case 2");
    assert_eq!(tag, *hex("ab6e47d42cec13bdf53a67b21257bddf"), "case 2");
    gcm.open(&mut data, &[], &[0; 12], &tag).unwrap();
    assert_eq!(data, [0; 16]);
}

#[test]
fn chacha20poly1305_vector_and_a_forged_tag() {
    let key = block("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
    let (nonce, aad) = (block("070000004041424344454647"), hex("50515253c0c1c2c3c4c5c6c7"));
    let message = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, \
                    sunscreen would be it.";
    let mut data = message.to_vec();
    let mut tag = chacha20poly1305::seal(&mut data, &aad, &key, &nonce);
    assert_eq!(tag, *hex("1ae10b594f09e26a7e902ecbd0600691"), "RFC 8439");
    let sealed = data.clone();
    chacha20poly1305::open(&mut data, &aad, &key, &nonce, &tag).unwrap();
    assert_eq!(data, message);
    tag[0] ^= 1;
    data.clone_from(&sealed);
    assert!(chacha20poly1305::open(&mut data, &aad, &key, &nonce, &tag).is_err());
    assert_eq!(data, sealed, "nothing is decrypted under a forged tag");
}

#[test]
fn x25519_vectors() {
    let scalar = block("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4");
    let point = block("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c");
    let expected = "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552";
    assert_eq!(x25519::x25519(&scalar, &point), *hex(expected), "RFC 7748 5.2");
    let secret = block("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let expected = "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";
    assert_eq!(x25519::public_key(&secret), *hex(expected), "RFC 7748 6.1");
}

#[test]
fn signatures_from_openssl_and_changed_ones() {
    let message = b"OS-DEV ECDSA KAT vector";
    let p256 =
        |signature: &[u8]| ecdsa::verify_p256_der(&signature_vector("P256_PUB_HEX"), &sha256(message), signature);
    let p384 =
        |signature: &[u8]| ecdsa::verify_p384_der(&signature_vector("P384_PUB_HEX"), &sha384(message), signature);
    let (modulus, exponent) = (signature_vector("RSA_N_HEX"), signature_vector("RSA_E_HEX"));
    let key = PublicKey { modulus: &modulus, exponent: &exponent };
    let rsa = |signature: &[u8]| key.verify_pkcs1_sha256(signature, &sha256(b"OS-DEV RSA KAT vector"));
    let checks: [(&str, &Verify); 3] = [("P256_SIG_HEX", &p256), ("P384_SIG_HEX", &p384), ("RSA_SIG_HEX", &rsa)];
    for (name, verify) in checks {
        let mut signature = signature_vector(name);
        assert!(verify(&signature).is_ok(), "{name}");
        let middle = signature.len() / 2;
        signature[middle] ^= 1;
        assert!(verify(&signature).is_err(), "{name} changed");
    }
}

#[test]
fn two_curves_at_once() {
    std::thread::scope(|scope| (0..4).for_each(|_| drop(scope.spawn(signatures_from_openssl_and_changed_ones))));
}
