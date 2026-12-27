// Jail's closure signature fixes the large error type.
#![allow(clippy::result_large_err)]

use figment::Jail;

use super::*;

/// Every test that loads goes through here: Jail serialises environment changes between tests
/// and removes its temporary directory.
fn jailed(test: impl FnOnce(&mut Jail) -> Result<(), figment::Error>) {
    Jail::expect_with(|jail| {
        jail.clear_env();
        test(jail)
    });
}

fn load(path: &str) -> Result<RealmConfig, ConfigError> {
    RealmConfig::load(ConfigSource::Explicit(path.into()))
}

#[test]
fn absent_default_file_gives_defaults() {
    jailed(|_| {
        let config = RealmConfig::load(ConfigSource::Default("absent.toml".into())).unwrap();
        assert_eq!(config, RealmConfig::default());
        assert_eq!(config.network.realm_bind.to_string(), "0.0.0.0:6112");
        assert_eq!(config.health.bind.to_string(), "127.0.0.1:8100");
        assert_eq!(config.database.max_connections.get(), 10);
        assert_eq!(config.validate().unwrap(), Vec::<String>::new());
        Ok(())
    });
}

#[test]
fn game_creations_per_hour_defaults_to_twenty_and_zero_is_accepted() {
    jailed(|jail| {
        assert_eq!(RealmConfig::default().realm.game_creations_per_hour, 20);
        jail.create_file("realm.toml", "[realm]\ngame_creations_per_hour = 0\n")?;
        let config = load("realm.toml").unwrap();
        assert_eq!(config.realm.game_creations_per_hour, 0);
        config.validate().unwrap();
        Ok(())
    });
}

#[test]
fn environment_overrides_file() {
    jailed(|jail| {
        jail.create_file(
            "realm.toml",
            "[database]\nmax_connections = 3\n[logging]\nfilter = \"warn\"\n",
        )?;
        jail.set_env("SANCTUARY_DATABASE__MAX_CONNECTIONS", "7");
        jail.set_env("SANCTUARY_NETWORK__ADVERTISED_REALM", "203.0.113.5");
        jail.set_env(CONFIG_PATH_ENV, "realm.toml");
        let config = RealmConfig::load(ConfigSource::explicit(None).unwrap()).unwrap();
        assert_eq!(config.database.max_connections.get(), 7);
        assert_eq!(config.logging.filter, "warn");
        assert_eq!(
            config.network.advertised_realm,
            AdvertisedAddress::Ip("203.0.113.5".parse().unwrap())
        );
        Ok(())
    });
}

#[test]
fn flag_wins_over_config_path_variable() {
    jailed(|jail| {
        jail.set_env(CONFIG_PATH_ENV, "from-env.toml");
        assert_eq!(
            ConfigSource::explicit(Some("from-flag.toml".into())),
            Some(ConfigSource::Explicit("from-flag.toml".into()))
        );
        Ok(())
    });
}

#[test]
fn unknown_keys_fail() {
    jailed(|jail| {
        jail.create_file("realm.toml", "[network]\nrealm_port = 6112\n")?;
        let error = load("realm.toml").unwrap_err().to_string();
        assert!(error.contains("realm_port"), "{error}");

        jail.create_file("empty.toml", "")?;
        jail.set_env("SANCTUARY_NETWROK__REALM_BIND", "0.0.0.0:6112");
        let error = load("empty.toml").unwrap_err().to_string();
        assert!(error.contains("netwrok"), "{error}");
        Ok(())
    });
}

#[test]
fn missing_explicit_file_fails() {
    jailed(|_| {
        assert!(matches!(load("absent.toml"), Err(ConfigError::Read { .. })));
        Ok(())
    });
}

#[test]
fn unspecified_advertised_address_is_an_error_and_other_ports_warn() {
    jailed(|jail| {
        jail.create_file("bad.toml", "[network]\nadvertised_ingress = \"0.0.0.0\"\n")?;
        assert!(matches!(
            load("bad.toml").unwrap().validate(),
            Err(ConfigError::UnspecifiedAdvertised {
                key: "network.advertised_ingress"
            })
        ));

        jail.create_file(
            "nat.toml",
            "[network]\nrealm_bind = \"0.0.0.0:7000\"\ningress_bind = \"0.0.0.0:7001\"\n\
             [worker]\ngame_dir = \"d2\"\n",
        )?;
        assert_eq!(load("nat.toml").unwrap().validate().unwrap().len(), 2);
        Ok(())
    });
}

