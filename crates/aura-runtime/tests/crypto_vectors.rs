//! Published vectors exercised through the interpreter's host entry points.
use aura_runtime::bytes_codec::hex_decode;
use aura_runtime::integer::IntegerValue;
use aura_runtime::runtime_value::{
    host_builtins::host_builtin_function, runtime_bytes_from_host, Value,
};

fn b(data: &[u8]) -> Value {
    runtime_bytes_from_host(data).unwrap()
}

fn hex(text: &str) -> Value {
    b(&hex_decode(text).unwrap())
}

fn n(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn call(name: &str, args: Vec<Value>) -> Value {
    host_builtin_function(&format!("crypto::{name}")).unwrap_or_else(|| panic!("missing {name}"))(
        args, None,
    )
    .unwrap()
}

#[test]
fn published_hash_and_mac_vectors() {
    // NIST short-message examples for SHA-2 and SHA-3, RFC 4231 case 1.
    for (name,digest,tag) in [
        ("sha224","23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7","896fb1128abbdf196832107cd49df33f47b4b1169912ba4f53684b22"),
        ("sha256","ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"),
        ("sha384","cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7","afd03944d84895626b0825f4ab46907f15f9dadbe4101ec682aa034c7cebc59cfaea9ea9076ede7f4af152e8b2fa9cb6"),
        ("sha512","ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f","87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cdedaa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854"),
    ] {
        assert_eq!(call(name, vec![b(b"abc")]),hex(digest));
        assert_eq!(call(&format!("hmac_{name}"),vec![b(&[11;20]),b(b"Hi There")]),hex(tag));
    }
    // NIST HMAC_SHA3-256.pdf and HMAC_SHA3-512.pdf, sample 1.
    for (name,length,digest,tag) in [
        ("sha3_256",32,"3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532","4fe8e202c4f058e8dddc23d8c34e467343e23555e24fc2f025d598f558f67205"),
        ("sha3_512",64,"b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0","4efd629d6c71bf86162658f29943b1c308ce27cdfa6db0d9c3ce81763f9cbce5f7ebe9868031db1a8f8eb7b6b95e5c5e3f657a8996c86a2f6527e307f0213196"),
    ] {
        assert_eq!(call(&format!("__aura_{name}"),vec![b(b"abc")]),hex(digest));
        assert_eq!(call(&format!("hmac_{name}"),vec![b(&(0..length).collect::<Vec<_>>()), b(b"Sample message for keylen<blocklen")]),hex(tag));
    }
    // BLAKE3-team/BLAKE3 test_vectors/test_vectors.json, input_len 0.
    assert_eq!(
        call("blake3", vec![b(b"")]),
        hex("af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262")
    );
}

#[test]
fn authenticated_encryption() {
    for (name,key,nonce,message,aad,expected) in [
        // NIST GCM revised specification, case 14.
        ("aes256_gcm",b(&[0;32]),b(&[0;12]),b(&[0;16]),b(b""),
         "cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919"),
        // RFC 8439 section 2.8.2.
        ("chacha20_poly1305", b(&(128..160).collect::<Vec<_>>()),hex("070000004041424344454647"),
        b(b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it."), hex("50515253c0c1c2c3c4c5c6c7"),
        concat!("d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d6",
        "3dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b36",
        "92ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc",
        "3ff4def08e4b7a9de576d26586cec64b61161ae10b594f09e26a7e902ecbd0600691"))
    ] {
        let invoke=|op:&str,input:Value,header:Value| call(&format!("__aura_{name}_{op}"),vec![key.clone(),nonce.clone(),input,header]);
        let sealed=invoke("encrypt",message.clone(),aad.clone());
        assert_eq!(sealed,hex(expected));
        let open=|data,header| {
            let Value::Tuple(pair)=invoke("decrypt",data,header) else {panic!()};
            pair.elements
        };
        assert_eq!(open(sealed.clone(),aad.clone()),vec![Value::Bool(true),message]);
        let failure=vec![Value::Bool(false),b(b"")];
        assert_eq!(open(sealed,b(b"wrong header")),failure);
        let mut changed=hex_decode(expected).unwrap();
        *changed.last_mut().unwrap()^=1;
        assert_eq!(open(b(&changed),aad.clone()),failure);
        assert_eq!(open(b(b""),aad),failure);
    }
}

#[test]
fn ed25519_rfc8032_section_7_1_test_1() {
    let seed = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    let public = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    let sig = hex(concat!(
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
        "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
    ));
    assert_eq!(
        call("__aura_ed25519_public_key", vec![seed.clone()]),
        public
    );
    assert_eq!(call("__aura_ed25519_sign", vec![seed, b(b"")]), sig);
    for (msg, valid) in [("", true), ("changed", false)] {
        assert_eq!(
            call(
                "__aura_ed25519_verify",
                vec![public.clone(), b(msg.as_bytes()), sig.clone()]
            ),
            Value::Bool(valid)
        );
    }
}

#[test]
fn derivation() {
    // RFC 5869 A.1.
    assert_eq!(
        call(
            "hkdf_sha256",
            vec![
                b(&[11; 22]),
                hex("000102030405060708090a0b0c"),
                hex("f0f1f2f3f4f5f6f7f8f9"),
                n(42)
            ]
        ),
        hex("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865")
    );
    // RFC 7914 section 11, first 32 bytes.
    assert_eq!(
        call("pbkdf2_sha256", vec![b(b"passwd"), b(b"salt"), n(1)]),
        hex("55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc")
    );
}

#[test]
fn entropy_and_equality() {
    for count in [0, 32] {
        let Value::Vec(v) = call("secure_bytes", vec![n(count)]) else {
            panic!()
        };
        assert_eq!(v.elements.len(), count as usize);
    }
    for (input, expected) in [("abc", true), ("ab", false), ("xbc", false), ("abd", false)] {
        assert_eq!(
            call("constant_time_eq", vec![b(b"abc"), b(input.as_bytes())]),
            Value::Bool(expected)
        );
    }
}

#[test]
fn argon2id_production_parameters() {
    // Independent check against Python cryptography Argon2id with 19456 KiB,
    // two passes, one lane, a 32-byte result and no secret or associated data.
    assert_eq!(
        call(
            "__aura_argon2id",
            vec![b(b"password"), b(b"1234567890abcdef")]
        ),
        hex("65eeb6d97a29f68d1c93c9e4e20049cacb7a5df8985b1db60c5772d48cc65ac6")
    );
}

#[test]
fn host_rejects_invalid_parameters_even_without_aura_wrappers() {
    for (name, args) in [
        ("__aura_ed25519_sign", vec![b(b""), b(b"hello")]),
        (
            "__aura_aes256_gcm_encrypt",
            vec![b(&[0; 31]), b(&[0; 12]), b(b""), b(b"")],
        ),
        (
            "__aura_chacha20_poly1305_decrypt",
            vec![b(&[0; 32]), b(&[0; 11]), b(b""), b(b"")],
        ),
        ("__aura_argon2id", vec![b(b"password"), b(b"")]),
        ("pbkdf2_sha256", vec![b(b"password"), b(&[0; 16]), n(0)]),
        ("hkdf_sha256", vec![b(b"input"), b(b""), b(b""), n(8161)]),
        ("secure_bytes", vec![n(-1)]),
    ] {
        let host = host_builtin_function(&format!("crypto::{name}")).unwrap();
        assert_eq!(host(args, None).unwrap_err().code, "AU4001", "{name}");
    }
    let random = host_builtin_function("crypto::secure_bytes").unwrap();
    assert_eq!(
        random(vec![n(2_147_483_648)], None).unwrap_err().code,
        "AU4005"
    );
}
