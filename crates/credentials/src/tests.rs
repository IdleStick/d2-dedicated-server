use tempfile::TempDir;

use super::*;

const HASH: [u8; HASH_LEN] = [7; HASH_LEN];

fn key_in(folder: &TempDir, name: &str) -> CredentialKey {
    CredentialKey::create(&folder.path().join(name)).unwrap()
}

#[test]
fn a_sealed_hash_opens_only_with_its_key_and_account() {
    let folder = TempDir::new().unwrap();
    let key = key_in(&folder, "key");
    let account = AccountId::new();
    let sealed = key.seal(account, &HASH).unwrap();
    assert_eq!(*key.open(account, SCHEME, &sealed).unwrap(), HASH);
    assert!(!sealed.windows(HASH_LEN).any(|window| window == HASH));
    assert_ne!(key.seal(account, &HASH).unwrap(), sealed, "nonce reused");

    let refused = |result: Result<_, CredentialError>| {
        assert!(matches!(result, Err(CredentialError::Rejected)));
    };
    refused(key.open(AccountId::new(), SCHEME, &sealed));
    refused(key_in(&folder, "other").open(account, SCHEME, &sealed));
    for index in 0..sealed.len() {
        let mut damaged = sealed.clone();
        damaged[index] ^= 1;
        refused(key.open(account, SCHEME, &damaged));
    }
    refused(key.open(account, SCHEME, &sealed[..SEALED_LEN - 1]));
    refused(key.open(account, SCHEME, &[]));
    assert!(matches!(
        key.open(account, "plain", &sealed),
        Err(CredentialError::UnknownScheme(_))
    ));
}

#[test]
fn a_key_file_is_created_once_and_read_back() {
    let folder = TempDir::new().unwrap();
    let path = folder.path().join("state/credential.key");
    let account = AccountId::new();
    let sealed = CredentialKey::load_or_create(&path)
        .unwrap()
        .seal(account, &HASH)
        .unwrap();

    assert!(matches!(
        CredentialKey::create(&path),
        Err(CredentialError::KeyExists(_))
    ));
    for key in [
        CredentialKey::load(&path),
        CredentialKey::load_or_create(&path),
    ] {
        assert_eq!(*key.unwrap().open(account, SCHEME, &sealed).unwrap(), HASH);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    for wrong in [KEY_LEN - 1, KEY_LEN + 1] {
        fs::write(&path, vec![0; wrong]).unwrap();
        assert!(matches!(
            CredentialKey::load_or_create(&path),
            Err(CredentialError::KeyLength(_))
        ));
    }
    assert!(matches!(
        CredentialKey::load(&folder.path().join("absent")),
        Err(CredentialError::Read { .. })
    ));
}

#[test]
fn a_digest_depends_on_the_key_and_the_purpose_and_does_not_hold_its_data() {
    let folder = TempDir::new().unwrap();
    let key = key_in(&folder, "key");
    let data = [7; 8];
    let digest = key.digest("cd-key", &data);
    assert_eq!(digest, key.digest("cd-key", &data));
    assert!(!digest.windows(data.len()).any(|window| window == data));
    assert_ne!(digest, key.digest("other", &data));
    assert_ne!(digest, key.digest("cd-key", &[8; 8]));
    assert_ne!(digest, key_in(&folder, "second").digest("cd-key", &data));
}
