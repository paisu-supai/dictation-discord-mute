use dictation_discord_mute::{
    config::ControlMode,
    soniox::{ProcessWatch, Tail},
    state::*,
};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    process::Command,
};
const START: &str = "[DICTATION]: Recording started event received\n";
const STOP: &str = "[soniox_lib::commands::shortcut::logic] Recording stopped, emitting event\n";
struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    tail: Tail,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let path = dir.path().join("Soniox.log");
        fs::write(&path, "").unwrap();
        let tail = Tail::new(path.clone()).unwrap();
        Self {
            _dir: dir,
            path,
            tail,
        }
    }
    fn append(&mut self, s: impl AsRef<[u8]>, t: u64) -> Option<bool> {
        OpenOptions::new()
            .append(true)
            .open(&self.path)
            .unwrap()
            .write_all(s.as_ref())
            .unwrap();
        self.tail.poll(t).unwrap()
    }
    fn rotate(&self, unread: &str, new: &str) {
        OpenOptions::new()
            .append(true)
            .open(&self.path)
            .unwrap()
            .write_all(unread.as_bytes())
            .unwrap();
        fs::rename(&self.path, self.path.with_extension("old")).unwrap();
        fs::write(&self.path, new).unwrap();
    }
}
#[test]
fn real_log_lines_trigger_on_first_poll() {
    for start in [
        "[...][soniox_lib::commands::shortcut::logic][INFO] Recording started, emitting event...\r\n",
        "[...][webview:...][INFO] [DICTATION]: Recording started event received for app,  Claude\r\n",
    ] {
        let mut f = Fixture::new();
        assert_eq!(f.append(start, 1), Some(true));
        let stop = "[...][soniox_lib::commands::shortcut::logic][INFO] Recording stopped, emitting event...\r\n";
        assert_eq!(f.append(stop, 2), Some(false));
    }
}
#[test]
fn rotation_drains_unread_stop_before_switching_files() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    let mut old = OpenOptions::new().append(true).open(&f.path).unwrap();
    old.write_all(&vec![b'x'; 1 << 20]).unwrap();
    write!(old, "\n{STOP}").unwrap();
    drop(old);
    fs::rename(&f.path, f.path.with_extension("old")).unwrap();
    fs::write(&f.path, "").unwrap();
    assert_eq!(f.tail.poll(500).unwrap(), Some(false));
    assert_eq!(f.append(START, 501), Some(true));
}
#[test]
fn rotation_reports_restart_across_files() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate(STOP, START);
    assert_eq!(f.tail.poll(500).unwrap(), Some(true));
    assert_eq!(f.append(START, 501), None);
}
#[test]
fn rotation_reports_restart_in_old_file() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate(&format!("{STOP}{START}"), "");
    assert_eq!(f.tail.poll(500).unwrap(), Some(true));
    assert_eq!(f.append(START, 501), None);
}
#[test]
fn rotation_reports_restart_in_new_file() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate("", &format!("{STOP}{START}"));
    assert_eq!(f.tail.poll(500).unwrap(), Some(true));
    assert_eq!(f.append(START, 501), None);
}
#[test]
fn rotation_reports_restart_in_new_file_across_chunks() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate("", &format!("{STOP}{}\n{START}", "x".repeat(1 << 20)));
    assert_eq!(f.tail.poll(500).unwrap(), None);
    assert_eq!(f.tail.poll(501).unwrap(), Some(true));
    assert_eq!(f.append(START, 502), None);
}
#[test]
fn rotation_reports_restart_after_last_chunk() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate(STOP, &format!("{}\n{START}", "x".repeat(1 << 20)));
    assert_eq!(f.tail.poll(500).unwrap(), None);
    assert_eq!(f.tail.poll(501).unwrap(), Some(true));
    assert_eq!(f.append(START, 502), None);
}
#[test]
fn rotation_reports_restart_after_truncation_with_stop_in_old_file() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate(STOP, &"x".repeat((1 << 20) + 1));
    assert_eq!(f.tail.poll(500).unwrap(), None);
    fs::write(&f.path, START).unwrap();
    assert_eq!(f.tail.poll(501).unwrap(), Some(true));
    assert_eq!(f.append(START, 502), None);
}
#[test]
fn rotation_reports_restart_after_truncation_with_stop_in_new_file() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate("", &format!("{STOP}{}", "x".repeat(1 << 20)));
    assert_eq!(f.tail.poll(500).unwrap(), None);
    fs::write(&f.path, START).unwrap();
    assert_eq!(f.tail.poll(501).unwrap(), Some(true));
    assert_eq!(f.append(START, 502), None);
}
#[test]
fn rotation_without_stop_keeps_recording() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 499), Some(true));
    f.rotate("", "");
    assert_eq!(f.tail.poll(500).unwrap(), None);
    assert_eq!(f.append(STOP, 501), Some(false));
}
#[test]
fn bdd13_replace_and_utf8() {
    let mut f = Fixture::new();
    assert_eq!(f.append("Recording started, emitting event\n", 1), None);
    assert_eq!(f.append(START, 2), Some(true));
    fs::write(&f.path, b"").unwrap();
    assert_eq!(f.tail.poll(3).unwrap(), None);
    fs::rename(&f.path, f.path.with_extension("old")).unwrap();
    let bytes = "[DICTATION] State: Idle → Connecting\n".as_bytes();
    let cut = bytes.iter().position(|b| *b >= 128).unwrap() + 1;
    fs::write(&f.path, &bytes[..cut]).unwrap();
    assert_eq!(f.tail.poll(510).unwrap(), None);
    assert_eq!(f.append(&bytes[cut..], 515), None);
    assert_eq!(
        f.append("[DICTATION] State: Connecting → Canceled\n", 520),
        Some(false)
    )
}
#[test]
fn bdd14_delayed_cleanup() {
    let mut f = Fixture::new();
    for (s, v) in [
        (START, Some(true)),
        (STOP, Some(false)),
        (START, Some(true)),
        ("released all held keys\nDiscard transcription\n", None),
        (STOP, Some(false)),
    ] {
        assert_eq!(f.append(s, 20), v)
    }
}
#[test]
fn bdd15_fast_restart() {
    let mut f = Fixture::new();
    let mut c = Controller::new(ControlMode::Rpc, 0);
    let voice = |audio| {
        Event::Discord(
            1,
            Update::Voice(DiscordVoiceState::InCall {
                session: VoiceSession {
                    connection_epoch: 1,
                    call_epoch: 1,
                    channel_id: "a".into(),
                },
                audio,
            }),
        )
    };
    c.step(0, voice(AudioState::Unmuted));
    c.step(1, Event::Recording(f.append(START, 1).unwrap()));
    c.step(2, voice(AudioState::Muted));
    c.step(3, Event::Discord(1, Update::Result(RequestId(1), true)));
    let spawn = || {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "no_tests"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut first = spawn();
    let mut watch = ProcessWatch::from_handle(first.as_handle().try_clone_to_owned().unwrap());
    first.wait().unwrap();
    let mut second = spawn();
    OpenOptions::new()
        .append(true)
        .open(&f.path)
        .unwrap()
        .write_all(START.as_bytes())
        .unwrap();
    let on = f.tail.poll_watched(&mut watch, 4).unwrap().unwrap();
    assert!(on);
    assert_eq!(c.step(4, Event::Recording(on)), None);
    assert!(c.capture.recording);
    assert_eq!(f.append(STOP, 5), Some(false));
    assert_eq!(
        c.step(5, Event::Recording(false)),
        Some(Action::SetMute(RequestId(2), false))
    );
    second.wait().unwrap();
}
#[test]
fn bdd23_old_close() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 0), Some(true));
    assert_eq!(f.append("[DICTATION] State: Connected → Closed\n", 1), None);
    assert_eq!(
        f.append(
            "[DICTATION] State: Idle → Connecting\n[DICTATION] State: Connecting → Canceled\n",
            2
        ),
        Some(false)
    )
}
#[test]
fn bdd24_lost_stop() {
    let mut f = Fixture::new();
    assert_eq!(f.append(START, 0), Some(true));
    fs::write(&f.path, "released all held keys\n").unwrap();
    assert_eq!(f.tail.poll(5).unwrap(), Some(false))
}
#[test]
fn bdd25_fold() {
    let mut f = Fixture::new();
    fs::write(&f.path, "x".repeat(80)).unwrap();
    assert_eq!(f.tail.poll(1).unwrap(), None);
    fs::write(&f.path, format!("{START}{}\n{STOP}", "x".repeat(1 << 20))).unwrap();
    assert_eq!(f.tail.poll(2).unwrap(), None);
    assert_eq!(f.tail.poll(3).unwrap(), None);
    assert_eq!(f.append(START, 4), Some(true))
}
use std::os::windows::io::AsHandle;
#[test]
fn startup_and_growth() {
    let mut f = Fixture::new();
    fs::write(&f.path, START).unwrap();
    f.tail = Tail::new(f.path.clone()).unwrap();
    assert_eq!(f.append("x".repeat(64), 1), None);
    assert_eq!(f.append("\n", 2), None);
    assert_eq!(f.append(format!("{}{START}", "z".repeat(65537)), 3), None)
}

