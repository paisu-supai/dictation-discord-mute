use hushcord::{
    config::{Config, migrate_legacy_storage},
    logging::{Log, Status},
    wincred::Secret,
};
use std::fs;
#[test]
fn config_round_trip_and_invalid_reload() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let root = dir.path();
    let path = root.join("config.toml");
    let mut c = Config::load(&path).unwrap();
    assert!(c.discord_rpc.client_id.is_empty());
    assert_eq!(c.keybind.vk(), Some(0x87));
    assert_eq!(c.unmute_delay_ms, 100);
    c.discord_rpc.client_id = "123".into();
    c.unmute_delay_ms = 0;
    let valid = toml::to_string(&c).unwrap();
    fs::write(&path, &valid).unwrap();
    assert_eq!(Config::load(&path).unwrap().unmute_delay_ms, 0);
    for invalid in [
        valid.replace("= 0", "= 5001"),
        valid.replace("F24", "F25"),
        valid.replace("123", "12a"),
        format!("unknown=true\n{valid}"),
    ] {
        fs::write(&path, &invalid).unwrap();
        assert!(Config::load(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid)
    }
}
#[test]
fn legacy_settings_migrate_without_rewriting_until_saved() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let path = dir.path().join("config.toml");
    assert!(Config::backup_existing(&path).unwrap().is_none());
    let clean = || {
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("detector") && !text.contains("[soniox]"));
    };
    Config::load(&path).unwrap();
    clean();
    let base = "mode='rpc'\nunmute_delay_ms=100\n[discord_rpc]\nclient_id='42'\n[keybind]\ntoggle_mute='F24'";
    let load = |header: &str, sections: &str| {
        let input = format!("{header}\n{base}\n{sections}\n");
        fs::write(&path, &input).unwrap();
        let result = Config::load(&path);
        assert_eq!(fs::read(&path).unwrap(), input.as_bytes());
        result.map(|cfg| cfg.wasapi.watch_processes)
    };
    let legacy = "detector='soniox_log'";
    let watch = |list: &str| format!("[wasapi]\nwatch_processes={list}");
    for section in [
        String::new(),
        watch("[]"),
        watch("['TextInputHost.exe']"),
        watch("['TextInputHost','TEXTINPUTHOST.EXE']"),
    ] {
        assert_eq!(load(legacy, &section).unwrap(), ["soniox.exe"]);
    }
    for header in ["", "detector='wasapi'"] {
        assert_eq!(load(header, "").unwrap(), ["textinputhost.exe"]);
        assert_eq!(
            load(header, &watch("[]")).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        let section = format!(
            "{}\n[soniox]\nlog_path=[42]\npoll_interval_ms=false",
            watch("['Custom']")
        );
        assert_eq!(load(header, &section).unwrap(), ["custom.exe"]);
    }
    for (header, section) in [
        ("detector='other'", String::new()),
        ("unknown=true", String::new()),
        (legacy, "[soniox]\nunknown=true".into()),
        (legacy, watch("['ok','a/b']")),
    ] {
        assert_eq!(
            load(header, &section).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
    let mut names: Vec<_> = (0..64).map(|i| format!("app{i}.exe")).collect();
    assert_eq!(
        load(legacy, &watch(&format!("{names:?}")))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidData
    );
    names[1] = "soniox.exe".into();
    assert_eq!(load(legacy, &watch(&format!("{names:?}"))).unwrap(), names);
    names[1] = "APP0".into();
    let migrated = load(legacy, &watch(&format!("{names:?}"))).unwrap();
    assert_eq!(migrated.len(), 64);
    assert_eq!(migrated[63], "soniox.exe");
    let expected = ["wispr flow.exe", "claude.exe", "soniox.exe"];
    let section = format!(
        "{}\n[soniox]\nlog_path='relative'\npoll_interval_ms=-1",
        watch("['Wispr Flow.exe','claude.exe']")
    );
    assert_eq!(load(legacy, &section).unwrap(), expected);
    let original = fs::read(&path).unwrap();
    let cfg = Config::load(&path).unwrap();
    assert_eq!(cfg.wasapi.watch_processes, expected);
    assert_eq!(fs::read(&path).unwrap(), original);
    let first = Config::backup_existing(&path).unwrap().unwrap();
    assert_eq!(first, dir.path().join("config.toml.bak"));
    cfg.save(&path).unwrap();
    clean();
    assert_eq!(
        Config::load(&path).unwrap().wasapi.watch_processes,
        expected
    );
    fs::write(&path, b"\xffbroken").unwrap();
    let second = Config::backup_existing(&path).unwrap().unwrap();
    assert_eq!(second, dir.path().join("config.toml.1.bak"));
    assert_eq!(fs::read(first).unwrap(), original);
    assert_eq!(fs::read(second).unwrap(), b"\xffbroken");
}
#[test]
fn log_rotation_and_suppression() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let path = dir.path().join("app.log");
    fs::write(&path, vec![0; 1 << 20]).unwrap();
    let mut log = Log::new(path.clone());
    for _ in 0..3 {
        log.write(Status::Reauthorize)
    }
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);
    assert_eq!(
        fs::metadata(path.with_extension("log.1")).unwrap().len(),
        1 << 20
    )
}
#[test]
fn credential_bounds() {
    for bad in [b"".as_slice(), b"a\0", b"a\r", b"a\n", b"\xff", &[1; 2561]] {
        assert!(Secret::parse(bad).is_err())
    }
    assert!(Secret::parse(&[b'a'; 2560]).is_ok())
}

