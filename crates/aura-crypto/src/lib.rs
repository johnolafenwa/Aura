//! Non-generic adapters keep the cryptographic libraries and their
//! constant pools out of unrelated native programs. As with the format
//! codecs, the interpreter enables whole-program optimization.
#![cfg_attr(not(feature = "interpreter-lto"), no_builtins)]

use hmac::{Hmac, Mac};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};
use sha3::{Sha3_256, Sha3_512};

macro_rules! operations {
    ($($variant:ident => $name:literal),* $(,)?) => {
        #[derive(Clone, Copy)]
        pub enum Operation {
            $($variant,)*
        }

        impl Operation {
            pub fn lookup(name: &str) -> Option<Self> {
                static ENTRIES: &[(&str, Operation)] = &[
                    $((concat!("crypto::", $name), Operation::$variant),)*
                ];
                let index = ENTRIES.binary_search_by_key(&name, |entry| entry.0).ok()?;
                Some(ENTRIES[index].1)
            }

            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("crypto::", $name),)*
                }
            }
        }
    };
}

operations! {
    Aes256GcmDecrypt => "__aura_aes256_gcm_decrypt",
    Aes256GcmEncrypt => "__aura_aes256_gcm_encrypt",
    Argon2id => "__aura_argon2id",
    Chacha20Poly1305Decrypt => "__aura_chacha20_poly1305_decrypt",
    Chacha20Poly1305Encrypt => "__aura_chacha20_poly1305_encrypt",
    Ed25519PublicKey => "__aura_ed25519_public_key",
    Ed25519Sign => "__aura_ed25519_sign",
    Ed25519Verify => "__aura_ed25519_verify",
    Sha3256 => "__aura_sha3_256",
    Sha3512 => "__aura_sha3_512",
    Blake3 => "blake3",
    ConstantTimeEq => "constant_time_eq",
    HkdfSha256 => "hkdf_sha256",
    HmacSha224 => "hmac_sha224",
    HmacSha256 => "hmac_sha256",
    HmacSha384 => "hmac_sha384",
    HmacSha3256 => "hmac_sha3_256",
    HmacSha3512 => "hmac_sha3_512",
    HmacSha512 => "hmac_sha512",
    Pbkdf2Sha256 => "pbkdf2_sha256",
    SecureBytes => "secure_bytes",
    Sha224 => "sha224",
    Sha256 => "sha256",
    Sha384 => "sha384",
    Sha512 => "sha512",
}

pub fn invalid_parameters(name: &str) -> String {
    format!("invalid parameters for `{name}`")
}

macro_rules! hash_pair {
    ($hash:ident,$mac:ident,$algorithm:ty) => {
        pub fn $hash(input: &[u8]) -> Vec<u8> {
            <$algorithm>::digest(input).to_vec()
        }
        pub fn $mac(key: &[u8], input: &[u8]) -> Option<Vec<u8>> {
            let mut mac = <Hmac<$algorithm> as Mac>::new_from_slice(key).ok()?;
            mac.update(input);
            Some(mac.finalize().into_bytes().to_vec())
        }
    };
}

hash_pair!(sha224, hmac_sha224, Sha224);
hash_pair!(sha256, hmac_sha256, Sha256);
hash_pair!(sha384, hmac_sha384, Sha384);
hash_pair!(sha512, hmac_sha512, Sha512);
hash_pair!(sha3_256, hmac_sha3_256, Sha3_256);
hash_pair!(sha3_512, hmac_sha3_512, Sha3_512);

pub fn blake3(input: &[u8]) -> Vec<u8> {
    blake3::hash(input).as_bytes().to_vec()
}

pub fn cipher(
    op: Operation,
    key: &[u8],
    nonce: &[u8],
    mut data: Vec<u8>,
    aad: &[u8],
) -> Option<(bool, Vec<u8>)> {
    let (algorithm, seal) = match op {
        Operation::Aes256GcmEncrypt => (&aead::AES_256_GCM, true),
        Operation::Aes256GcmDecrypt => (&aead::AES_256_GCM, false),
        Operation::Chacha20Poly1305Encrypt => (&aead::CHACHA20_POLY1305, true),
        Operation::Chacha20Poly1305Decrypt => (&aead::CHACHA20_POLY1305, false),
        _ => return None,
    };
    let key = LessSafeKey::new(UnboundKey::new(algorithm, key).ok()?);
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    let aad = Aad::from(aad);
    if seal {
        key.seal_in_place_append_tag(nonce, aad, &mut data).ok()?;
        return Some((true, data));
    }
    // Never expose a partially decrypted buffer, even for a malformed tag.
    match key.open_in_place(nonce, aad, &mut data) {
        Ok(plaintext) => {
            let len = plaintext.len();
            data.truncate(len);
            Some((true, data))
        }
        Err(_) => Some((false, Vec::new())),
    }
}

pub fn ed25519_public_key(seed: &[u8]) -> Option<Vec<u8>> {
    let key = Ed25519KeyPair::from_seed_unchecked(seed).ok()?;
    Some(key.public_key().as_ref().to_vec())
}

pub fn ed25519_sign(seed: &[u8], message: &[u8]) -> Option<Vec<u8>> {
    let key = Ed25519KeyPair::from_seed_unchecked(seed).ok()?;
    Some(key.sign(message).as_ref().to_vec())
}

pub fn ed25519_verify(key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message, signature)
        .is_ok()
}

pub fn hkdf_sha256(input: &[u8], salt: &[u8], info: &[u8], length: i64) -> Option<Vec<u8>> {
    if !(1..=255 * 32).contains(&length) {
        return None;
    }
    let mut output = vec![0; length as usize];
    hkdf::Hkdf::<Sha256>::new(Some(salt), input)
        .expand(info, &mut output)
        .ok()?;
    Some(output)
}

pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: i64) -> Option<Vec<u8>> {
    if !(1..=10_000_000).contains(&iterations) {
        return None;
    }
    Some(pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password, salt, iterations as u32).to_vec())
}

fn derive_password(algorithm: argon2::Argon2<'_>, password: &[u8], salt: &[u8]) -> Option<Vec<u8>> {
    let mut output = vec![0; 32];
    algorithm
        .hash_password_into(password, salt, &mut output)
        .ok()?;
    Some(output)
}

pub fn argon2id(password: &[u8], salt: &[u8]) -> Option<Vec<u8>> {
    let params = argon2::Params::new(19 * 1024, 2, 1, Some(32)).ok()?;
    let algorithm =
        argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    derive_password(algorithm, password, salt)
}

#[cfg(test)]
mod tests;
