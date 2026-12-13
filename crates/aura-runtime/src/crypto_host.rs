//! Byte-list adapters for the crypto host entries. Each native entry names
//! one algorithm directly so unrelated primitives can be discarded.
use super::{host_bytes_arg, host_bytes_value, host_expect_arity, host_int64_arg};
use crate::diag::{Diagnostic, Result};
use crate::runtime_value::{TupleValue, Value};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use aura_core::types::Type;
use chacha20poly1305::ChaCha20Poly1305;
use hmac::{Hmac, Mac};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};
use sha3::{Sha3_256, Sha3_512};

fn invalid(name: &str) -> Diagnostic {
    Diagnostic::coded("AU4001", format!("invalid parameters for `{name}`"))
}

macro_rules! hash_pair {
    ($hash:ident, $mac:ident, $algorithm:ty) => {
        pub(crate) fn $hash(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            let name = concat!("crypto::", stringify!($hash));
            host_expect_arity(name, &args, 1)?;
            let input = host_bytes_arg(&args, 0, name)?;
            host_bytes_value(<$algorithm>::digest(input).to_vec(), name)
        }

        pub(crate) fn $mac(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            let name = concat!("crypto::", stringify!($mac));
            host_expect_arity(name, &args, 2)?;
            let key = host_bytes_arg(&args, 0, name)?;
            let input = host_bytes_arg(&args, 1, name)?;
            let mut mac =
                <Hmac<$algorithm> as Mac>::new_from_slice(&key).map_err(|_| invalid(name))?;
            mac.update(&input);
            host_bytes_value(mac.finalize().into_bytes().to_vec(), name)
        }
    };
}

hash_pair!(sha224, hmac_sha224, Sha224);
hash_pair!(sha256, hmac_sha256, Sha256);
hash_pair!(sha384, hmac_sha384, Sha384);
hash_pair!(sha512, hmac_sha512, Sha512);
hash_pair!(sha3_256, hmac_sha3_256, Sha3_256);
hash_pair!(sha3_512, hmac_sha3_512, Sha3_512);

pub(crate) fn blake3(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::blake3";
    host_expect_arity(name, &args, 1)?;
    let input = host_bytes_arg(&args, 0, name)?;
    host_bytes_value(blake3::hash(&input).as_bytes().to_vec(), name)
}

pub(crate) fn secure_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::secure_bytes";
    host_expect_arity(name, &args, 1)?;
    let count = usize::try_from(host_int64_arg(&args, 0, name)?).map_err(|_| invalid(name))?;
    let output = crate::randomness::secure_bytes(count)
        .map_err(|err| Diagnostic::coded("AU4005", err.to_string()))?;
    host_bytes_value(output, name)
}

macro_rules! authenticated_cipher {
    ($seal:ident, $open:ident, $algorithm:ty) => {
        pub(crate) fn $seal(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            let name = concat!("crypto::__aura_", stringify!($seal));
            cipher_inputs(name, &args, |key, nonce, payload| {
                let cipher = <$algorithm>::new_from_slice(key).map_err(|_| invalid(name))?;
                let ciphertext = cipher.encrypt(nonce, payload).map_err(|_| invalid(name))?;
                host_bytes_value(ciphertext, name)
            })
        }

        pub(crate) fn $open(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            let name = concat!("crypto::__aura_", stringify!($open));
            cipher_inputs(name, &args, |key, nonce, payload| {
                let cipher = <$algorithm>::new_from_slice(key).map_err(|_| invalid(name))?;
                let opened = cipher.decrypt(nonce, payload);
                // An empty plaintext is valid. Preserve the authentication bit
                // separately and keep failed opens free of plaintext.
                Ok(Value::Tuple(TupleValue {
                    element_types: vec![
                        Type::named("bool"),
                        Type::Named("list".into(), vec![Type::named("uint8")]),
                    ],
                    elements: vec![
                        Value::Bool(opened.is_ok()),
                        host_bytes_value(opened.unwrap_or_default(), name)?,
                    ],
                }))
            })
        }
    };
}

