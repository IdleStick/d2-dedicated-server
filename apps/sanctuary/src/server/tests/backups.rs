//! Backup and restore in the running program, over its admin API, with a managed PostgreSQL.
//! Run with `python tools/live_tests.py -p sanctuary-server`.

use realm_domain::{
    AccountId, CharacterId, CharacterMode, Difficulty, Edition, ModeCombination, Progression,
};
use realm_engine_api::{CharacterSave, SaveFormat};
use realm_persistence::{
    AccountRepository, CharacterRepository, CharacterSaveRepository, CharacterSummary, Credential,
    NewAccount, NewCharacter,
};
use serde_json::Value;
use sqlx::{AssertSqlSafe, Connection, PgConnection};

use super::*;

const CAP: u32 = 18;

struct Realm {
    api: String,
    http: reqwest::Client,
}

impl Realm {
    async fn get(&self, path: &str) -> Option<Value> {
        let answer = self.http.get(format!("{}{path}", self.api)).send().await;
        answer.ok()?.error_for_status().ok()?.json().await.ok()
    }

    async fn post(&self, path: &str) -> Value {
        let request = self.http.post(format!("{}{path}", self.api));
        let answer = request.header("X-Sanctuary", "1").send().await.unwrap();
        answer.error_for_status().unwrap().json().await.unwrap()
    }

