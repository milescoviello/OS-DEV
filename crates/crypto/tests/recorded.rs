use crypto::aes::Aes128;
use crypto::gcm::Gcm;
use crypto::rsa::PublicKey;
use crypto::sha2::{sha256, sha384, sha512};
use crypto::{Invalid, chacha20poly1305, ecdsa, hkdf, sha1, x25519};
use testkit::{Fold, Recording, Rng, hex};

type Part = fn(&mut Rng, &mut Fold);

const VECTORS: &str = include_str!("../../../tests/crypto/sigvectors.h");

fn fill(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len).map(|_| rng.byte()).collect()
}

fn array<const N: usize>(rng: &mut Rng) -> [u8; N] {
    fill(rng, N).try_into().unwrap()
}

fn vector(name: &str) -> Vec<u8> {
    let define = VECTORS.split("#define ").find(|define| define.split_whitespace().next() == Some(name)).unwrap();
    let text: String = define.split('"').skip(1).step_by(2).collect();
    if !name.ends_with("_HEX") {
        return text.into_bytes();
    }
    hex(&text)
}

fn status(result: Result<(), Invalid>) -> i32 {
    if result.is_ok() { 0 } else { -1 }
}

fn hashes(rng: &mut Rng, fold: &mut Fold) {
    for len in 0..=300 {
        let data = fill(rng, len);
        fold.bytes(&sha1::sha1(&data));
        fold.bytes(&sha256(&data));
        fold.bytes(&sha384(&data));
        fold.bytes(&sha512(&data));
    }
}

fn ciphers(rng: &mut Rng, fold: &mut Fold) {
    for i in 0..600 {
        let len = if i < 200 { i } else { rng.below(3000) };
        let aad_len = rng.below(80);
        let key: [u8; 32] = array(rng);
        let wide_nonce: [u8; 16] = array(rng);
        let aad = &fill(rng, 80)[..aad_len];
        let data = fill(rng, len);
        let (short_key, nonce) = (key.first_chunk().unwrap(), wide_nonce.first_chunk().unwrap());

        let gcm = Gcm::new(short_key);
        let mut sealed = data.clone();
        let tag = gcm.seal(&mut sealed, aad, nonce);
        fold.bytes(&sealed);
        fold.bytes(&tag);
        fold.number(status(gcm.open(&mut sealed, aad, nonce, &tag)));
        assert_eq!(sealed, data);

        let tag = chacha20poly1305::seal(&mut sealed, aad, &key, nonce);
        fold.bytes(&sealed);
        fold.bytes(&tag);
        fold.number(status(chacha20poly1305::open(&mut sealed, aad, &key, nonce, &tag)));
        assert_eq!(sealed, data);

        Aes128::new(short_key).apply_counter(&mut sealed, &wide_nonce, 0);
        fold.bytes(&sealed);
        chacha20poly1305::keystream(&mut sealed, &key, rng.next_u64() as u32, nonce);
        fold.bytes(&sealed);
    }
}

fn derivation(rng: &mut Rng, fold: &mut Fold) {
    for i in 0..400 {
        let (key_len, len, info, want) = (rng.below(200), rng.below(1000), rng.below(255), rng.below(600));
        let key = &fill(rng, 200)[..key_len];
        let data = fill(rng, 1000);
        let secret = array(rng);
        let mut out = vec![0; want];
        fold.bytes(&hkdf::hmac(key, &data[..len]));
        fold.bytes(&hkdf::extract(key, &data[..len]));
        fold.number(status(hkdf::expand(&secret, &data[..info], &mut out)));
        fold.bytes(&out);
        let label = [&b"finished"[..], b"c hs traffic", b"key", b"iv", b""][i % 5];
        fold.number(status(hkdf::expand_label(&secret, label, &data[..info], &mut out)));
        fold.bytes(&out);
    }
}

fn exchange(rng: &mut Rng, fold: &mut Fold) {
    for i in 0..60 {
        let scalar = array(rng);
        let point = match i % 8 {
            0 => [0; 32],
            4 => [0xFF; 32],
            _ => array(rng),
        };
        fold.bytes(&x25519::x25519(&scalar, &point));
        fold.bytes(&x25519::public_key(&scalar));
    }
}

fn ecdsa_signatures(rng: &mut Rng, fold: &mut Fold) {
    let message = vector("ECDSA_MSG");
    for curve in ["P256", "P384"] {
        let (key, signature) = (vector(&format!("{curve}_PUB_HEX")), vector(&format!("{curve}_SIG_HEX")));
        for i in 0..80 {
            let (mut key, mut signature) = (key.clone(), signature.clone());
            let cut = if i % 8 == 7 { rng.below(signature.len() as u32) } else { signature.len() };
            if (1..=4).contains(&(i % 8)) {
                let at = rng.below(signature.len() as u32);
                signature[at] = rng.byte();
            }
            if i % 8 == 5 {
                let at = rng.below(key.len() as u32);
                key[at] ^= 1;
            }
            fold.number(status(match curve {
                "P256" => ecdsa::verify_p256_der(&key, &sha256(&message), &signature[..cut]),
                _ => ecdsa::verify_p384_der(&key, &sha384(&message), &signature[..cut]),
            }));
        }
    }
}

fn rsa_signatures(rng: &mut Rng, fold: &mut Fold) {
    let (modulus, exponent, signature) = (vector("RSA_N_HEX"), vector("RSA_E_HEX"), vector("RSA_SIG_HEX"));
    let key = PublicKey { modulus: &modulus, exponent: &exponent };
    let hash = sha256(&vector("RSA_MSG"));
    let long_hash = sha384(&vector("ECDSA_MSG"));
    for i in 0..40 {
        let mut signature = signature.clone();
        if i % 2 == 1 {
            let at = rng.below(signature.len() as u32);
            signature[at] ^= 1 + rng.below(255) as u8;
        }
        fold.number(status(key.verify_pkcs1_sha256(&signature, &hash)));
        fold.number(status(key.verify_pss_sha256(&signature, &hash)));
        let len = signature.len() - usize::from(i % 3 == 0);
        fold.number(status(key.verify_pkcs1_sha384(&signature[..len], &long_hash)));
    }
}

fn rsa_keys(rng: &mut Rng, fold: &mut Fold) {
    const TAGS: [u8; 10] = [0x30, 0x02, 0x00, 0x01, 0x03, 0x05, 0x81, 0x82, 0x08, 0x10];
    for _ in 0..20_000 {
        let len = rng.below(24);
        let mut der = fill(rng, len);
        for byte in &mut der {
            if rng.below(4) != 0 {
                *byte = rng.pick(&TAGS);
            }
        }
        let key = PublicKey::from_der(&der);
        fold.number(status(key.map(drop)));
        if let Ok(key) = key {
            fold.bytes(key.modulus);
            fold.bytes(key.exponent);
        }
    }
}

#[test]
fn matches_the_c() {
    let mut recording = Recording::open("crypto");
    let mut fold = Fold::default();
    let mut rng = Rng::new(0x5EED);
    let parts: [(&str, Part); 7] = [
        ("hashes", hashes),
        ("ciphers", ciphers),
        ("derivation", derivation),
        ("exchange", exchange),
        ("ecdsa", ecdsa_signatures),
        ("rsa", rsa_signatures),
        ("rsa keys", rsa_keys),
    ];
    for (name, run) in parts {
        run(&mut rng, &mut fold);
        recording.check_fold(name, &mut fold);
    }
    recording.finish();
}
