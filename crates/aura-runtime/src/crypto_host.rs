//! Byte-list adapters for the crypto host entries. Each native entry names
//! one algorithm directly so unrelated primitives can be discarded.
use super::{host_bytes_arg, host_bytes_value, host_expect_arity, host_int64_arg};
use crate::diag::{Diagnostic, Result};
use crate::runtime_value::{TupleValue, Value};
use aura_core::types::Type;
use hmac::{Hmac, Mac};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};
use sha3::{Sha3_256, Sha3_512};

// Keep the interpreter lookup in one discardable table. A string match
// can fold fragments of host names into shared read-only data even when
// a native program has no reference to an interpreter entry.
pub(super) fn host_function(name: &str) -> Option<super::HostBuiltinFn> {
    static ENTRIES: &[(&str, super::HostBuiltinFn)] = &[
        ("__aura_aes256_gcm_decrypt", aes256_gcm_decrypt),
        ("__aura_aes256_gcm_encrypt", aes256_gcm_encrypt),
        (
            "__aura_chacha20_poly1305_decrypt",
            chacha20_poly1305_decrypt,
        ),
        (
            "__aura_chacha20_poly1305_encrypt",
            chacha20_poly1305_encrypt,
        ),
        ("__aura_ed25519_public_key", ed25519_public_key),
        ("__aura_ed25519_sign", ed25519_sign),
        ("__aura_ed25519_verify", ed25519_verify),
        ("argon2id", argon2id),
        ("blake3", blake3),
        ("constant_time_eq", super::host_bytes_constant_time_eq),
        ("hkdf_sha256", hkdf_sha256),
        ("hmac_sha224", hmac_sha224),
        ("hmac_sha256", hmac_sha256),
        ("hmac_sha384", hmac_sha384),
        ("hmac_sha3_256", hmac_sha3_256),
        ("hmac_sha3_512", hmac_sha3_512),
        ("hmac_sha512", hmac_sha512),
        ("pbkdf2_sha256", pbkdf2_sha256),
        ("secure_bytes", secure_bytes),
        ("sha224", sha224),
        ("sha256", sha256),
        ("sha384", sha384),
        ("sha3_256", sha3_256),
        ("sha3_512", sha3_512),
        ("sha512", sha512),
    ];
    let member = name.strip_prefix("crypto::")?;
    let index = ENTRIES
        .binary_search_by_key(&member, |(key, _)| *key)
        .ok()?;
    Some(ENTRIES[index].1)
}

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
    ($seal:ident, $open:ident, $algorithm:ident) => {
        pub(crate) fn $seal(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            let name = concat!("crypto::__aura_", stringify!($seal));
            cipher(name, &args, &aead::$algorithm, true)
        }
        pub(crate) fn $open(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            let name = concat!("crypto::__aura_", stringify!($open));
            cipher(name, &args, &aead::$algorithm, false)
        }
    };
}

fn cipher(
    name: &str,
    args: &[Value],
    algorithm: &'static aead::Algorithm,
    seal: bool,
) -> Result<Value> {
    host_expect_arity(name, args, 4)?;
    let key = host_bytes_arg(args, 0, name)?;
    let nonce = host_bytes_arg(args, 1, name)?;
    let key = LessSafeKey::new(UnboundKey::new(algorithm, &key).map_err(|_| invalid(name))?);
    let nonce = Nonce::try_assume_unique_for_key(&nonce).map_err(|_| invalid(name))?;
    let mut data = host_bytes_arg(args, 2, name)?.into_owned();
    let aad = Aad::from(host_bytes_arg(args, 3, name)?);
    if seal {
        key.seal_in_place_append_tag(nonce, aad, &mut data)
            .map_err(|_| invalid(name))?;
        return host_bytes_value(data, name);
    }
    // Only return authenticated bytes. Keep empty plaintext distinct from
    // a rejected tag, and discard the entire buffer on failure.
    let (valid, output) = match key.open_in_place(nonce, aad, &mut data) {
        Ok(plaintext) => {
            let len = plaintext.len();
            data.truncate(len);
            (true, data)
        }
        Err(_) => (false, Vec::new()),
    };
    Ok(Value::Tuple(TupleValue {
        element_types: vec![
            Type::named("bool"),
            Type::Named("list".into(), vec![Type::named("uint8")]),
        ],
        elements: vec![Value::Bool(valid), host_bytes_value(output, name)?],
    }))
}

authenticated_cipher!(aes256_gcm_encrypt, aes256_gcm_decrypt, AES_256_GCM);
authenticated_cipher!(
    chacha20_poly1305_encrypt,
    chacha20_poly1305_decrypt,
    CHACHA20_POLY1305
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
