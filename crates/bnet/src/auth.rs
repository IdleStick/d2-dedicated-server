//! Password hashing, login proofs and the 1.14d version check.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha1::{Digest, Sha1};

use crate::Secret;

pub type Hash = Secret<[u8; 20]>;

/// The password the client sends with `SID_LOGONREALMEX` (`MainMenus::ConnectToRealm`).
pub const REALM_PASSWORD: &[u8] = b"password";
/// File version of the 1.14d `Game.exe`, as the version check hashes it.
pub const GAME_VERSION_114D: &str = "1.14.3.71";
/// Archive name that selects the current version check.
pub const CHECK_REVISION_ARCHIVE: &str = "CheckRevision.mpq";

/// Battle.net's X-SHA-1, as `Bnclient::_net_sid::XSHA1` computes it. It is not SHA-1: blocks are
/// zero padded with no length, words are little-endian, and the message schedule expands to
/// `1 << (x & 31)`. It is weak; a stored hash is password equivalent.
pub fn xsha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    for chunk in data.chunks(64) {
        let mut block = [0u8; 64];
        block[..chunk.len()].copy_from_slice(chunk);
        let mut w = [0u32; 80];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        for i in 16..80 {
            w[i] = 1u32.rotate_left(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => ((!b & d) | (c & b), 0x5a82_7999),
                1 => (d ^ c ^ b, 0x6ed9_eba1),
                2 => (((c | b) & d) | (c & b), 0x8f1b_bcdc),
                _ => (d ^ c ^ b, 0xca62_c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(word)
                .wrapping_add(e)
                .wrapping_add(k);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (total, value) in state.iter_mut().zip([a, b, c, d, e]) {
            *total = total.wrapping_add(value);
        }
    }
    let mut out = [0; 20];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *bytes = word.to_le_bytes();
    }
    out
}

/// The account password hash: what `SID_CREATEACCOUNT2` carries and the realm stores. The client
/// lowercases first, so passwords are case-insensitive.
pub fn password_hash(password: &[u8]) -> Hash {
    Secret(xsha1(&password.to_ascii_lowercase()))
}

/// The proof of a password hash for one connection:
/// `xsha1(client_token, server_token, hash)`.
pub fn login_proof(client_token: u32, server_token: u32, hash: &Hash) -> Hash {
    let mut data = [0u8; 28];
    data[..4].copy_from_slice(&client_token.to_le_bytes());
    data[4..8].copy_from_slice(&server_token.to_le_bytes());
    data[8..].copy_from_slice(&hash.0);
    Secret(xsha1(&data))
}

/// Whether `proof` proves `hash`, in time independent of where they differ.
pub fn verify_proof(client_token: u32, server_token: u32, hash: &Hash, proof: &Hash) -> bool {
    constant_time_eq(&login_proof(client_token, server_token, hash).0, &proof.0)
}

/// Equality in time independent of where equal-length inputs differ, for secrets.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let difference = a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(difference) == 0
}

/// The challenge string of `SID_AUTH_INFO` for `CheckRevision.mpq`. Exactly four bytes: from six
/// up, a non-zero sixth byte makes the client's library show a legal disclaimer.
pub fn version_challenge(salt: [u8; 4]) -> String {
    STANDARD.encode(salt)
}

/// The `SID_AUTH_CHECK` fields a genuine client answers the challenge with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionAnswer {
    pub exe_version: u32,
    pub exe_hash: u32,
    pub exe_info: String,
}

/// `base64(sha1(salt ":" version ":" flag))`, `flag` being one byte that says whether the
/// executable's signature verified. The first four characters travel as the executable hash and
/// the rest as the executable information. The version field carries the library's dialog result,
/// which is 0 because no dialog is shown.
pub fn version_answer(salt: [u8; 4], version: &str, signature_ok: bool) -> VersionAnswer {
    let digest = Sha1::new()
        .chain_update(salt)
        .chain_update(b":")
        .chain_update(version.as_bytes())
        .chain_update(b":")
        .chain_update([u8::from(signature_ok)])
        .finalize();
    let mut exe_info = STANDARD.encode(digest);
    let tail = exe_info.split_off(4);
    let mut head = [0; 4];
    head.copy_from_slice(exe_info.as_bytes());
    VersionAnswer {
        exe_version: 0,
        exe_hash: u32::from_le_bytes(head),
        exe_info: tail,
    }
}
