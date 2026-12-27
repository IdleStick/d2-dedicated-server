//! The CD key check as a client meets it. The values are invented.

use std::time::Duration;

use realm_bnet::auth::GAME_VERSION_114D;
use realm_bnet::bncs::{AuthCheckResult, CdKey, LogonResult};
use realm_config::RealmConfig;
use realm_scripted_client::{Client, ScriptError};
use tokio::time::{sleep, timeout};

use super::client::Harness;
use super::store::MemoryStore;
use crate::limits::Limits;

const fn key(product: u32, public: u32) -> CdKey {
    CdKey {
        length: 16,
        product,
        public,
    }
}

const CLASSIC: CdKey = key(0x06, 111);
const EXPANSION: CdKey = key(0x0a, 222);
const OTHER_CLASSIC: CdKey = key(0x07, 333);
const OTHER_EXPANSION: CdKey = key(0x0c, 444);

async fn harness(store: MemoryStore, check: bool) -> Harness {
    let mut config = RealmConfig::default();
    config.realm.check_cd_keys = check;
    Harness::start_with(store, Limits::default(), config).await
}

/// The verdict of the version check for a login with `keys`.
async fn verdict(harness: &Harness, keys: &[CdKey]) -> u32 {
    match Client::connect_with_keys(harness.address, keys).await {
        Ok(_) => AuthCheckResult::Passed.code(),
        Err(ScriptError::VersionRefused(code)) => code,
        Err(error) => panic!("{error}"),
    }
}

#[tokio::test]
async fn keys_that_cannot_be_real_are_refused_only_while_the_check_is_on() {
    use AuthCheckResult as Code;
    let none = key(0, 0);
    let none = CdKey { length: 0, ..none };
    let cases: [(&[CdKey], Code); 10] = [
        (&[], Code::InvalidKey),
        (&[none, none], Code::InvalidKey),
        (&[CLASSIC], Code::InvalidExpansionKey),
        (&[CLASSIC, none], Code::InvalidExpansionKey),
        (
            &[
                CdKey {
                    length: 13,
                    ..CLASSIC
                },
                EXPANSION,
            ],
            Code::InvalidKey,
        ),
        (&[EXPANSION, CLASSIC], Code::WrongProduct),
        (&[CLASSIC, CLASSIC], Code::WrongExpansionProduct),
        (&[key(0x18, 1), EXPANSION], Code::WrongProduct),
        (
            &[
                CLASSIC,
                CdKey {
                    length: 26,
                    ..EXPANSION
                },
            ],
            Code::WrongExpansionProduct,
        ),
        (&[CLASSIC, EXPANSION], Code::Passed),
    ];
    let checking = harness(MemoryStore::default(), true).await;
    let open = harness(MemoryStore::default(), false).await;
    for (keys, expected) in cases {
        assert_eq!(
            verdict(&checking, keys).await,
            expected.code(),
            "{expected:?}"
        );
        assert_eq!(verdict(&open, keys).await, Code::Passed.code());
    }
    checking.stop().await;
    open.stop().await;
}

#[tokio::test]
async fn a_key_is_good_for_one_connection_at_a_time() {
    let harness = harness(MemoryStore::default(), true).await;
    let keys = [CLASSIC, EXPANSION];
    let first = Client::connect_with_keys(harness.address, &keys)
        .await
        .unwrap();
    for (others, expected) in [
        (keys, AuthCheckResult::KeyInUse),
        (
            [OTHER_CLASSIC, EXPANSION],
            AuthCheckResult::ExpansionKeyInUse,
        ),
    ] {
        assert_eq!(verdict(&harness, &others).await, expected.code());
    }
    // The refused login took nothing.
    assert_eq!(
        verdict(&harness, &[OTHER_CLASSIC, OTHER_EXPANSION]).await,
        0
    );
    drop(first);
    timeout(Duration::from_secs(10), async {
        while verdict(&harness, &keys).await != 0 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    harness.stop().await;
}

#[tokio::test]
async fn without_the_check_a_key_is_shared() {
    let harness = harness(MemoryStore::default(), false).await;
    let _first = Client::connect_with_keys(harness.address, &[CLASSIC, EXPANSION])
        .await
        .unwrap();
    assert_eq!(verdict(&harness, &[CLASSIC, EXPANSION]).await, 0);
    harness.stop().await;
}

#[tokio::test]
async fn a_banned_key_is_refused_even_with_the_check_off() {
    let store = MemoryStore::default();
    let harness = harness(store.clone(), false).await;
    let keys = [CLASSIC, EXPANSION];
    let mut client = Client::connect_with_keys(harness.address, &keys)
        .await
        .unwrap();
    assert_eq!(client.create_account("Ivy", "pw").await.unwrap(), 0);
    assert!(store.used_keys().is_empty(), "noted before the password");
    assert_eq!(client.log_on("Ivy", "pw").await.unwrap(), LogonResult::Ok);
    let used = store.used_keys();
    assert_eq!(used.len(), 2);

    store.ban(|bans| bans.cd_keys.push(used[1]));
    assert_eq!(
        verdict(&harness, &keys).await,
        AuthCheckResult::ExpansionKeyDisabled.code()
    );
    store.ban(|bans| bans.cd_keys.push(used[0]));
    assert_eq!(
        verdict(&harness, &keys).await,
        AuthCheckResult::KeyDisabled.code()
    );
    // A wrong version is told apart before any key.
    let (mut old, salt) = Client::challenged(None, harness.address).await.unwrap();
    assert_eq!(
        old.answer(salt, "1.14.2.70").await.unwrap(),
        AuthCheckResult::WrongVersion.code()
    );
    assert_eq!(
        old.answer(salt, GAME_VERSION_114D).await.unwrap(),
        AuthCheckResult::Passed.code()
    );
    harness.stop().await;
}
