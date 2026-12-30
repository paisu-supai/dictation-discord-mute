use dictation_discord_mute::{
    config::Config,
    logging::{Log, Status},
    wincred::Secret,
};
use std::fs;
#[test]
fn config_round_trip_and_invalid_reload() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let root = dir.path();
    let path = root.join("config.toml");
    let mut c = Config::load(&path, root).unwrap();
    assert!(c.discord_rpc.client_id.is_empty());
    assert_eq!(c.keybind.vk(), Some(0x87));
    assert_eq!((c.soniox.poll_interval_ms, c.unmute_delay_ms), (15, 100));
    c.discord_rpc.client_id = "123".into();
    c.unmute_delay_ms = 0;
    let valid = toml::to_string(&c).unwrap();
    fs::write(&path, &valid).unwrap();
    assert_eq!(Config::load(&path, root).unwrap().unmute_delay_ms, 0);
    for invalid in [
        valid.replace("= 15", "= 9"),
        valid.replace("= 0", "= 5001"),
        valid.replace("F24", "F25"),
        valid.replace("123", "12a"),
        format!("unknown=true\n{valid}"),
    ] {
        fs::write(&path, &invalid).unwrap();
        assert!(Config::load(&path, root).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid)
    }
}
#[test]
fn omitted_or_empty_log_path_uses_local_default() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let root = dir.path();
    let path = root.join("config.toml");
    let mut cfg = Config::load(&path, root).unwrap();
    let expected = root.join(r"com.soniox.sonioxdesktop\logs\Soniox.log");
    cfg.soniox.log_path.clear();
    let empty = toml::to_string(&cfg).unwrap();
    let omitted = empty.replace("log_path = \"\"", "");
    assert!(!omitted.contains("log_path"));
    for input in [omitted, empty] {
        fs::write(&path, input).unwrap();
        assert_eq!(Config::load(&path, root).unwrap().soniox.log_path, expected);
    }
    for invalid in ["relative.log", "C:\\bad\0path.log"] {
        cfg.soniox.log_path = invalid.into();
        fs::write(&path, toml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(
            Config::load(&path, root).err().unwrap().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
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
