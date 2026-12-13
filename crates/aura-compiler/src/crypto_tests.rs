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
