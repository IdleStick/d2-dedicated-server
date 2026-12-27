use realm_bnet::auth::{
    login_proof, password_hash, verify_proof, version_answer, version_challenge, xsha1,
};

/// The known vector and the captured 1.14d logon of libd2 `packages/bnet/src/xsha1.zig` (MIT).
#[test]
fn xsha1_vectors() {
    assert_eq!(
        xsha1(b"1234567890"),
        [
            0xb8, 0xfa, 0xf0, 0x99, 0x3e, 0x52, 0xb4, 0xb5, 0xef, 0xe5, 0x58, 0x0d, 0x5f, 0xfa,
            0x26, 0xe1, 0x4b, 0x3b, 0x63, 0x12,
        ]
    );
    let hash = password_hash(b"SeCrEt");
    assert_eq!(hash, password_hash(b"secret"));
    let proof = login_proof(0xe566_78a5, 0x1234_abcd, &hash);
    assert_eq!(
        proof.0,
        [
            0x40, 0x3e, 0x27, 0x44, 0xef, 0x8b, 0x9c, 0x7d, 0x34, 0x91, 0x12, 0xf6, 0x54, 0x3e,
            0x0b, 0x6c, 0x81, 0xfa, 0xd6, 0xc6,
        ]
    );
    assert!(verify_proof(0xe566_78a5, 0x1234_abcd, &hash, &proof));
    assert!(!verify_proof(0xe566_78a5, 0x1234_abce, &hash, &proof));
    assert_eq!(format!("{proof:?}"), "<redacted>");
}

/// Output of Blizzard's `CheckRevision.dll` under a host without version information, recorded in
/// libd2 `packages/bnet/src/checkrev.zig` (MIT).
#[test]
fn version_check_vectors() {
    let vectors = [
        (
            [0x11, 0x22, 0x33, 0x44],
            "ESIzRA==",
            "Gn4N/dAMHL/2ArqtmYpRoTjBy2M=",
        ),
        (
            [0xde, 0xad, 0xbe, 0xef],
            "3q2+7w==",
            "Bt+bKU5tubd8diRHXEMyjuPO/IU=",
        ),
        ([0xff; 4], "/////w==", "7VN57zb1e9bTJUPqq5SfP0F6a6U="),
        ([0; 4], "AAAAAA==", "C4iHoKEgbKl1ywe3pQKcik9MfOQ="),
    ];
    for (salt, challenge, response) in vectors {
        assert_eq!(version_challenge(salt), challenge);
        let answer = version_answer(salt, "0.0.0.0", false);
        let mut joined = answer.exe_hash.to_le_bytes().to_vec();
        joined.extend_from_slice(answer.exe_info.as_bytes());
        assert_eq!(joined, response.as_bytes());
        assert_eq!(answer.exe_version, 0);
    }
}