#[test]
fn shortcut_and_auxiliary_edges() {
    for start in [
        "[soniox_lib::commands::shortcut::logic] Recording started, emitting event\n",
        "[overlay] placed at (1, 2)\n",
        START,
        "[DICTATION] State: Idle -> Recording\n",
    ] {
        let mut f = Fixture::new();
        assert_eq!(f.append(start, 1), Some(true));
        assert_eq!(f.append(START, 2), None);
        assert_eq!(f.append("Recording stopped, emitting event\n", 3), None);
        assert_eq!(f.append(STOP, 4), Some(false));
    }
}
#[test]
fn bdd14_bdd24_each_cleanup_is_consumed_once() {
    for (end, next) in [
        ("released all held keys\n", "released all held keys\n"),
        ("released all held keys\n", "Discard transcription\n"),
        ("Discard transcription\n", "released all held keys\n"),
        ("Discard transcription\n", "Discard transcription\n"),
    ] {
        let mut f = Fixture::new();
        assert_eq!(
            f.append(format!("{START}{STOP}{START}{end}"), 1),
            Some(true)
        );
        assert_eq!(f.append(next, 2), Some(false));
    }
}
#[test]
fn short_regrowth_and_bdd29_same_batch() {
    let mut f = Fixture::new();
    assert_eq!(f.append("short prefix\n", 0), None);
    fs::write(&f.path, START).unwrap();
    assert_eq!(f.tail.poll(1).unwrap(), Some(true));
    let mut c = Controller::new(ControlMode::Rpc, 0);
    let voice = |audio| {
        Event::Discord(
            1,
            Update::Voice(DiscordVoiceState::InCall {
                session: VoiceSession {
                    channel_id: "x".into(),
                    connection_epoch: 1,
                    call_epoch: 1,
                },
                audio,
            }),
        )
    };
    c.step(1, voice(AudioState::Muted));
    c.step(1, Event::Recording(true));
    assert_eq!(c.step(2, voice(AudioState::Unmuted)), None);
    fs::write(&f.path, format!("new\n{STOP}{START}")).unwrap();
    assert_eq!(f.tail.poll(3).unwrap(), None);
    let next = f.append(format!("{STOP}{START}"), 4).unwrap();
    assert_eq!(
        c.step(4, Event::Recording(next)),
        Some(Action::SetMute(RequestId(1), true))
    );
}
