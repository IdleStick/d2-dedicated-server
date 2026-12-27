use std::sync::atomic::Ordering;

use realm_bnet::bncs;
use realm_bnet::bncs::{ChatEvent, ChatEventId, ClientMessage, LogonResult, ServerMessage};
use realm_bnet::bnftp::{ReplyHeader, Request, VERSION_1};
use realm_bnet::mcp::{self, CharCreateResult, CharDeleteResult, CharLogonResult};
use realm_bnet::statstring::{FLAG_EXPANSION, FLAG_LADDER};
use realm_config::RealmConfig;
use realm_domain::Edition;
use realm_persistence::{
    AccountRepository, CharacterRepository, CharacterSaveRepository, PlayerEventKind,
};
use tokio::io::AsyncReadExt;

use realm_scripted_client::{Client, Wire};

use super::client::{ARCHIVE, HASH, Harness, TOKEN};
use super::store::MemoryStore;
use crate::Store;
use crate::limits::Limits;

async fn harness() -> Harness {
    Harness::start(MemoryStore::default(), Limits::default()).await
}

/// Login to joined game, then deletion.
async fn whole_path<S: Store>(store: S, account: &str, character: &str) {
    let harness = Harness::start(store, Limits::default()).await;
    let mut client = Client::connect(harness.address).await.unwrap();
    assert_eq!(client.create_account(account, "Hunter2").await.unwrap(), 0);
    assert_eq!(client.create_account(account, "other").await.unwrap(), 4);
    // Passwords are case-insensitive, names too.
    let result = client
        .log_on(&account.to_uppercase(), "HUNTER2")
        .await
        .unwrap();
    assert_eq!(result, LogonResult::Ok);

    client.send(ClientMessage::QueryRealms2).await.unwrap();
    let ServerMessage::Realms(realms) = client.receive().await.unwrap() else {
        panic!("no realms");
    };
    assert_eq!(realms[0].name, "Sanctuary");
    let ticket = client.realm_ticket().await.unwrap();
    assert_eq!(ticket.address, [127, 0, 0, 1]);
    assert_eq!(ticket.port, harness.address.port());
    let (mut realm, status) = client.start_realm(&ticket).await.unwrap();
    assert_eq!(status, 0);

    let create = |name: &str| mcp::ClientMessage::CharCreate {
        class: 4,
        flags: FLAG_EXPANSION | FLAG_LADDER,
        name: name.to_owned(),
    };
    let created = |result| mcp::ServerMessage::CharCreate(result);
    assert_eq!(
        realm.mcp(create("1bad")).await.unwrap(),
        created(CharCreateResult::Invalid)
    );
    assert_eq!(
        realm.mcp(create(character)).await.unwrap(),
        created(CharCreateResult::Ok)
    );
    assert_eq!(
        realm.mcp(create(&character.to_uppercase())).await.unwrap(),
        created(CharCreateResult::NameExists)
    );

    let reply = realm
        .mcp(mcp::ClientMessage::CharList2 { count: 8 })
        .await
        .unwrap();
    let mcp::ServerMessage::CharList2 { list, characters } = reply else {
        panic!("{reply:?}");
    };
    assert_eq!((list.max_allowed, list.total), (18, 1));
    let entry = &characters[0].1;
    assert_eq!(entry.name, character);
    assert_eq!(entry.statstring.len(), 33);
    assert_eq!(entry.statstring[13], 4 + 1, "class");
    assert_eq!(entry.statstring[25], 1, "level");
    let reply = realm
        .mcp(mcp::ClientMessage::CharList { count: 8 })
        .await
        .unwrap();
    assert!(matches!(reply, mcp::ServerMessage::CharList { .. }));

    let logon = mcp::ClientMessage::CharLogon {
        name: character.to_owned(),
    };
    assert_eq!(
        realm.mcp(logon).await.unwrap(),
        mcp::ServerMessage::CharLogon(CharLogonResult::Ok)
    );
    let reply = realm
        .mcp(mcp::ClientMessage::CreateGame {
            request_id: 2,
            flags: 0,
            unknown: 1,
            level_difference: 0xff,
            max_players: 8,
            name: "Cows".to_owned(),
            password: String::new(),
            description: "moo".to_owned(),
        })
        .await
        .unwrap();
    assert!(
        matches!(reply, mcp::ServerMessage::CreateGame { request_id: 2, token, result } if token.0 != 0 && result.code() == 0),
        "{reply:?}"
    );
    {
        let games = harness.control.games.lock().unwrap();
        assert_eq!(games[0].name, "Cows");
        assert_eq!(games[0].level_difference, None);
    }

    let reply = realm
        .mcp(mcp::ClientMessage::GameList {
            request_id: 3,
            filter: 0,
            search: String::new(),
        })
        .await
        .unwrap();
    assert!(matches!(&reply, mcp::ServerMessage::GameList(entry) if entry.name == "Cows"));
    assert_eq!(
        realm.mcp_reply().await.unwrap(),
        mcp::ServerMessage::GameList(mcp::GameListEntry::end(3))
    );

    let join = |password: &str| mcp::ClientMessage::JoinGame {
        request_id: 4,
        name: "cows".to_owned(),
        password: password.to_owned(),
    };
    let reply = realm.mcp(join("wrong")).await.unwrap();
    assert!(
        matches!(reply, mcp::ServerMessage::JoinGame { address: [0, 0, 0, 0], result, .. } if result.code() == 0x29),
        "{reply:?}"
    );
    let reply = realm.mcp(join("secret")).await.unwrap();
    let mcp::ServerMessage::JoinGame {
        token,
        game_hash,
        address,
        result,
        ..
    } = reply
    else {
        panic!("{reply:?}");
    };
    assert_eq!((token.0, game_hash.0, result.code()), (TOKEN, HASH, 0));
    assert_eq!(address, [127, 0, 0, 1]);

    // `/players`, typed in the game. A granted one is answered by the game alone, so the first
    // answer to arrive is that of the first refusal.
    let answers = [
        ("/PLAYERS 8", None),
        ("/players", Some("Use /players <1-8>.")),
        ("/players 2", Some("You are not in a game.")),
        ("/players 9", Some("That is not a valid command.")),
    ];
    for (line, answer) in answers {
        let text = line.to_owned();
        client
            .send(ClientMessage::ChatCommand { text })
            .await
            .unwrap();
        if let Some(answer) = answer {
            expect(&mut client, ChatEventId::Error, "", answer.as_bytes()).await;
        }
    }
    let asked: Vec<_> = harness
        .control
        .players
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.players)
        .collect();
    assert_eq!(asked, [Some(8), None, Some(2), Some(9)]);

    let reply = realm
        .mcp(mcp::ClientMessage::CharDelete {
            request_id: 5,
            name: character.to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(
        reply,
        mcp::ServerMessage::CharDelete {
            request_id: 5,
            result: CharDeleteResult::Ok
        }
    );
    harness.stop().await;
}

#[tokio::test]
async fn login_to_joined_game() {
    let store = MemoryStore::default();
    whole_path(store.clone(), "Alice", "Sorsha").await;

    let alice = store.find_account("alice").await.unwrap().unwrap().id;
    let history = store.history();
    assert!(
        history
            .iter()
            .all(|event| event.account_id == Some(alice) && event.address.is_loopback())
    );
    let told: Vec<_> = history
        .iter()
        .map(|event| {
            (
                event.kind,
                event.character_name.as_deref(),
                event.game_name.as_deref(),
            )
        })
        .collect();
    use PlayerEventKind as Kind;
    let hero = Some("Sorsha");
    assert_eq!(
        told,
        [
            (Kind::AccountCreated, None, None),
            (Kind::Login, None, None),
            (Kind::CharacterCreated, hero, None),
            (Kind::GameCreated, hero, Some("Cows")),
            (Kind::GameJoined, hero, Some("cows")),
            (Kind::CharacterDeleted, hero, None),
            (Kind::Logout, None, None),
        ]
    );
}

#[tokio::test]
#[ignore = "needs PostgreSQL in DATABASE_URL"]
async fn login_to_joined_game_on_postgres() {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL");
    let store = realm_persistence::PgStore::connect_lazy(&url, 4).unwrap();
    store.migrate().await.unwrap();
    // Fresh names, so that the test can run again on the same database.
    let id = uuid::Uuid::new_v4();
    let suffix: String = id.as_bytes()[..8]
        .iter()
        .map(|byte| char::from(b'a' + byte % 26))
        .collect();
    whole_path(store, &format!("T{suffix}"), &format!("C{suffix}")).await;
}

#[tokio::test]
async fn wrong_passwords_are_refused_and_then_blocked() {
    let limits = Limits {
        failed_logins_per_ip: 2,
        ..Limits::default()
    };
    let store = MemoryStore::default();
    let harness = Harness::start(store.clone(), limits).await;
    let mut client = Client::connect(harness.address).await.unwrap();
    assert_eq!(client.create_account("Bob", "right").await.unwrap(), 0);
    assert_eq!(
        client.log_on("Nobody", "right").await.unwrap(),
        LogonResult::NoSuchAccount
    );
    assert_eq!(
        client.log_on("Bob", "wrong").await.unwrap(),
        LogonResult::WrongPassword
    );
    assert_eq!(
        client.log_on("Bob", "right").await.unwrap(),
        LogonResult::ClosedWithReason
    );
    harness.stop().await;

    // The unknown name is kept nowhere, and what the limit turned away is not recorded.
    let bob = store.find_account("bob").await.unwrap().unwrap().id;
    let told: Vec<_> = store
        .history()
        .into_iter()
        .map(|event| (event.kind, event.account_id, event.character_name))
        .collect();
    assert_eq!(
        told,
        [
            (PlayerEventKind::AccountCreated, Some(bob), None),
            (PlayerEventKind::LoginRefused, None, None),
            (PlayerEventKind::LoginRefused, Some(bob), None),
        ]
    );
}

#[tokio::test]
async fn a_realm_ticket_works_once_and_one_login_holds_an_account() {
    let harness = harness().await;
    let mut first = Client::connect(harness.address).await.unwrap();
    assert_eq!(first.create_account("Carol", "pw").await.unwrap(), 0);
    assert_eq!(first.log_on("Carol", "pw").await.unwrap(), LogonResult::Ok);
    let ticket = first.realm_ticket().await.unwrap();
    let (mut realm, status) = first.start_realm(&ticket).await.unwrap();
    assert_eq!(status, 0);
    let (mut replayed, status) = first.start_realm(&ticket).await.unwrap();
    assert_ne!(status, 0);
    replayed.closed().await.unwrap();

    let mut second = Client::connect(harness.address).await.unwrap();
    assert_eq!(second.log_on("Carol", "pw").await.unwrap(), LogonResult::Ok);
    first.wire.closed().await.unwrap();
    realm.closed().await.unwrap();
    harness.stop().await;
}

#[tokio::test]
async fn broken_packets_close_only_their_connection() {
    let harness = harness().await;
    let oversized = [1, 0xff, 0x50, 0xff, 0xff];
    let short_length = [1, 0xff, 0x00, 1, 0];
    let truncated_body = [1, 0xff, 0x50, 5, 0, 0];
    let mcp_oversized = [1, 0x00, 0x40, 0x01];
    let unknown_selector = [9, 9];
    for bytes in [
        &oversized[..],
        &short_length,
        &truncated_body,
        &mcp_oversized,
        &unknown_selector,
    ] {
        Wire::open(harness.address, bytes)
            .await
            .unwrap()
            .closed()
            .await
            .unwrap();
    }
    // Half a packet and gone.
    drop(
        Wire::open(harness.address, &[1, 0xff, 0x50, 40, 0, 1])
            .await
            .unwrap(),
    );
    Client::connect(harness.address).await.unwrap();
    harness.stop().await;
}

#[tokio::test]
async fn a_wrong_version_answer_cannot_log_in() {
    let harness = harness().await;
    let (mut client, salt) = Client::challenged(None, harness.address).await.unwrap();
    assert_eq!(client.answer(salt, "1.14.2.70").await.unwrap(), 0x101);
    // Without a passed check, an account request ends the connection.
    client
        .send(ClientMessage::CreateAccount2 {
            password_hash: realm_bnet::Secret([0; 20]),
            username: "Eve".to_owned(),
        })
        .await
        .unwrap();
    client.wire.closed().await.unwrap();
    harness.stop().await;
}

#[tokio::test]
async fn a_wrong_version_answer_is_let_in_when_the_check_is_off() {
    let mut config = RealmConfig::default();
    config.realm.check_game_version = false;
    let harness = Harness::start_with(MemoryStore::default(), Limits::default(), config).await;
    let (mut client, salt) = Client::challenged(None, harness.address).await.unwrap();
    assert_eq!(client.answer(salt, "1.14.2.70").await.unwrap(), 0);
    assert_eq!(client.create_account("Eve", "pw").await.unwrap(), 0);
    harness.stop().await;
}

#[tokio::test]
async fn connections_per_address_are_bounded() {
    let limits = Limits {
        connections_per_ip: 1,
        ..Limits::default()
    };
    let harness = Harness::start(MemoryStore::default(), limits).await;
    let _first = Client::connect(harness.address).await.unwrap();
    Wire::open(harness.address, &[1])
        .await
        .unwrap()
        .closed()
        .await
        .unwrap();
    harness.stop().await;
}

fn chat_event(message: ServerMessage) -> ChatEvent {
    match message {
        ServerMessage::ChatEvent(event) => event,
        other => panic!("{other:?}"),
    }
}

async fn expect(client: &mut Client, id: ChatEventId, username: &str, text: &[u8]) {
    let event = chat_event(client.receive().await.unwrap());
    assert_eq!(
        (event.event, event.username.as_str()),
        (id, username),
        "{event:?}"
    );
    if !text.is_empty() {
        assert_eq!(event.text, text);
    }
}

async fn enter_lobby(harness: &Harness, account: &str) -> Client {
    let mut client = Client::connect(harness.address).await.unwrap();
    assert_eq!(client.create_account(account, "pw").await.unwrap(), 0);
    assert_eq!(client.log_on(account, "pw").await.unwrap(), LogonResult::Ok);
    client
        .send(ClientMessage::EnterChat {
            username: String::new(),
            statstring: Vec::new(),
        })
        .await
        .unwrap();
    assert!(matches!(
        client.receive().await.unwrap(),
        ServerMessage::EnterChat { .. }
    ));
    client
        .send(ClientMessage::JoinChannel {
            flags: 5,
            channel: "Diablo II".to_owned(),
        })
        .await
        .unwrap();
    expect(
        &mut client,
        ChatEventId::Channel,
        "",
        b"Lord of Destruction",
    )
    .await;
    client
}

#[tokio::test]
async fn chat_between_two_clients() {
    let harness = harness().await;
    let mut dan = enter_lobby(&harness, "Dan").await;
    expect(&mut dan, ChatEventId::ShowUser, "Dan", b"").await;
    let mut erin = enter_lobby(&harness, "Erin").await;
    let mut seen = [
        chat_event(erin.receive().await.unwrap()).username,
        chat_event(erin.receive().await.unwrap()).username,
    ];
    seen.sort();
    assert_eq!(seen, ["Dan", "Erin"]);
    expect(&mut dan, ChatEventId::Join, "Erin", b"PX2D").await;

    let say = |text: &str| ClientMessage::ChatCommand {
        text: text.to_owned(),
    };
    dan.send(say("hello")).await.unwrap();
    expect(&mut erin, ChatEventId::Talk, "Dan", b"hello").await;
    erin.send(say("/w dan psst")).await.unwrap();
    expect(&mut dan, ChatEventId::Whisper, "Erin", b"psst").await;
    expect(&mut erin, ChatEventId::WhisperSent, "Dan", b"psst").await;
    erin.send(say("/me waves")).await.unwrap();
    expect(&mut dan, ChatEventId::Emote, "Erin", b"waves").await;
    expect(&mut erin, ChatEventId::Emote, "Erin", b"waves").await;
    dan.send(ClientMessage::LeaveChat).await.unwrap();
    expect(&mut erin, ChatEventId::Leave, "Dan", b"").await;
    harness.stop().await;
}

#[tokio::test]
async fn only_the_listed_files_are_served() {
    let harness = harness().await;
    let fetch = async |name: &str| {
        let request = Request {
            version: VERSION_1,
            platform: bncs::PLATFORM_IX86,
            product: bncs::PRODUCT_D2XP,
            banner_id: 0,
            banner_extension: 0,
            start_position: 0,
            file_time: 0,
            file_name: name.to_owned(),
        };
        let mut wire = Wire::open(harness.address, &[2]).await.unwrap();
        wire.write(&request.encode().unwrap()).await.unwrap();
        let mut reply = Vec::new();
        let _ = wire.stream.read_to_end(&mut reply).await;
        reply
    };
    let reply = fetch("checkrevision.mpq").await;
    let (header, used) = ReplyHeader::decode(&reply).unwrap().unwrap();
    assert_eq!(header.file_size as usize, ARCHIVE.len());
    assert_eq!(&reply[used..], ARCHIVE);
    // The realm's own terms of use, in the client's UTF-16 with a byte order mark.
    let reply = fetch("tos-unicode_USA.txt").await;
    let (header, used) = ReplyHeader::decode(&reply).unwrap().unwrap();
    assert_eq!(header.file_size as usize, reply.len() - used);
    assert_eq!(&reply[used..used + 2], [0xff, 0xfe]);
    assert_eq!((reply.len() - used) % 2, 0);
    for name in ["../credential.key", "credential.key", "missing"] {
        assert!(fetch(name).await.is_empty(), "{name}");
    }
    harness.stop().await;
}

/// An account that is logged on to the lobby and to the realm.
async fn on_realm(harness: &Harness, account: &str) -> (Client, Wire) {
    let mut client = Client::connect(harness.address).await.unwrap();
    assert_eq!(client.create_account(account, "pw").await.unwrap(), 0);
    assert_eq!(client.log_on(account, "pw").await.unwrap(), LogonResult::Ok);
    let ticket = client.realm_ticket().await.unwrap();
    let (realm, status) = client.start_realm(&ticket).await.unwrap();
    assert_eq!(status, 0);
    (client, realm)
}

#[tokio::test]
async fn a_kick_closes_both_connections_of_a_login() {
    let harness = harness().await;
    let (mut client, mut realm) = on_realm(&harness, "Frank").await;
    harness.control.kick.store(true, Ordering::Relaxed);
    client.wire.closed().await.unwrap();
    realm.closed().await.unwrap();
    let reported = harness.control.connected.lock().unwrap().clone();
    assert_eq!(reported.len(), 1);
    assert!(reported[0].address.is_loopback());
    harness.stop().await;
}

#[tokio::test]
async fn banned_addresses_accounts_and_characters_are_refused() {
    let store = MemoryStore::default();
    let harness = Harness::start(store.clone(), Limits::default()).await;
    let (_client, mut realm) = on_realm(&harness, "Gina").await;
    let create = mcp::ClientMessage::CharCreate {
        class: 1,
        flags: FLAG_EXPANSION,
        name: "Ginasorc".to_owned(),
    };
    assert_eq!(
        realm.mcp(create).await.unwrap(),
        mcp::ServerMessage::CharCreate(CharCreateResult::Ok)
    );
    let account = store.find_account("gina").await.unwrap().unwrap().id;
    let character = store.list_characters(account).await.unwrap()[0].id;

    store.ban(|bans| bans.characters.push(character));
    let logon = mcp::ClientMessage::CharLogon {
        name: "Ginasorc".to_owned(),
    };
    assert_eq!(
        realm.mcp(logon).await.unwrap(),
        mcp::ServerMessage::CharLogon(CharLogonResult::NotFound)
    );

    store.ban(|bans| bans.accounts.push(account));
    let mut again = Client::connect(harness.address).await.unwrap();
    assert_eq!(
        again.log_on("Gina", "pw").await.unwrap(),
        LogonResult::ClosedWithReason
    );

    store.ban(|bans| bans.addresses.push(harness.address.ip()));
    Wire::open(harness.address, &[1])
        .await
        .unwrap()
        .closed()
        .await
        .unwrap();
    harness.stop().await;
}

#[tokio::test]
async fn a_password_change_needs_the_old_password() {
    let harness = harness().await;
    let mut client = Client::connect(harness.address).await.unwrap();
    assert_eq!(client.create_account("Hal", "old").await.unwrap(), 0);
    assert_eq!(
        client.change_password("Hal", "wrong", "new").await.unwrap(),
        0
    );
    assert_eq!(
        client.change_password("Hal", "old", "new").await.unwrap(),
        1
    );
    assert_eq!(
        client.log_on("Hal", "old").await.unwrap(),
        LogonResult::WrongPassword
    );
    assert_eq!(client.log_on("Hal", "new").await.unwrap(), LogonResult::Ok);
    harness.stop().await;
}

#[tokio::test]
async fn password_changes_and_refusals_of_closed_accounts_are_recorded() {
    let store = MemoryStore::default();
    let harness = Harness::start(store.clone(), Limits::default()).await;
    let mut client = Client::connect(harness.address).await.unwrap();
    assert_eq!(client.create_account("Kim", "old").await.unwrap(), 0);
    assert_eq!(
        client.change_password("Kim", "wrong", "new").await.unwrap(),
        0
    );
    assert_eq!(
        client.change_password("Kim", "old", "new").await.unwrap(),
        1
    );
    let kim = store.find_account("kim").await.unwrap().unwrap().id;
    store.ban(|bans| bans.accounts.push(kim));
    assert_eq!(
        client.change_password("Kim", "new", "newer").await.unwrap(),
        0
    );
    assert_eq!(
        client.log_on("Kim", "new").await.unwrap(),
        LogonResult::ClosedWithReason
    );
    harness.stop().await;

    let told: Vec<_> = store
        .history()
        .into_iter()
        .map(|event| (event.kind, event.account_id))
        .collect();
    use PlayerEventKind as Kind;
    let kinds = [
        Kind::AccountCreated,
        Kind::PasswordChangeRefused,
        Kind::PasswordChanged,
        Kind::PasswordChangeRefused,
        Kind::LoginRefused,
    ];
    assert_eq!(told, kinds.map(|kind| (kind, Some(kim))));
}

#[tokio::test]
async fn only_an_own_classic_character_converts_to_expansion() {
    let store = MemoryStore::default();
    let harness = Harness::start(store.clone(), Limits::default()).await;
    let (_client, mut realm) = on_realm(&harness, "Ivy").await;
    let create = mcp::ClientMessage::CharCreate {
        class: 1,
        flags: 0,
        name: "Ivysorc".to_owned(),
    };
    assert_eq!(
        realm.mcp(create).await.unwrap(),
        mcp::ServerMessage::CharCreate(CharCreateResult::Ok)
    );
    let upgrade = || mcp::ClientMessage::CharUpgrade {
        name: "ivysorc".to_owned(),
    };
    let (_other, mut stranger) = on_realm(&harness, "Jack").await;
    let reply = stranger.mcp(upgrade()).await.unwrap();
    assert!(
        matches!(reply, mcp::ServerMessage::CharUpgrade(result) if result.code() != 0),
        "{reply:?}"
    );
    let done = mcp::ServerMessage::CharUpgrade(mcp::CharUpgradeResult::Ok);
    assert_eq!(realm.mcp(upgrade()).await.unwrap(), done);

    let account = store.find_account("ivy").await.unwrap().unwrap().id;
    let character = store.list_characters(account).await.unwrap().remove(0);
    assert_eq!(character.modes.edition, Edition::Expansion);
    let save = store.latest_save(character.id).await.unwrap().unwrap().save;
    assert!(realm_save::inspect(&save.bytes).unwrap().status.expansion());
    // There is nothing left to convert.
    assert_ne!(realm.mcp(upgrade()).await.unwrap(), done);
    harness.stop().await;
}

#[tokio::test]
async fn games_per_address_are_bounded() {
    let limits = Limits {
        game_creations_per_ip: 1,
        ..Limits::default()
    };
    let harness = Harness::start(MemoryStore::default(), limits).await;
    let (_client, mut realm) = on_realm(&harness, "Lena").await;
    let character = mcp::ClientMessage::CharCreate {
        class: 1,
        flags: FLAG_EXPANSION,
        name: "Lenasorc".to_owned(),
    };
    realm.mcp(character).await.unwrap();
    let game = |name: &str| mcp::ClientMessage::CreateGame {
        request_id: 2,
        flags: 0,
        unknown: 1,
        level_difference: 0xff,
        max_players: 8,
        name: name.to_owned(),
        password: String::new(),
        description: String::new(),
    };
    for (name, expected) in [
        ("one", 0),
        ("two", mcp::CreateGameResult::ServersDown.code()),
    ] {
        let reply = realm.mcp(game(name)).await.unwrap();
        assert!(
            matches!(reply, mcp::ServerMessage::CreateGame { result, .. } if result.code() == expected),
            "{reply:?}"
        );
    }
    assert_eq!(harness.control.games.lock().unwrap().len(), 1);
    harness.stop().await;
}

#[tokio::test]
async fn a_chat_flood_is_dropped_and_its_sender_told_once() {
    // The join of the lobby takes one, two lines pass, and nothing refills during the test.
    let limits = Limits {
        chat_burst: 3,
        chat_refill: std::time::Duration::from_secs(60),
        ..Limits::default()
    };
    let harness = Harness::start(MemoryStore::default(), limits).await;
    let mut mia = enter_lobby(&harness, "Mia").await;
    expect(&mut mia, ChatEventId::ShowUser, "Mia", b"").await;
    let mut noa = enter_lobby(&harness, "Noa").await;
    noa.receive().await.unwrap();
    noa.receive().await.unwrap();
    expect(&mut mia, ChatEventId::Join, "Noa", b"").await;

    for text in ["one", "two", "three", "/w Noa four"] {
        let text = text.to_owned();
        mia.send(ClientMessage::ChatCommand { text }).await.unwrap();
    }
    // Not a chat command: it marks the end of the flood for both.
    mia.send(ClientMessage::EnterChat {
        username: String::new(),
        statstring: Vec::new(),
    })
    .await
    .unwrap();
    expect(&mut noa, ChatEventId::Talk, "Mia", b"one").await;
    expect(&mut noa, ChatEventId::Talk, "Mia", b"two").await;
    expect(&mut noa, ChatEventId::Leave, "Mia", b"").await;
    expect(&mut mia, ChatEventId::Error, "", b"").await;
    assert!(matches!(
        mia.receive().await.unwrap(),
        ServerMessage::EnterChat { .. }
    ));
    harness.stop().await;
}

#[tokio::test]
async fn a_connection_that_does_not_pass_the_version_check_is_dropped() {
    let limits = Limits {
        version_deadline: std::time::Duration::from_millis(500),
        ..Limits::default()
    };
    let harness = Harness::start(MemoryStore::default(), limits).await;
    let mut verified = Client::connect(harness.address).await.unwrap();
    let (mut silent, _) = Client::challenged(None, harness.address).await.unwrap();
    silent.wire.closed().await.unwrap();
    // The one that passed is older and still there.
    assert_eq!(verified.create_account("Oda", "pw").await.unwrap(), 0);
    harness.stop().await;
}
