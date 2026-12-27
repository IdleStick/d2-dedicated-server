//! The admin API over real loopback HTTP. Tests that need PostgreSQL are ignored by default: run
//! them with `python tools/live_tests.py -p control`.

use std::fs;
use std::sync::Arc;

use realm_config::{ConfigSource, RealmConfig, WorkerConfig};
use realm_internal_api::{Connected, Refusal, SyncConnections, SyncRole};
use realm_persistence::{
    BanTarget, CdKeyDigest, CdKeyRepository, NewBan, NewPlayerEvent, PgStore, PlayerEventKind,
    PlayerHistoryRepository,
};
use realm_service::{AppContext, Program, PublicPort, Request, bind_public};
use reqwest::{Method, Response, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_util::sync::CancellationToken;

use super::{ACTOR, Admin, router};
use crate::control::Control;
use crate::tests::{Realm, TOKEN, redeem, serve};
use crate::update::Updater;

const CONFIG: &str = "# The owner's notes.\n[realm]\n# Shown to players.\nname = \"Home\" # mine\n\n\
                      [admin]\nui_dir = \"ui\"\n";

struct Pages {
    url: String,
    folder: TempDir,
    context: AppContext,
    admin: Arc<Admin>,
    requests: UnboundedReceiver<Request>,
}

async fn pages(control: Arc<Control>) -> Pages {
    let folder = tempfile::tempdir().unwrap();
    let config_file = folder.path().join("realm.toml");
    fs::write(&config_file, CONFIG).unwrap();
    fs::create_dir_all(folder.path().join("ui/assets")).unwrap();
    fs::write(
        folder.path().join("ui/index.html"),
        "<title>Sanctuary</title>",
    )
    .unwrap();
    fs::write(folder.path().join("ui/assets/app.js"), "1").unwrap();
    let config = RealmConfig::load(ConfigSource::Explicit(config_file.clone())).unwrap();
    let (sender, requests) = unbounded_channel();
    let context = AppContext::new(
        Arc::new(config),
        CancellationToken::new(),
        folder.path().to_owned(),
        None,
        TOKEN,
    )
    .with_program(Program {
        config_file,
        started_at: time::OffsetDateTime::UNIX_EPOCH,
        requests: sender,
    });
    let updater = Updater::new(&context, folder.path().join("sanctuary-server")).unwrap();
    let admin = Admin::new(control, context.clone(), Arc::new(updater)).unwrap();
    Pages {
        url: serve(router(admin.clone())).await,
        admin,
        folder,
        context,
        requests,
    }
}

impl Pages {
    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> Response {
        let url = format!("{}{path}", self.url);
        let mut request = reqwest::Client::new()
            .request(method, url)
            .header("X-Sanctuary", "1");
        if let Some(body) = body {
            request = request.json(&body);
        }
        request.send().await.unwrap()
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        answer(self.send(Method::GET, path, None).await).await
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        answer(self.send(Method::POST, path, Some(body)).await).await
    }
}

async fn answer(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    (status, response.json().await.unwrap())
}

fn error(status: StatusCode, code: &str) -> (StatusCode, Value) {
    (status, json!({ "error": code }))
}

/// A control whose database is never reached.
fn offline() -> Arc<Control> {
    let store = PgStore::connect_lazy("postgres://nobody@127.0.0.1:1/none", 1).unwrap();
    Arc::new(Control::new(store, TOKEN, &WorkerConfig::default()))
}

#[tokio::test]
async fn other_sites_cannot_reach_the_api_through_a_browser() {
    let pages = pages(offline()).await;
    let client = reqwest::Client::new();
    let games = format!("{}/api/games", pages.url);
    let kicks = format!("{}/api/kicks", pages.url);
    let refused = error(StatusCode::FORBIDDEN, "not_allowed");
    // No `X-Sanctuary`, as a form on another site would send it.
    let plain = client.post(&kicks).json(&json!({})).send().await.unwrap();
    assert_eq!(answer(plain).await, refused);
    let marked = client
        .post(&kicks)
        .header("X-Sanctuary", "1")
        .json(&json!({}));
    assert_eq!(
        marked.send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );

    // A rebound name, or an address that is not this computer's own.
    for (host, status) in [
        ("evil.example", StatusCode::FORBIDDEN),
        ("192.168.1.2", StatusCode::FORBIDDEN),
        ("localhost:8110", StatusCode::OK),
        ("127.0.0.1:8110", StatusCode::OK),
        ("[::1]:8110", StatusCode::OK),
    ] {
        let request = client.get(&games).header(header::HOST, host);
        assert_eq!(request.send().await.unwrap().status(), status, "{host}");
    }

    // Another site's page, or another program's on this computer.
    for origin in ["https://evil.example", "http://localhost:3000", "null"] {
        for request in [
            client.get(&games),
            client.post(&kicks).header("X-Sanctuary", "1"),
        ] {
            let response = request.header(header::ORIGIN, origin).send().await;
            assert_eq!(answer(response.unwrap()).await, refused, "{origin}");
        }
    }
    let own = client.get(&games).header(header::ORIGIN, &pages.url);
    let response = own.send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // Nothing lets another site read an answer.
    let cors = header::ACCESS_CONTROL_ALLOW_ORIGIN;
    assert_eq!(response.headers().get(cors), None);
}

#[tokio::test]
async fn the_load_of_the_computer_is_read_by_range() {
    let pages = pages(offline()).await;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    // One a day old, which no range shows, and two in the last hour.
    for (age, cpu) in [(90_000, 90.0), (20, 10.0), (10, 20.0)] {
        pages.admin.metrics.push(super::metrics::Sample {
            at: now - age,
            cpu_percent: cpu,
            sanctuary_cpu_percent: 1.0,
            sanctuary_memory_mb: 300,
            games_memory_mb: None,
            pc_memory_mb: 8000,
        });
    }
    let (status, body) = pages.get("/api/metrics").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["interval_seconds"], 10);
    assert_eq!(
        body["memory_limit_mb"],
        WorkerConfig::default().memory_limit_mb
    );
    let samples = body["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 2);
    assert_eq!(samples[0]["cpu_percent"], 10.0);
    assert_eq!(samples[1]["games_memory_mb"], Value::Null);
    assert!(samples[0]["at"].as_str().unwrap() < samples[1]["at"].as_str().unwrap());
    let (_, day) = pages.get("/api/metrics?range=24h").await;
    assert_eq!(day["samples"].as_array().unwrap().len(), 2);
    let refused = (
        StatusCode::BAD_REQUEST,
        json!({ "error": "invalid_request", "field": "range" }),
    );
    assert_eq!(pages.get("/api/metrics?range=2h").await, refused);
}

#[tokio::test]
async fn pages_are_served_from_their_folder_only() {
    let pages = pages(offline()).await;
    let get = async |path: &str| {
        let response = pages.send(Method::GET, path, None).await;
        let headers = response.headers();
        let text = |name| headers[name].to_str().unwrap().to_owned();
        assert!(text(header::CONTENT_SECURITY_POLICY).starts_with("default-src 'none'"));
        assert_eq!(text(header::X_FRAME_OPTIONS), "DENY");
        let kind = text(header::CONTENT_TYPE);
        let cache = headers.get(header::CACHE_CONTROL).cloned();
        (kind, cache, response.text().await.unwrap())
    };

    let script = get("/assets/app.js").await;
    assert!(script.0.starts_with("text/javascript"));
    assert!(script.1.unwrap().to_str().unwrap().contains("immutable"));
    // A place within the pages, and attempts to leave their folder.
    for path in [
        "/",
        "/games",
        "/..%2Frealm.toml",
        "/%2e%2e/realm.toml",
        "/assets/..%5C..%5Crealm.toml",
    ] {
        let (kind, _, body) = get(path).await;
        assert!(kind.starts_with("text/html"), "{path}");
        assert_eq!(body, "<title>Sanctuary</title>", "{path}");
    }
    assert_eq!(
        pages.get("/api/nothing").await,
        error(StatusCode::NOT_FOUND, "not_found")
    );

    fs::remove_dir_all(pages.folder.path().join("ui")).unwrap();
    let missing = pages.send(Method::GET, "/", None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert!(missing.text().await.unwrap().contains("not installed"));
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_taken_public_port_is_a_problem_until_it_is_freed(pool: PgPool) {
    let pages = pages(Realm::start(pool).await.control.clone()).await;
    let holder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = holder.local_addr().unwrap();
    let role = pages.context.clone();
    let waiting = tokio::spawn(async move { bind_public(&role, PublicPort::Realm, taken).await });
    while !pages.context.closed_ports().contains(PublicPort::Realm) {
        tokio::task::yield_now().await;
    }
    let listed = |overview: &Value, problem| {
        let problems = overview["problems"].as_array().unwrap();
        problems.contains(&json!(problem))
    };
    let (_, overview) = pages.get("/api/overview").await;
    assert!(listed(&overview, "realm_port_taken"));
    assert!(!listed(&overview, "game_port_taken"));
    assert_eq!(overview["realm_port"], 6112);
    assert_eq!(overview["players_in_game"], 0);

    drop(holder);
    waiting.await.unwrap().unwrap();
    let (_, overview) = pages.get("/api/overview").await;
    assert!(!listed(&overview, "realm_port_taken"));
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn lists_are_read_page_by_page(pool: PgPool) {
    let realm = Realm::start(pool).await;
    for name in ["Cain", "Akara", "Deckard", "Borg"] {
        realm.hero(name).await;
    }
    let pages = pages(realm.control.clone()).await;

    for list in ["/api/accounts", "/api/characters"] {
        let mut names = Vec::new();
        let mut path = format!("{list}?limit=3");
        loop {
            let (status, page) = pages.get(&path).await;
            assert_eq!(status, StatusCode::OK);
            for item in page["items"].as_array().unwrap() {
                names.push(item["name"].as_str().unwrap().to_owned());
            }
            let Some(next) = page["next"].as_str() else {
                break;
            };
            path = format!("{list}?limit=3&after={next}");
        }
        assert_eq!(names, ["Akara", "Borg", "Cain", "Deckard"]);
        let (_, found) = pages.get(&format!("{list}?search=KA")).await;
        assert_eq!(found["items"][0]["name"], "Akara");
        assert_eq!(found["items"][1]["name"], "Deckard");
    }
    assert_eq!(
        pages.get("/api/accounts?limit=101").await,
        (
            StatusCode::BAD_REQUEST,
            json!({ "error": "invalid_request", "field": "limit" })
        )
    );

    let (_, listed) = pages.get("/api/characters?search=cain").await;
    let id = listed["items"][0]["id"].as_str().unwrap().to_owned();
    let (_, details) = pages.get(&format!("/api/characters/{id}")).await;
    assert_eq!(details["saves"][0]["version"], 1);
    let restore = json!({ "version": 1, "reason": "lost an item" });
    let path = format!("/api/characters/{id}/restore");
    assert_eq!(pages.post(&path, restore).await.0, StatusCode::OK);
    let (_, details) = pages.get(&format!("/api/characters/{id}")).await;
    assert_eq!(details["saves"][0]["version"], 2);
    let (_, audit) = pages.get("/api/audit?limit=1").await;
    assert_eq!(audit["items"][0]["action"], "restore_save");
    assert_eq!(audit["next"], Value::Null);

    let account = listed["items"][0]["account_id"].as_str().unwrap();
    let login = NewPlayerEvent {
        kind: PlayerEventKind::Login,
        account_id: Some(account.parse().unwrap()),
        character_name: None,
        game_name: None,
        address: [198, 51, 100, 9].into(),
    };
    realm.store.record_player_event(&login).await.unwrap();
    let path = format!("/api/player-history?account={account}&search=198.51&limit=1");
    let (status, history) = pages.get(&path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["items"][0]["kind"], "login");
    assert_eq!(history["items"][0]["address"], "198.51.100.9");
    assert_eq!(history["next"], Value::Null);
    assert_eq!(
        pages.get("/api/player-history?account=cain").await,
        (
            StatusCode::BAD_REQUEST,
            json!({ "error": "invalid_request", "field": "account" })
        )
    );
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn kicks_and_bans_reach_the_ingress(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let hero = realm.hero("Hero").await;
    let pages = pages(realm.control.clone()).await;
    realm.create("one", 8, &hero).await;
    let ticket = realm.join("one", &hero).await.unwrap();

    let connection = Connected {
        account_id: hero.account_id,
        character_id: Some(hero.id),
        address: [198, 51, 100, 9].into(),
    };
    let sync = async || {
        let report = SyncConnections {
            role: SyncRole::Ingress,
            connected: vec![connection],
        };
        realm.client.sync(&report).await.unwrap().disconnect
    };
    assert_eq!(sync().await, []);
    let account = format!("/api/accounts/{}", hero.account_id);
    assert_eq!(pages.get(&account).await.1["online"], true);
    // A restore cannot touch a character that is in use.
    let restore = json!({ "version": 1, "reason": "test" });
    assert_eq!(
        pages
            .post(&format!("/api/characters/{}/restore", hero.id), restore)
            .await,
        error(StatusCode::CONFLICT, "character_in_use")
    );

    let kick = json!({ "character_id": hero.id, "reason": "test" });
    assert_eq!(pages.post("/api/kicks", kick).await.0, StatusCode::OK);
    assert_eq!(sync().await, [connection]);

    // An address ban closes what is open and refuses what comes. A host bit is allowed.
    realm.control.presence().report(
        SyncConnections {
            role: SyncRole::Ingress,
            connected: Vec::new(),
        },
        &[],
        tokio::time::Instant::now(),
    );
    let ban = json!({
        "target": { "kind": "ip", "network": "127.0.0.9/8" },
        "reason": "test",
        "expires_at": null,
    });
    assert_eq!(pages.post("/api/bans", ban).await.0, StatusCode::OK);
    let refused = realm.client.redeem_ticket(&redeem(ticket, "Hero")).await;
    assert!(matches!(
        refused,
        Err(realm_internal_api::ApiError::Refused(
            Refusal::InvalidTicket
        ))
    ));
    let (_, bans) = pages.get("/api/bans?active=true").await;
    assert_eq!(bans["items"][0]["target"]["network"], "127.0.0.0/8");

    let ban = NewBan {
        target: BanTarget::Account(hero.account_id),
        reason: "test".to_owned(),
        created_by: ACTOR.to_owned(),
        expires_at: None,
        cd_keys: false,
    };
    let audit = super::audit_entry("ban", "account", hero.account_id, None, None);
    realm.store.ban(&ban, &audit).await.unwrap();
    assert_eq!(sync().await, [connection]);
    assert_eq!(pages.get(&account).await.1["banned"], true);
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn settings_are_written_keeping_comments(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let mut pages = pages(realm.control.clone()).await;
    let file = pages.folder.path().join("realm.toml");

    let (_, state) = pages.get("/api/settings").await;
    assert_eq!(state["restart_needed"], false);
    let mut settings = state["settings"].clone();
    settings["realm_name"] = "Tristram".into();
    settings["advertised_address"] = "203.0.113.5".into();
    settings["game_servers"] = 2.into();
    settings["realm_port"] = 7112.into();
    let backups = pages.folder.path().join("backups").display().to_string();
    settings["backup_folder"] = backups.into();
    settings["backup_keep"] = 3.into();

    // Taken by another of Sanctuary's own listeners, the second engine's, or the other public one.
    for (field, port) in [
        ("realm_port", 0),
        ("realm_port", 8110),
        ("game_port", 4002),
        ("game_port", 7112),
    ] {
        let mut broken = settings.clone();
        broken[field] = port.into();
        let refused = answer(pages.send(Method::PUT, "/api/settings", Some(broken)).await).await;
        assert_eq!(refused.1["field"], field, "{port}");
    }

    let mut broken = settings.clone();
    broken["game_servers"] = 0.into();
    let refused = answer(pages.send(Method::PUT, "/api/settings", Some(broken)).await).await;
    assert_eq!(
        refused,
        (
            StatusCode::BAD_REQUEST,
            json!({ "error": "invalid_request", "field": "game_servers" })
        )
    );
    // Two servers hold at most 128 games between them.
    let mut broken = settings.clone();
    broken["max_games"] = 129.into();
    let refused = answer(pages.send(Method::PUT, "/api/settings", Some(broken)).await).await;
    assert_eq!(refused.1["field"], "max_games");
    let mut broken = settings.clone();
    broken["memory_limit_mb"] = 100.into();
    let refused = answer(pages.send(Method::PUT, "/api/settings", Some(broken)).await).await;
    assert_eq!(refused.1["field"], "memory_limit_mb");
    for (field, value) in [("backup_folder", json!(" ")), ("backup_keep", json!(0))] {
        let mut broken = settings.clone();
        broken[field] = value;
        let refused = answer(pages.send(Method::PUT, "/api/settings", Some(broken)).await).await;
        assert_eq!(refused.1["field"], field);
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), CONFIG);

    let (status, state) = answer(
        pages
            .send(Method::PUT, "/api/settings", Some(settings.clone()))
            .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state["settings"], settings);
    assert_eq!(state["restart_needed"], true);
    let written = fs::read_to_string(&file).unwrap();
    for kept in [
        "# The owner's notes.",
        "# Shown to players.",
        "name = \"Tristram\" # mine",
    ] {
        assert!(written.contains(kept), "{written}");
    }
    assert!(written.contains("advertised_ingress = \"203.0.113.5\""));
    // The address part of the changed port stays, and the other address is not written.
    assert!(
        written.contains("realm_bind = \"0.0.0.0:7112\""),
        "{written}"
    );
    assert!(!written.contains("ingress_bind"), "{written}");
    assert!(written.contains("[backup]"), "{written}");
    assert!(written.contains("keep = 3"), "{written}");

    assert_eq!(
        pages.post("/api/restart", json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(pages.requests.try_recv(), Ok(Request::Restart));
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_chat_moderator_reaches_the_realm(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let hero = realm.hero("Hero").await;
    let pages = pages(realm.control.clone()).await;
    let account = format!("/api/accounts/{}", hero.account_id);
    let moderators = async || {
        let report = SyncConnections {
            role: SyncRole::Realm,
            connected: vec![Connected {
                account_id: hero.account_id,
                character_id: None,
                address: [198, 51, 100, 9].into(),
            }],
        };
        realm.client.sync(&report).await.unwrap().chat_moderators
    };
    assert_eq!(moderators().await, Some(Vec::new()));

    let tick = format!("{account}/chat-moderator");
    let answer = pages.post(&tick, json!({ "moderator": true })).await;
    assert_eq!(answer.0, StatusCode::OK);
    assert_eq!(pages.get(&account).await.1["chat_moderator"], true);
    assert_eq!(moderators().await, Some(vec![hero.account_id]));
    let (_, audit) = pages.get("/api/audit").await;
    assert_eq!(audit["items"][0]["action"], "add_chat_moderator");
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn an_account_ban_can_take_its_cd_keys_along(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let hero = realm.hero("Hero").await;
    let key = CdKeyDigest([7; 32]);
    realm
        .store
        .remember_cd_keys(hero.account_id, &[key])
        .await
        .unwrap();
    let pages = pages(realm.control.clone()).await;
    let account = format!("/api/accounts/{}", hero.account_id);
    assert_eq!(pages.get(&account).await.1["cd_keys"], 1);

    let ban = |kind, id: String| {
        json!({
            "target": { "kind": kind, "id": id },
            "reason": "test",
            "expires_at": null,
            "cd_keys": true,
        })
    };
    assert_eq!(
        pages
            .post("/api/bans", ban("character", hero.id.to_string()))
            .await,
        (
            StatusCode::BAD_REQUEST,
            json!({ "error": "invalid_request", "field": "cd_keys" })
        )
    );
    let account_ban = ban("account", hero.account_id.to_string());
    assert_eq!(pages.post("/api/bans", account_ban).await.0, StatusCode::OK);
    assert_eq!(realm.store.banned_cd_key(&[key]).await.unwrap(), Some(0));
    let (_, bans) = pages.get("/api/bans?active=true").await;
    assert_eq!(bans["items"][0]["cd_keys"], 1);

    let lift = format!(
        "/api/bans/{}/lift",
        bans["items"][0]["id"].as_str().unwrap()
    );
    let reason = json!({ "reason": "test" });
    assert_eq!(pages.post(&lift, reason).await.0, StatusCode::OK);
    assert_eq!(realm.store.banned_cd_key(&[key]).await.unwrap(), None);
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn shutdowns_are_planned_shown_cancelled_and_audited(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let pages = pages(realm.control.clone()).await;
    let plan = async |body: Value| pages.post("/api/shutdown", body).await;
    let cancel = async |body: Value| {
        answer(
            pages
                .send(Method::DELETE, "/api/shutdown", Some(body))
                .await,
        )
        .await
    };

    let soon = json!({ "action": "restart", "when": "at", "at": "2000-01-01T00:00:00Z" });
    assert_eq!(plan(soon).await.0, StatusCode::BAD_REQUEST);
    let wait = json!({ "gsid": 1, "action": "restart", "when": "wait" });
    assert_eq!(plan(wait).await.0, StatusCode::OK);
    let (_, overview) = pages.get("/api/overview").await;
    let planned = &overview["shutdowns"][0];
    assert_eq!(
        (&planned["gsid"], &planned["when"], &planned["games"]),
        (&json!(1), &json!("wait"), &json!(0))
    );
    assert_eq!(cancel(json!({ "gsid": 1 })).await.0, StatusCode::OK);
    assert_eq!(cancel(json!({ "gsid": 1 })).await.0, StatusCode::NOT_FOUND);

    // What the runner does when a server's time has come.
    let gsid = realm.report.gsid;
    let audit = crate::admin::audit_entry("server_stopped", "server", gsid, None, None);
    realm
        .store
        .set_game_server_stopped(gsid, "GSID 1", true, &audit)
        .await
        .unwrap();
    realm.control.load_stopped_servers().await.unwrap();
    let (_, servers) = pages.get("/api/servers").await;
    assert_eq!(servers[0]["stopped"], true);
    let (_, overview) = pages.get("/api/overview").await;
    assert_eq!(overview["servers_total"], 0);
    let problems = overview["problems"].as_array().unwrap();
    assert!(
        problems.contains(&json!("all_servers_stopped")),
        "{problems:?}"
    );
    let start = json!({ "gsid": 1, "action": "start" });
    assert_eq!(plan(start).await.0, StatusCode::OK);
    assert_eq!(realm.store.stopped_game_servers().await.unwrap(), []);

    let (_, audit) = pages.get("/api/audit").await;
    let actions: Vec<&str> = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["action"].as_str())
        .collect();
    for action in ["restart_server", "cancel_shutdown_server", "start_server"] {
        assert!(actions.contains(&action), "{action} missing in {actions:?}");
    }
}

/// The owner's ladder sorceress, level 88 and through Hell.
const SORCERESS: &str = include_str!("../../../../crates/save/src/vectors/ladder-sorceress.hex");
const SORCERESS_NAME: &str = "BudSorcColdMB";
const SORCERESS_EXPERIENCE: u64 = 1_361_512_946;
const IMPORT_ACCOUNT: &str = "/api/import/accounts";
const IMPORT_CHARACTER: &str = "/api/import/characters";
/// Twenty bytes, 0 to 19, as 40 hex digits: any hash is stored as given.
const SECRET_HASH: &str = "000102030405060708090a0b0c0d0e0f10111213";

pub(super) fn sorceress() -> Vec<u8> {
    let digits: Vec<u8> = SORCERESS
        .chars()
        .filter_map(|c| c.to_digit(16))
        .map(|digit| digit as u8)
        .collect();
    digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair[1])
        .collect()
}

fn encoded(save: &[u8]) -> String {
    use base64::Engine as _;
    base64::prelude::BASE64_STANDARD.encode(save)
}

fn import_character(account: &str, save: &[u8]) -> Value {
    json!({ "account": account, "save": encoded(save) })
}

fn invalid(code: &str, field: &str) -> (StatusCode, Value) {
    (
        StatusCode::BAD_REQUEST,
        json!({ "error": code, "field": field }),
    )
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn an_account_is_imported_with_the_hash_it_will_log_in_with(pool: PgPool) {
    use realm_credentials::CredentialKey;
    use realm_persistence::AccountRepository as _;

    let realm = Realm::start(pool).await;
    let pages = pages(realm.control.clone()).await;
    let body = json!({ "name": "Old.Friend", "password_hash": SECRET_HASH });
    let (status, answer) = pages.post(IMPORT_ACCOUNT, body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["name"], "Old.Friend");

    let account = realm
        .store
        .find_account("old.friend")
        .await
        .unwrap()
        .unwrap();
    let key_file = pages
        .context
        .config
        .credential_key_path(pages.context.state_dir());
    let opened = CredentialKey::load(&key_file)
        .unwrap()
        .open(
            account.id,
            &account.credential.scheme,
            &account.credential.bytes,
        )
        .unwrap();
    assert_eq!(opened[..], (0..20).collect::<Vec<u8>>()[..]);

    let (status, found) = pages.get("/api/accounts/by-name/OLD.friend").await;
    assert_eq!(
        (status, &found["name"]),
        (StatusCode::OK, &json!("Old.Friend"))
    );
    assert_eq!(
        pages.get("/api/accounts/by-name/nobody").await,
        error(StatusCode::NOT_FOUND, "not_found")
    );

    // The name is taken whatever its case, and nothing is stored twice.
    let again = json!({ "name": "OLD.FRIEND", "password_hash": SECRET_HASH });
    assert_eq!(
        pages.post(IMPORT_ACCOUNT, again).await,
        error(StatusCode::CONFLICT, "account_exists")
    );
    for (name, hash, field) in [
        ("x", SECRET_HASH, "name"),
        ("has space", SECRET_HASH, "name"),
        ("Ok.Name", &SECRET_HASH[1..], "password_hash"),
        ("Ok.Name", &SECRET_HASH.replace('0', "g"), "password_hash"),
    ] {
        let refused = pages
            .post(
                IMPORT_ACCOUNT,
                json!({ "name": name, "password_hash": hash }),
            )
            .await;
        assert_eq!(refused, invalid("invalid_request", field), "{name} {hash}");
    }

    // What was done and to whom, never the hash.
    let (_, audit) = pages.get("/api/audit").await;
    let entry = &audit["items"][0];
    assert_eq!(entry["action"], "import_account");
    assert_eq!(entry["target_name"], "Old.Friend");
    assert!(!audit.to_string().contains(SECRET_HASH));
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_character_is_imported_whole_and_shown_without_its_save(pool: PgPool) {
    use realm_persistence::{CharacterRepository as _, CharacterSaveRepository as _};

    let realm = Realm::start(pool).await;
    let pages = pages(realm.control.clone()).await;
    pages
        .post(
            IMPORT_ACCOUNT,
            json!({ "name": "Owner", "password_hash": SECRET_HASH }),
        )
        .await;
    let save = sorceress();
    let (status, answer) = pages
        .post(IMPORT_CHARACTER, import_character("owner", &save))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&answer["name"], &answer["level"]),
        (&json!(SORCERESS_NAME), &json!(88))
    );
    // What the engine says about the items depends on this computer: only the shape is fixed.
    assert!(answer["warnings"].is_array(), "{answer}");

    let (_, details) = pages
        .get(&format!(
            "/api/characters/{}",
            answer["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(details["level"], 88);
    assert_eq!(details["class"], 1);
    assert_eq!(details["progression"], 15);
    assert_eq!(details["highest_difficulty"], "hell");
    assert_eq!(details["experience"], SORCERESS_EXPERIENCE);
    assert_eq!(
        details["modes"],
        json!({ "edition": "expansion", "progression": "ladder", "character_mode": "softcore" })
    );
    assert!(details["last_saved_at"].is_string());
    assert_eq!(details["saves"][0]["size"], save.len());
    assert!(!details.to_string().contains("payload"));

    // The file is stored as it came, with no lease.
    let id = realm_domain::CharacterId::from(
        answer["id"]
            .as_str()
            .unwrap()
            .parse::<uuid::Uuid>()
            .unwrap(),
    );
    let stored = realm.store.latest_save(id).await.unwrap().unwrap();
    assert_eq!((stored.version, stored.save.bytes), (1, save.clone()));
    assert_eq!(
        realm
            .store
            .find_character(id)
            .await
            .unwrap()
            .unwrap()
            .save_version,
        1
    );

    assert_eq!(
        pages
            .post(IMPORT_CHARACTER, import_character("OWNER", &save))
            .await,
        error(StatusCode::CONFLICT, "name_taken")
    );
    assert_eq!(
        pages
            .post(IMPORT_CHARACTER, import_character("nobody", &save))
            .await,
        error(StatusCode::NOT_FOUND, "not_found")
    );
    let (_, audit) = pages.get("/api/audit").await;
    assert_eq!(audit["items"][0]["action"], "import_character");
    assert_eq!(audit["items"][0]["target_name"], SORCERESS_NAME);
}

#[sqlx::test(migrations = "../../crates/persistence/migrations")]
#[ignore = "requires PostgreSQL via DATABASE_URL, see docs/DEVELOPMENT.md"]
async fn a_damaged_or_foreign_save_is_refused_and_the_account_limit_holds(pool: PgPool) {
    let realm = Realm::start(pool).await;
    let pages = pages(realm.control.clone()).await;
    pages
        .post(
            IMPORT_ACCOUNT,
            json!({ "name": "Owner", "password_hash": SECRET_HASH }),
        )
        .await;
    let good = sorceress();
    let mut flipped = good.clone();
    flipped[0x300] ^= 1;
    let mut older = good.clone();
    older[0x04] = 0x5F;
    let mut foreign = good.clone();
    foreign[0] = 0;
    for (save, field) in [
        (flipped, "checksum"),
        (older, "version"),
        (foreign, "signature"),
        (good[..good.len() - 1].to_vec(), "size"),
        (good[..100].to_vec(), "size"),
    ] {
        assert_eq!(
            pages
                .post(IMPORT_CHARACTER, import_character("Owner", &save))
                .await,
            invalid("invalid_save", field),
            "{field}"
        );
    }
    let not_base64 = json!({ "account": "Owner", "save": "not base64!" });
    assert_eq!(
        pages.post(IMPORT_CHARACTER, not_base64).await,
        invalid("invalid_request", "save")
    );

    let limit = pages.context.config.realm.max_characters_per_account.get();
    for at in 0..limit {
        let name = format!("Hero{}", char::from(b'a' + at as u8));
        let save = realm_save::new_character(&name, 0, false, true, false).unwrap();
        let (status, _) = pages
            .post(IMPORT_CHARACTER, import_character("Owner", &save))
            .await;
        assert_eq!(status, StatusCode::OK, "{name}");
    }
    assert_eq!(
        pages
            .post(IMPORT_CHARACTER, import_character("Owner", &good))
            .await,
        error(StatusCode::CONFLICT, "too_many_characters")
    );
}