#[test]
fn debug_and_errors_never_contain_passwords() {
    jailed(|jail| {
        jail.create_file(
            "realm.toml",
            "[database]\nurl = \"postgres://u:hunter2@db/x\"\n\
             [internal]\ntoken = \"hunter2-hunter2-hunter2-hunter2!\"\n",
        )?;
        let config = load("realm.toml").unwrap();
        let debug = format!("{config:?}");
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(debug.contains("[redacted]"));
        assert_eq!(
            config.database.url.unwrap().expose(),
            "postgres://u:hunter2@db/x"
        );

        for broken in [
            "[database]\nurl = \"postgres://u:hunter2@db\n",
            "database = \"postgres://u:hunter2@db\"\n",
        ] {
            jail.create_file("broken.toml", broken)?;
            let error = load("broken.toml").unwrap_err().to_string();
            assert!(!error.contains("hunter2"), "{error}");
        }
        Ok(())
    });
}

#[test]
fn example_file_matches_defaults() {
    jailed(|_| {
        let example = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/realm.example.toml"
        );
        assert_eq!(load(example).unwrap(), RealmConfig::default());
        Ok(())
    });
}

#[test]
fn unusable_settings_are_refused() {
    jailed(|jail| {
        for (toml, key) in [
            ("[internal]\ntoken = \"too-short\"\n", "internal.token"),
            (
                "[internal]\ncontrol_url = \"127.0.0.1:8200\"\n",
                "internal.control_url",
            ),
            ("[admin]\nbind = \"0.0.0.0:8110\"\n", "admin.bind"),
            ("[admin]\nbind = \"192.168.1.2:8110\"\n", "admin.bind"),
            ("[worker]\nmax_games = 65\n", "worker.max_games"),
            (
                "[worker]\ngame_servers = 2\nmax_games = 129\n",
                "worker.max_games",
            ),
            (
                "[worker]\nmemory_limit_mb = 255\n",
                "worker.memory_limit_mb",
            ),
        ] {
            jail.create_file("realm.toml", toml)?;
            let error = load("realm.toml").unwrap().validate().unwrap_err();
            assert!(
                matches!(error, ConfigError::Setting { key: found, .. } if found == key),
                "{toml}: {error}"
            );
        }
        for toml in ["game_servers = 0", "max_games = 0"] {
            jail.create_file("realm.toml", &format!("[worker]\n{toml}\n"))?;
            assert!(matches!(
                load("realm.toml"),
                Err(ConfigError::Invalid { .. })
            ));
        }
        Ok(())
    });
}

#[test]
fn games_are_shared_out_over_the_servers() {
    jailed(|jail| {
        jail.create_file(
            "realm.toml",
            "[worker]\ngame_servers = 4\nmax_games = 100\n",
        )?;
        let worker = load("realm.toml").unwrap().worker;
        assert_eq!(worker.games_per_engine(), 25);
        let gsids: Vec<i32> = worker.gsids().iter().map(|gsid| gsid.get()).collect();
        assert_eq!(gsids, [1, 2, 3, 4]);
        Ok(())
    });
}

#[test]
fn diablo_clone_is_on_unless_the_threshold_is_zero() {
    jailed(|jail| {
        assert_eq!(
            RealmConfig::default().worker.soj_threshold,
            NonZeroU32::new(100)
        );
        jail.create_file("realm.toml", "[worker]\nsoj_threshold = 0\n")?;
        assert_eq!(load("realm.toml").unwrap().worker.soj_threshold, None);
        Ok(())
    });
}

#[test]
fn settings_of_older_files_are_refused_by_name() {
    jailed(|jail| {
        for key in ["gsids = [1]", "game_slots = 20"] {
            jail.create_file("realm.toml", &format!("[worker]\n{key}\n"))?;
            let ConfigError::Invalid { details, .. } = load("realm.toml").unwrap_err() else {
                panic!("{key} was accepted");
            };
            let name = key.split(' ').next().unwrap();
            assert!(details.contains(name), "{details}");
        }
        Ok(())
    });
}

#[test]
fn relative_paths_resolve_against_the_config_folder() {
    jailed(|jail| {
        jail.create_dir("etc")?;
        jail.create_file(
            "etc/realm.toml",
            "[realm]\ncredential_key_file = \"key\"\n[worker]\nengine_program = \"wine\"\n\
             game_dir = \"d2\"\n",
        )?;
        let config = load("etc/realm.toml").unwrap();
        let folder = std::path::absolute("etc").unwrap();
        assert_eq!(config.realm.credential_key_file, Some(folder.join("key")));
        assert_eq!(config.worker.game_dir, Some(folder.join("d2")));
        assert_eq!(config.worker.engine_program, Some("wine".into()));
        Ok(())
    });
}
