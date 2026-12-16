//! Host signatures for the byte-oriented crypto module.
use super::{
    builtin_span, bytes_vec_type_ref, function_info, function_only_namespace, int_expr, type_ref,
    value_param, value_param_with_default, ModuleNamespace, TypeRef,
};

pub(super) fn namespace() -> ModuleNamespace {
    let bytes = bytes_vec_type_ref;
    let int = || type_ref("int64", Vec::new());
    let boolean = || type_ref("bool", Vec::new());
    let function = |name: &str, inputs: &[&str], output| {
        let params = inputs
            .iter()
            .map(|name| value_param(name, bytes()))
            .collect();
        function_info("crypto", name, params, output)
    };
    let mut functions = Vec::new();
    for name in [
        "sha224",
        "sha256",
        "sha384",
        "sha512",
        "__aura_sha3_256",
        "__aura_sha3_512",
        "blake3",
    ] {
        functions.push(function(name, &["message"], bytes()));
    }
    for name in [
        "hmac_sha224",
        "hmac_sha256",
        "hmac_sha384",
        "hmac_sha512",
        "hmac_sha3_256",
        "hmac_sha3_512",
    ] {
        functions.push(function(name, &["key", "message"], bytes()));
    }
    let cipher_inputs = &["key", "nonce", "data", "aad"];
    for name in [
        "__aura_aes256_gcm_encrypt",
        "__aura_chacha20_poly1305_encrypt",
    ] {
        functions.push(function(name, cipher_inputs, bytes()));
    }
    for name in [
        "__aura_aes256_gcm_decrypt",
        "__aura_chacha20_poly1305_decrypt",
    ] {
        functions.push(function(
            name,
            cipher_inputs,
            TypeRef::tuple(vec![boolean(), bytes()], false, builtin_span()),
        ));
    }
    functions.extend([
        function("constant_time_eq", &["left", "right"], boolean()),
        function("__aura_ed25519_public_key", &["seed"], bytes()),
        function("__aura_ed25519_sign", &["seed", "message"], bytes()),
        function(
            "__aura_ed25519_verify",
            &["key", "message", "signature"],
            boolean(),
        ),
        function("__aura_argon2id", &["password", "salt"], bytes()),
        function_info(
            "crypto",
            "secure_bytes",
            vec![value_param("n", int())],
            bytes(),
        ),
        function_info(
            "crypto",
            "hkdf_sha256",
            vec![
                value_param("input", bytes()),
                value_param("salt", bytes()),
                value_param("info", bytes()),
                value_param("length", int()),
            ],
            bytes(),
        ),
        function_info(
            "crypto",
            "pbkdf2_sha256",
            vec![
                value_param("password", bytes()),
                value_param("salt", bytes()),
                value_param_with_default("iterations", int(), int_expr(600_000)),
            ],
            bytes(),
        ),
    ]);
    function_only_namespace("crypto", functions)
}

#[cfg(test)]
#[path = "crypto_tests.rs"]
mod tests;
