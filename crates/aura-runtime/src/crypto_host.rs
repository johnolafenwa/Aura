//! Byte-list adapters for the crypto host entries. Each native entry names
//! one algorithm directly so unrelated primitives can be discarded.
use super::{host_bytes_arg, host_bytes_value, host_expect_arity, host_int64_arg};
use crate::diag::{Diagnostic, Result};
use crate::runtime_value::{TupleValue, Value};
use aura_core::types::Type;
use aura_crypto::{self as crypto, Operation};

pub(super) fn host_function(name: &str) -> Option<super::HostBuiltinFn> {
    Some(match Operation::lookup(name)? {
        Operation::Aes256GcmDecrypt => aes256_gcm_decrypt,
        Operation::Aes256GcmEncrypt => aes256_gcm_encrypt,
        Operation::Chacha20Poly1305Decrypt => chacha20_poly1305_decrypt,
        Operation::Chacha20Poly1305Encrypt => chacha20_poly1305_encrypt,
        Operation::Ed25519PublicKey => ed25519_public_key,
        Operation::Ed25519Sign => ed25519_sign,
        Operation::Ed25519Verify => ed25519_verify,
        Operation::Argon2id => argon2id,
        Operation::Blake3 => blake3,
        Operation::ConstantTimeEq => super::host_bytes_constant_time_eq,
        Operation::HkdfSha256 => hkdf_sha256,
        Operation::HmacSha224 => hmac_sha224,
        Operation::HmacSha256 => hmac_sha256,
        Operation::HmacSha384 => hmac_sha384,
        Operation::HmacSha3256 => hmac_sha3_256,
        Operation::HmacSha3512 => hmac_sha3_512,
        Operation::HmacSha512 => hmac_sha512,
        Operation::Pbkdf2Sha256 => pbkdf2_sha256,
        Operation::SecureBytes => secure_bytes,
        Operation::Sha224 => sha224,
        Operation::Sha256 => sha256,
        Operation::Sha384 => sha384,
        Operation::Sha3256 => sha3_256,
        Operation::Sha3512 => sha3_512,
        Operation::Sha512 => sha512,
    })
}

fn invalid(name: &str) -> Diagnostic {
    Diagnostic::coded("AU4001", crypto::invalid_parameters(name))
}

// Convert byte-list arguments without making additional copies of
// unboxed lists. Each function has its own native entry.
macro_rules! byte_function {
    ($func:ident,$op:ident, $arity:literal, |$args:ident, $name:ident| $body:expr) => {
        pub(crate) fn $func($args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            let $name = Operation::$op.name();
            host_expect_arity($name, &$args, $arity)?;
            let output = $body.ok_or_else(|| invalid($name))?;
            host_bytes_value(output, $name)
        }
    };
}

macro_rules! digest {
    ($func:ident,$op:ident) => {
        byte_function!($func, $op, 1, |args, name| Some(crypto::$func(
            &host_bytes_arg(&args, 0, name)?
        )));
    };
}

macro_rules! pair {
    ($func:ident,$op:ident) => {
        byte_function!($func, $op, 2, |args, name| crypto::$func(
            &host_bytes_arg(&args, 0, name)?,
            &host_bytes_arg(&args, 1, name)?
        ));
    };
}

digest!(blake3, Blake3);
digest!(sha224, Sha224);
digest!(sha256, Sha256);
digest!(sha384, Sha384);
digest!(sha3_256, Sha3256);
digest!(sha3_512, Sha3512);
digest!(sha512, Sha512);
pair!(ed25519_sign, Ed25519Sign);
pair!(argon2id, Argon2id);
pair!(hmac_sha224, HmacSha224);
pair!(hmac_sha256, HmacSha256);
pair!(hmac_sha384, HmacSha384);
pair!(hmac_sha3_256, HmacSha3256);
pair!(hmac_sha3_512, HmacSha3512);
pair!(hmac_sha512, HmacSha512);

byte_function!(ed25519_public_key, Ed25519PublicKey, 1, |args, name| {
    crypto::ed25519_public_key(&host_bytes_arg(&args, 0, name)?)
});
byte_function!(
    hkdf_sha256,
    HkdfSha256,
    4,
    |args, name| crypto::hkdf_sha256(
        &host_bytes_arg(&args, 0, name)?,
        &host_bytes_arg(&args, 1, name)?,
        &host_bytes_arg(&args, 2, name)?,
        host_int64_arg(&args, 3, name)?
    )
);
byte_function!(pbkdf2_sha256, Pbkdf2Sha256, 3, |args, name| {
    crypto::pbkdf2_sha256(
        &host_bytes_arg(&args, 0, name)?,
        &host_bytes_arg(&args, 1, name)?,
        host_int64_arg(&args, 2, name)?,
    )
});

pub(crate) fn secure_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = Operation::SecureBytes.name();
    host_expect_arity(name, &args, 1)?;
    let count = usize::try_from(host_int64_arg(&args, 0, name)?).map_err(|_| invalid(name))?;
    let output = crate::randomness::secure_bytes(count)
        .map_err(|err| Diagnostic::coded("AU4005", err.to_string()))?;
    host_bytes_value(output, name)
}

pub(crate) fn ed25519_verify(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = Operation::Ed25519Verify.name();
    host_expect_arity(name, &args, 3)?;
    Ok(Value::Bool(crypto::ed25519_verify(
        &host_bytes_arg(&args, 0, name)?,
        &host_bytes_arg(&args, 1, name)?,
        &host_bytes_arg(&args, 2, name)?,
    )))
}

macro_rules! authenticated_cipher {
    ($func:ident,$op:ident) => {
        pub(crate) fn $func(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
            cipher(Operation::$op, &args)
        }
    };
}

authenticated_cipher!(aes256_gcm_decrypt, Aes256GcmDecrypt);
authenticated_cipher!(aes256_gcm_encrypt, Aes256GcmEncrypt);
authenticated_cipher!(chacha20_poly1305_decrypt, Chacha20Poly1305Decrypt);
authenticated_cipher!(chacha20_poly1305_encrypt, Chacha20Poly1305Encrypt);

fn cipher(op: Operation, args: &[Value]) -> Result<Value> {
    let name = op.name();
    host_expect_arity(name, args, 4)?;
    let (valid, output) = crypto::cipher(
        op,
        &host_bytes_arg(args, 0, name)?,
        &host_bytes_arg(args, 1, name)?,
        host_bytes_arg(args, 2, name)?.into_owned(),
        &host_bytes_arg(args, 3, name)?,
    )
    .ok_or_else(|| invalid(name))?;
    if matches!(
        op,
        Operation::Aes256GcmEncrypt | Operation::Chacha20Poly1305Encrypt
    ) {
        return host_bytes_value(output, name);
    }
    Ok(Value::Tuple(TupleValue {
        element_types: vec![
            Type::named("bool"),
            Type::Named("list".into(), vec![Type::named("uint8")]),
        ]
        .into(),
        elements: vec![Value::Bool(valid), host_bytes_value(output, name)?],
    }))
}
