use crate::{check_source, run_source, verify, verify_program};

const EXAMPLE: &str = include_str!("../../../examples/crypto/message.au");

#[test]
fn crypto_example_runs_and_proves_digest_size() {
    assert_eq!(run_source(EXAMPLE).unwrap().stdout.trim(), "verified");
    if verify::smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI requires an SMT solver"
        );
        return;
    }
    let program = check_source(EXAMPLE).unwrap();
    let report = verify_program(&program, &verify::Options::default()).unwrap();
    let digest = report
        .function_reports
        .iter()
        .find(|f| f.name == "fingerprint")
        .unwrap();
    assert!(digest.checks > 0);
    assert_eq!(digest.proved, digest.checks);
}

#[test]
fn crypto_invalid_sizes_are_recoverable() {
    let output = run_source(
        r#"
import crypto

def main():
    key = crypto.ed25519_generate()
    match crypto.aes256_gcm_encrypt(b"", b"", b"", b""):
        case Err(crypto.Error.KeyLength):
            print("key")
        case _:
            print("unexpected")
    match crypto.chacha20_poly1305_decrypt(key, b"", b"", b""):
        case Err(crypto.Error.NonceLength):
            print("nonce")
        case _:
            print("unexpected")
    match crypto.aes256_gcm_decrypt(key, crypto.secure_bytes(12), b"", b""):
        case Err(crypto.Error.Authentication):
            print("authentication")
        case _:
            print("unexpected")
    match crypto.ed25519_verify(key, b"", b""):
        case Err(crypto.Error.SignatureLength):
            print("signature")
        case _:
            print("unexpected")
"#,
    )
    .unwrap();
    assert_eq!(
        output.stdout.lines().collect::<Vec<_>>(),
        ["key", "nonce", "authentication", "signature"]
    );
}

#[test]
fn crypto_invalid_derivation_size_stops_at_the_host_boundary() {
    let error = run_source(
        r#"
import crypto

def main():
    print(crypto.hkdf_sha256(b"secret", b"", b"", 8161))
"#,
    )
    .unwrap_err();
    assert_eq!(error.code, "AU4009");
}

#[test]
fn crypto_generated_seed_signs_and_verifies() {
    let output = run_source(
        r#"
import crypto

def main():
    seed = crypto.ed25519_generate()
    match crypto.ed25519_public_key(seed):
        case Ok(key):
            match crypto.ed25519_sign(seed, b"message"):
                case Ok(signature):
                    print(signature.len())
                    match crypto.ed25519_verify(key, b"message", signature):
                        case Ok(valid):
                            print(valid)
                        case Err(_):
                            print("verification error")
                case Err(_):
                    print("signing error")
        case Err(_):
            print("key error")
"#,
    )
    .unwrap();
    assert_eq!(output.stdout.lines().collect::<Vec<_>>(), ["64", "true"]);
}

#[test]
fn crypto_password_derivation_accepts_the_default_and_explicit_iterations() {
    let source = r#"
import bytes
import crypto

def derive(password: list[uint8], salt: list[uint8]) -> list[uint8]:
    requires salt.len() >= 16
    ensures result.len() == 32
    return crypto.pbkdf2_sha256(password, salt)

def main():
    print(bytes.hex_encode(crypto.pbkdf2_sha256(b"password", b"1234567890abcdef", 2)))
"#;
    // Python hashlib.pbkdf2_hmac("sha256", b"password", b"1234567890abcdef", 2).
    assert_eq!(
        run_source(source).unwrap().stdout.trim(),
        "21a62c25de011bef1340c0ce3bc20843124c717f4716eb8f41529bf54213333a"
    );
}