#[test]
fn wasapi_validation() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let root = dir.path();
    let path = root.join("config.toml");
    let mut cfg = Config::load(&path).unwrap();
    assert_eq!(cfg.wasapi.watch_processes, ["textinputhost.exe"]);
    let reload = |c: &Config| {
        fs::write(&path, toml::to_string(c).unwrap()).unwrap();
        Config::load(&path)
    };
    for bad in [
        "",
        " a",
        "a ",
        "a\u{7f}b",
        "a\u{3000}b",
        "a:b",
        "a\tb",
        "a/b",
        r"a\b",
        "bad\0.exe",
        "DISCORD",
        "discordptb.exe",
        "DiscordCanary",
        "discorddevelopment.EXE",
    ] {
        cfg.wasapi.watch_processes = vec![bad.into()];
        assert!(reload(&cfg).is_err(), "{bad:?}");
    }
    for n in [0, 65] {
        cfg.wasapi.watch_processes = vec!["good".into(); n];
        assert!(reload(&cfg).is_err());
    }
    cfg.wasapi.watch_processes = vec!["GoOd".into(); 64];
    assert_eq!(reload(&cfg).unwrap().wasapi.watch_processes, ["good.exe"]);
    cfg.wasapi.watch_processes = ["Wispr Flow.exe", "Other", "Wispr Flow", "OTHER.EXE"]
        .map(String::from)
        .into();
    assert_eq!(
        reload(&cfg).unwrap().wasapi.watch_processes,
        ["wispr flow.exe", "other.exe"]
    );
}

#[test]
fn legacy_storage_migrates_once_without_restoring_cleared_auth_state() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let roaming = dir.path().join("roaming");
    let local = dir.path().join("local");
    let old = local.join("dictation-discord-mute");
    let config = roaming.join("dictation-discord-mute/config.toml");
    let current = roaming.join("hushcord/config.toml");
    let auth = local.join("hushcord/12345/auth-state.json");
    let input = br#"detector = "soniox_log"
mode = "rpc"
unmute_delay_ms = 100
[discord_rpc]
client_id = "12345"
[keybind]
toggle_mute = "F24"
[wasapi]
watch_processes = ["TextInputHost.exe"]
[soniox]
log_path = "old.log"
"#;
    let blocked = br#"{"refresh_blocked":true}"#;
    for id in ["12345", "123x", "１２", "678"] {
        fs::create_dir_all(old.join(id)).unwrap();
        fs::write(old.join(id).join("auth-state.json"), blocked).unwrap();
    }
    fs::write(old.join("app.log"), b"old log").unwrap();
    assert!(!migrate_legacy_storage(&roaming, &local).unwrap());
    assert!(!local.join("hushcord").exists());
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, input).unwrap();
    assert!(migrate_legacy_storage(&roaming, &local).unwrap());
    assert_eq!(fs::read(&current).unwrap(), input);
    assert_eq!(fs::read(&auth).unwrap(), blocked);
    assert_eq!(
        fs::read(local.join("hushcord/678/auth-state.json")).unwrap(),
        blocked
    );
    assert_eq!(fs::read_dir(local.join("hushcord")).unwrap().count(), 2);
    assert!(!local.join("hushcord/app.log").exists());
    assert_eq!(
        Config::load(&current).unwrap().wasapi.watch_processes,
        ["soniox.exe"]
    );
    fs::remove_file(&auth).unwrap();
    assert!(!migrate_legacy_storage(&roaming, &local).unwrap());
    assert!(!auth.exists());
    assert_eq!(fs::read(config).unwrap(), input);
    assert_eq!(fs::read(old.join("app.log")).unwrap(), b"old log");
    for id in ["12345", "123x", "１２", "678"] {
        assert_eq!(
            fs::read(old.join(id).join("auth-state.json")).unwrap(),
            blocked
        );
    }
}

#[test]
fn migration_preserves_partial_and_completed_destinations() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let root = dir.path();
    let legacy = root.join("dictation-discord-mute");
    let current = root.join("hushcord");
    for folder in [&legacy, &current] {
        fs::create_dir_all(folder.join("42")).unwrap();
    }
    fs::write(legacy.join("config.toml"), "legacy").unwrap();
    fs::write(legacy.join("42/auth-state.json"), "old").unwrap();
    let auth = current.join("42/auth-state.json");
    fs::write(&auth, "new").unwrap();
    assert!(migrate_legacy_storage(root, root).unwrap());
    assert_eq!(fs::read(&auth).unwrap(), b"new");
    let config = current.join("config.toml");
    fs::write(&config, "current").unwrap();
    assert!(!migrate_legacy_storage(root, root).unwrap());
    assert_eq!(fs::read(config).unwrap(), b"current");
}