fn cipher_inputs(
    name: &str,
    args: &[Value],
    apply: impl FnOnce(&[u8], &Nonce<aes_gcm::aead::consts::U12>, Payload<'_, '_>) -> Result<Value>,
) -> Result<Value> {
    host_expect_arity(name, args, 4)?;
    let key = host_bytes_arg(args, 0, name)?;
    let nonce = host_bytes_arg(args, 1, name)?;
    let msg = host_bytes_arg(args, 2, name)?;
    let aad = host_bytes_arg(args, 3, name)?;
    if nonce.len() != 12 {
        return Err(invalid(name));
    }
    apply(
        &key,
        Nonce::from_slice(&nonce),
        Payload {
            msg: &msg,
            aad: &aad,
        },
    )
}

authenticated_cipher!(aes256_gcm_encrypt, aes256_gcm_decrypt, Aes256Gcm);
authenticated_cipher!(
    chacha20_poly1305_encrypt,
    chacha20_poly1305_decrypt,
    ChaCha20Poly1305
);

fn signing_key(args: &[Value], name: &str) -> Result<Ed25519KeyPair> {
    let seed = host_bytes_arg(args, 0, name)?;
    // The input contains only the seed. Derive the public key internally.
    Ed25519KeyPair::from_seed_unchecked(&seed).map_err(|_| invalid(name))
}

pub(crate) fn ed25519_public_key(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::__aura_ed25519_public_key";
    host_expect_arity(name, &args, 1)?;
    host_bytes_value(
        signing_key(&args, name)?.public_key().as_ref().to_vec(),
        name,
    )
}

pub(crate) fn ed25519_sign(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::__aura_ed25519_sign";
    host_expect_arity(name, &args, 2)?;
    let key = signing_key(&args, name)?;
    let message = host_bytes_arg(&args, 1, name)?;
    host_bytes_value(key.sign(&message).as_ref().to_vec(), name)
}

pub(crate) fn ed25519_verify(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::__aura_ed25519_verify";
    host_expect_arity(name, &args, 3)?;
    let key = host_bytes_arg(&args, 0, name)?;
    let message = host_bytes_arg(&args, 1, name)?;
    let signature = host_bytes_arg(&args, 2, name)?;
    let key = UnparsedPublicKey::new(&ED25519, key);
    Ok(Value::Bool(key.verify(&message, &signature).is_ok()))
}

pub(crate) fn hkdf_sha256(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::hkdf_sha256";
    host_expect_arity(name, &args, 4)?;
    let input = host_bytes_arg(&args, 0, name)?;
    let salt = host_bytes_arg(&args, 1, name)?;
    let info = host_bytes_arg(&args, 2, name)?;
    let length = host_int64_arg(&args, 3, name)?;
    if !(1..=255 * 32).contains(&length) {
        return Err(invalid(name));
    }
    let mut output = vec![0; length as usize];
    hkdf::Hkdf::<Sha256>::new(Some(&salt), &input)
        .expand(&info, &mut output)
        .map_err(|_| invalid(name))?;
    host_bytes_value(output, name)
}

pub(crate) fn pbkdf2_sha256(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::pbkdf2_sha256";
    host_expect_arity(name, &args, 3)?;
    let password = host_bytes_arg(&args, 0, name)?;
    let salt = host_bytes_arg(&args, 1, name)?;
    let iterations = host_int64_arg(&args, 2, name)?;
    if !(1..=10_000_000).contains(&iterations) {
        return Err(invalid(name));
    }
    let output = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(&password, &salt, iterations as u32);
    host_bytes_value(output.to_vec(), name)
}

fn derive_password(algorithm: argon2::Argon2<'_>, password: &[u8], salt: &[u8]) -> Result<Vec<u8>> {
    let mut output = vec![0; 32];
    algorithm
        .hash_password_into(password, salt, &mut output)
        .map_err(|_| invalid("crypto::argon2id"))?;
    Ok(output)
}

pub(crate) fn argon2id(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "crypto::argon2id";
    host_expect_arity(name, &args, 2)?;
    let password = host_bytes_arg(&args, 0, name)?;
    let salt = host_bytes_arg(&args, 1, name)?;
    let params = argon2::Params::new(19 * 1024, 2, 1, Some(32)).map_err(|_| invalid(name))?;
    let algorithm =
        argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    host_bytes_value(derive_password(algorithm, &password, &salt)?, name)
}

#[cfg(test)]
#[path = "crypto_argon_tests.rs"]
mod tests;