    /// Waits until the pages answer.
    async fn backups(&self) -> Value {
        for _ in 0..1200 {
            if let Some(backups) = self.get("/api/backups").await {
                return backups;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the admin API does not answer");
    }

    /// Asks for a restore and returns whether it failed, once the realm is back.
    async fn restore(&self, name: &str) -> bool {
        let before = self.backups().await["last_restore"]["at"].clone();
        self.post(&format!("/api/backups/{name}/restore")).await;
        loop {
            let backups = self.backups().await;
            let last = &backups["last_restore"];
            if last["at"] != before && !last.is_null() {
                assert_eq!(last["name"], name);
                return last["failed"].as_bool().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn names(&self, path: &str) -> Vec<String> {
        let page = self.get(path).await.unwrap();
        let items = page["items"].as_array().unwrap();
        let names = items.iter().map(|item| item["name"].as_str().unwrap());
        names.map(str::to_owned).collect()
    }
}

fn account(name: &str) -> NewAccount {
    NewAccount {
        id: AccountId::new(),
        name: name.to_owned(),
        name_key: name.to_owned(),
        credential: Credential {
            scheme: "test".to_owned(),
            bytes: vec![1, 2, 3],
        },
    }
}

fn character(account_id: AccountId) -> NewCharacter {
    NewCharacter {
        id: CharacterId::new(),
        account_id,
        name: "hero".to_owned(),
        name_key: "hero".to_owned(),
        class: 0,
        modes: ModeCombination {
            edition: Edition::Expansion,
            progression: Progression::NonLadder,
            character_mode: CharacterMode::Softcore,
        },
        summary: CharacterSummary {
            level: 1,
            highest_difficulty: Difficulty::Normal,
            dead: false,
            appearance: Default::default(),
            experience: 0,
            title_progression: 0,
        },
    }
}

#[tokio::test]
#[ignore = "requires the PostgreSQL programs, see docs/DEVELOPMENT.md"]
async fn a_restore_brings_back_the_backup_and_a_broken_one_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("realm.toml");
    let bin_dir = std::env::var("POSTGRES_BIN_DIR").unwrap();
    // All held until every one is chosen, so that no two are alike.
    let held: Vec<_> = (0..8)
        .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let ports: Vec<u16> = held
        .iter()
        .map(|listener| listener.local_addr().unwrap().port())
        .collect();
    drop(held);
    let [
        health,
        admin,
        control,
        worker,
        realm,
        ingress,
        database,
        engine,
    ] = ports[..]
    else {
        unreachable!("eight were bound");
    };
    let settings = format!(
        "[health]\nbind = \"127.0.0.1:{health}\"\n\
         [admin]\nbind = \"127.0.0.1:{admin}\"\n\
         [internal]\ncontrol_bind = \"127.0.0.1:{control}\"\n\
         control_url = \"http://127.0.0.1:{control}\"\n\
         worker_bind = \"127.0.0.1:{worker}\"\nworker_url = \"http://127.0.0.1:{worker}\"\n\
         [network]\nrealm_bind = \"127.0.0.1:{realm}\"\ningress_bind = \"127.0.0.1:{ingress}\"\n\
         [worker]\nengine_listen = \"127.0.0.1:{engine}\"\n\
         [database]\nbin_dir = '{bin_dir}'\nport = {database}\n"
    );
    std::fs::write(&file, settings).unwrap();

    let state_dir = folder.path().join("state");
    create_private_dir(&state_dir).unwrap();
    let source = ConfigSource::Explicit(file.clone());
    let config = load_config(&source).unwrap();
    let (sender, requests) = mpsc::unbounded_channel();
    let process = Process {
        source,
        state_dir: state_dir.clone(),
        partial: false,
        roles: [Role::Control, Role::Realm, Role::Ingress, Role::Events].into(),
        program: Program {
            config_file: file,
            started_at: OffsetDateTime::now_utc(),
            requests: sender.clone(),
        },
        requests,
        backup_history: Arc::default(),
    };
    let running = tokio::spawn(process.run(config, std::future::pending()));
    let pages = Realm {
        api: format!("http://127.0.0.1:{admin}"),
        http: reqwest::Client::new(),
    };
    assert_eq!(pages.backups().await["items"], Value::Array(Vec::new()));

    let password = std::fs::read_to_string(state_dir.join("postgres/realm-password")).unwrap();
    let url = format!("postgres://sanctuary_realm:{password}@127.0.0.1:{database}/sanctuary");
    let store = PgStore::connect_lazy(&url, 2).unwrap();
    let owner = account("kept");
    store.create_account(&owner).await.unwrap();
    let hero = character(owner.id);
    let save = CharacterSave {
        format: SaveFormat("test".to_owned()),
        bytes: b"first save".to_vec(),
    };
    store.create_character(&hero, &save, CAP).await.unwrap();
    store.close().await;

    let made = pages.post("/api/backups").await;
    let name = made["items"][0]["name"].as_str().unwrap().to_owned();
    let backup = state_dir.join("backups").join(&name);
    assert!(backup.join("realm.toml").is_file());

    // Everything after the backup: another account, the character gone, another key.
    let store = PgStore::connect_lazy(&url, 2).unwrap();
    store.create_account(&account("later")).await.unwrap();
    store.delete_character(owner.id, hero.id).await.unwrap();
    store.close().await;
    let key_file = state_dir.join("credential.key");
    let key = std::fs::read(&key_file).unwrap();
    std::fs::write(&key_file, [7; 32]).unwrap();

    assert!(!pages.restore(&name).await);
    assert_eq!(pages.names("/api/accounts").await, ["kept"]);
    assert_eq!(pages.names("/api/characters").await, ["hero"]);
    assert!(std::fs::read(&key_file).unwrap() == key);
    let store = PgStore::connect_lazy(&url, 2).unwrap();
    let restored = store.latest_save(hero.id).await.unwrap().unwrap();
    assert_eq!(restored.save.bytes, save.bytes);
    let audit = pages.get("/api/audit").await.unwrap();
    assert_eq!(audit["items"][0]["action"], "restore_backup");
    tokio::net::TcpStream::connect(("127.0.0.1", realm))
        .await
        .unwrap();

    // The present state was backed up first. Cut its dump short and restore it.
    let backups = pages.backups().await;
    let items = backups["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let broken = items[0]["name"].as_str().unwrap().to_owned();
    let dump = state_dir
        .join("backups")
        .join(&broken)
        .join("database.dump");
    let bytes = std::fs::read(&dump).unwrap();
    std::fs::write(&dump, &bytes[..bytes.len() / 2]).unwrap();
    store.create_account(&account("newest")).await.unwrap();
    store.close().await;

    assert!(pages.restore(&broken).await);
    assert_eq!(pages.names("/api/accounts").await, ["kept", "newest"]);
    assert!(std::fs::read(&key_file).unwrap() == key);

    // A made-up backup: SQL that runs a program on the server when a restore runs it.
    let marker = folder.path().join("program-ran");
    let mut connection = PgConnection::connect(&url).await.unwrap();
    sqlx::raw_sql(AssertSqlSafe(format!(
        "CREATE FUNCTION trap() RETURNS int LANGUAGE plpgsql AS $$ BEGIN \
           IF current_database() = 'sanctuary_restored' THEN \
             COPY (SELECT 1) TO PROGRAM 'echo ran > \"{}\"'; \
           END IF; \
           RETURN 1; \
         END $$; \
         CREATE MATERIALIZED VIEW planted AS SELECT public.trap() AS ran",
        marker.display()
    )))
    .execute(&mut connection)
    .await
    .unwrap();
    connection.close().await.unwrap();
    let made = pages.post("/api/backups").await;
    let planted = made["items"][0]["name"].as_str().unwrap().to_owned();

    assert!(pages.restore(&planted).await);
    assert!(!marker.exists());
    assert_eq!(pages.names("/api/accounts").await, ["kept", "newest"]);
    assert!(std::fs::read(&key_file).unwrap() == key);

    sender.send(Request::Stop).unwrap();
    running.await.unwrap().unwrap();
}
