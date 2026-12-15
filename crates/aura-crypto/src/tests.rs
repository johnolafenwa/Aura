use super::*;

// RFC 9106 section 5.3 uses a secret and associated data. These are
// vector inputs only. The public function fixes its own cost parameters.
#[test]
fn argon2id_rfc9106() {
    let mut params = argon2::ParamsBuilder::new();
    params
        .m_cost(32)
        .t_cost(3)
        .p_cost(4)
        .data(argon2::AssociatedData::new(&[4; 12]).unwrap());
    let algorithm = argon2::Argon2::new_with_secret(
        &[3; 8],
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        params.build().unwrap(),
    )
    .unwrap();
    let output = derive_password(algorithm, &[1; 32], &[2; 16]).unwrap();
    assert_eq!(
        output
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659"
    );
}
