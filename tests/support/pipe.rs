use crate::{
    config::{Config, ControlMode},
    discord_rpc::Rpc,
    logging::Log,
    pipe::{Pipe, frame},
    state::*,
    wasapi::{Change, Key, Origin, RecordingReport, WasapiTracker},
    wide,
    wincred::Secret,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Storage::FileSystem::PIPE_ACCESS_DUPLEX, System::Pipes::*,
};
const WAIT: Duration = Duration::from_secs(4);
fn pair() -> (File, Pipe) {
    let name = format!(r"\\.\pipe\dictation-test-{:x}", getrandom::u64().unwrap());
    let h = unsafe {
        CreateNamedPipeW(
            wide(&name).as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            1000,
            null(),
        )
    };
    assert_ne!(h, INVALID_HANDLE_VALUE);
    let file = unsafe { File::from_raw_handle(h) };
    let p = Pipe::connect(&name).unwrap();
    assert!(unsafe {
        ConnectNamedPipe(h, null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED
    });
    (file, p)
}
fn available(f: &File) -> usize {
    let mut n = 0;
    assert_ne!(
        unsafe {
            PeekNamedPipe(
                f.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut n,
                null_mut(),
            )
        },
        0
    );
    n as usize
}
fn read(f: &mut File, op: u32) -> Vec<u8> {
    let start = Instant::now();
    while available(f) < 8 {
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(1))
    }
    let mut buf = [0; 8];
    f.read_exact(&mut buf).unwrap();
    assert_eq!(&buf[..4], &op.to_le_bytes());
    let mut body = vec![0; u32::from_le_bytes(buf[4..].try_into().unwrap()) as usize];
    f.read_exact(&mut body).unwrap();
    body
}
#[test]
fn bdd10_split_and_merged() {
    let (mut f, p) = pair();
    let bytes = [frame(1, b"hello"), frame(1, b"world")].concat();
    for chunk in [&bytes[..3], &bytes[3..10], &bytes[10..]] {
        f.write_all(chunk).unwrap();
        f.sync_all().unwrap()
    }
    for body in [b"hello", b"world"] {
        assert_eq!(p.rx.recv_timeout(WAIT).unwrap(), body)
    }
}
#[test]
fn bdd11_ping() {
    let (mut f, p) = pair();
    for cmd in ["AUTHORIZE", "SET_VOICE_SETTINGS"] {
        p.send(1, cmd.as_bytes()).unwrap();
        assert_eq!(read(&mut f, 1), cmd.as_bytes());
        f.write_all(&frame(3, b"\0same\xff")).unwrap();
        assert_eq!(read(&mut f, 4), b"\0same\xff")
    }
}
#[test]
fn bdd12_cancel_pending() {
    let (_f, p) = pair();
    p.send(1, &vec![1; 1 << 20]).unwrap();
    p.pending_write.recv_timeout(WAIT).unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        drop(p);
        tx.send(()).unwrap()
    });
    rx.recv_timeout(WAIT).unwrap()
}
#[test]
fn reject_oversized_and_close() {
    for header in [
        frame(2, b""),
        [1u32.to_le_bytes(), 1048577u32.to_le_bytes()].concat(),
    ] {
        let (mut f, p) = pair();
        f.write_all(&header).unwrap();
        assert_eq!(
            p.rx.recv_timeout(WAIT),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        )
    }
}
struct Harness {
    rpc: Rpc,
    output: std::sync::mpsc::Receiver<String>,
    f: File,
    c: Controller,
    tracker: WasapiTracker,
    report: RecordingReport,
    dir: tempfile::TempDir,
}
impl Harness {
    fn new(settings: Value) -> Self {
        let (mut f, p) = pair();
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let mut rpc = Rpc::new("1".into(), ControlMode::Rpc, dir.path().into())
            .with_access(Secret::parse(b"mock").unwrap(), 999999);
        let (tx, output) = std::sync::mpsc::channel();
        rpc.probe(move |line| tx.send(line).unwrap());
        rpc.attach(p, 0).unwrap();
        read(&mut f, 0);
        let mut h = Self {
            rpc,
            output,
            f,
            c: Controller::new(ControlMode::Rpc, 100),
            dir,
            tracker: WasapiTracker::default(),
            report: RecordingReport::default(),
        };
        h.sync(settings);
        h
    }
    fn sync(&mut self, settings: Value) {
        let h = self;
        h.send(json!({"cmd":"DISPATCH","evt":"READY"}));
        h.reply(
            "AUTHENTICATE",
            json!({"scopes":["rpc","rpc.voice.read","rpc.voice.write"]}),
        );
        h.reply("SUBSCRIBE", json!({}));
        h.reply("SUBSCRIBE", json!({}));
        h.reply("GET_SELECTED_VOICE_CHANNEL", json!({"id":"x"}));
        h.reply("GET_VOICE_SETTINGS", settings);
        h.wait(|h| matches!(h.c.voice, DiscordVoiceState::InCall { .. }));
    }
    fn apply(&mut self, t: u64, e: Event) {
        if let Some(a) = self.c.step(t, e) {
            self.rpc.action(a, t, || panic!()).unwrap()
        }
    }
    fn wait(&mut self, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < WAIT);
            if let Some(u) = self.rpc.poll(5, self.c.epoch, false).unwrap() {
                self.apply(5, Event::Discord(self.c.epoch, u))
            }
            thread::sleep(Duration::from_millis(1))
        }
    }
    fn send(&mut self, v: Value) {
        self.f
            .write_all(&frame(1, &serde_json::to_vec(&v).unwrap()))
            .unwrap()
    }
    fn request(&mut self, cmd: &str) -> Value {
        self.wait(|h| available(&h.f) >= 8);
        let req: Value = serde_json::from_slice(&read(&mut self.f, 1)).unwrap();
        assert_eq!(req["cmd"], cmd);
        req
    }
    fn reply(&mut self, cmd: &str, data: Value) {
        let req = self.request(cmd);
        self.send(json!({"cmd":cmd,"nonce":req["nonce"],"data":data}))
    }
    fn batch(&mut self, changes: &[(Origin, bool)]) -> DetectorEvent {
        let event =
            self.tracker.batch(changes.iter().map(|&(origin, on)| {
                Change::Session(Key("mic".into(), "session".into()), origin, on)
            }));
        self.report.observe(event);
        self.report
            .update(Instant::now(), Some(self.tracker.recording()))
            .unwrap()
    }
    fn recording(&mut self, t: u64, on: bool) {
        let origin = if on { Origin::Created } else { Origin::State };
        let event = self.batch(&[(origin, on)]);
        assert_eq!(
            event,
            if on {
                DetectorEvent::Started
            } else {
                DetectorEvent::Stopped
            }
        );
        self.apply(t, event.into());
    }
    fn change(&mut self, on: bool) {
        let req = self.request("SET_VOICE_SETTINGS");
        assert_eq!(req["args"]["mute"], on);
        let data = json!({"mute":on,"deaf":false});
        self.send(json!({"cmd":"DISPATCH","evt":"VOICE_SETTINGS_UPDATE","data":data}));
        self.send(json!({"cmd":"SET_VOICE_SETTINGS","nonce":req["nonce"],"data":data}));
    }
}
#[test]
fn bdd01_bdd06_bdd09_wasapi_to_pipe() {
    let mut h = Harness::new(json!({"mute":false,"deaf":false}));
    h.recording(2, true);
    h.change(true);
    h.wait(|h| matches!(h.c.ownership, MuteOwnership::Owned { .. }));
    let stages = h.output.try_iter().collect::<Vec<_>>().join("\n");
    assert!(stages.contains("SET_VOICE_SETTINGS ok"));
    assert!(stages.contains("VOICE_SETTINGS_UPDATE ok"));
    h.recording(10, false);
    h.recording(40, true);
    h.apply(120, Event::Tick);
    assert!(matches!(h.c.ownership, MuteOwnership::Owned { .. }));
    h.recording(130, false);
    h.apply(229, Event::Tick);
    assert!(matches!(h.c.ownership, MuteOwnership::PendingUnmute { .. }));
    h.apply(230, Event::Tick);
    h.change(false);
    h.wait(|h| h.c.ownership == MuteOwnership::None);
    assert_eq!(available(&h.f), 0)
}
#[test]
fn bdd02_existing_mute() {
    for deaf in [true, false] {
        let mut h = Harness::new(json!({"mute":true,"deaf":deaf}));
        h.recording(2, true);
        h.recording(3, false);
        h.apply(200, Event::Tick);
        assert_eq!(h.c.ownership, MuteOwnership::None);
        assert_eq!(available(&h.f), 0)
    }
}
#[test]
fn bdd03_stop_before_response() {
    let mut h = Harness::new(json!({"mute":false,"deaf":false}));
    h.recording(2, true);
    h.recording(3, false);
    h.change(true);
    h.change(false);
    h.wait(|h| h.c.ownership == MuteOwnership::None)
}
#[test]
fn bdd18_no_secret_in_diagnostics() {
    let mut h = Harness::new(json!({"mute":false,"deaf":false}));
    h.recording(2, true);
    let req = h.request("SET_VOICE_SETTINGS");
    let secret = "secret-do-not-log";
    h.send(json!({"evt":"ERROR","cmd":req["cmd"],"nonce":req["nonce"],"data":{"message":secret}}));
    h.wait(|h| h.c.warning);
    let root = h.dir.path();
    let mut log = Log::new(root.join("app.log"));
    assert!(log.record_warning(&mut h.c));
    let output = h.output.try_iter().collect::<Vec<_>>().join("\n");
    for stage in [
        "READY ok",
        "AUTHENTICATE ok",
        "SUBSCRIBE ok",
        "SET_VOICE_SETTINGS failed",
    ] {
        assert!(output.contains(stage));
    }
    assert!(output.lines().all(|line| line.ends_with(" ms")));
    assert!(!output.contains(secret));
    assert!(!output.contains("mock"));
    assert!(
        fs::read_to_string(root.join("app.log"))
            .unwrap()
            .contains("RestoreUnconfirmed")
    );
    Config::load(&root.join("config.toml")).unwrap();
    for entry in fs::read_dir(root).unwrap() {
        assert!(
            !fs::read_to_string(entry.unwrap().path())
                .unwrap()
                .contains(secret)
        )
    }
}
#[test]
fn bdd08_delayed_reply_after_reconnect() {
    let settings = json!({"mute":false,"deaf":false});
    let mut h = Harness::new(settings.clone());
    h.recording(2, true);
    let previous = h.request("SET_VOICE_SETTINGS");
    h.rpc.reset(3, false);
    h.apply(3, Event::Discord(1, Update::Disconnected));
    let (mut f, p) = pair();
    h.rpc.attach(p, 4).unwrap();
    read(&mut f, 0);
    h.f = f;
    h.sync(settings);
    assert!(
        h.output
            .try_iter()
            .any(|line| line.starts_with("reconnect ok"))
    );
    let current = h.request("SET_VOICE_SETTINGS");
    assert_ne!(current["nonce"], previous["nonce"]);
    let muted = json!({"mute":true,"deaf":false});
    h.send(json!({"cmd":"SET_VOICE_SETTINGS","nonce":previous["nonce"],"data":muted}));
    h.send(json!({"cmd":"DISPATCH","evt":"VOICE_SETTINGS_UPDATE","data":muted}));
    h.wait(|h| {
        matches!(
            h.c.voice,
            DiscordVoiceState::InCall {
                audio: AudioState::Muted,
                ..
            }
        )
    });
    assert!(matches!(
        h.c.ownership,
        MuteOwnership::Acquiring { acked: false, .. }
    ));
    h.send(json!({"cmd":"SET_VOICE_SETTINGS","nonce":current["nonce"],"data":muted}));
    h.wait(|h| matches!(h.c.ownership, MuteOwnership::Owned { .. }))
}
#[test]
fn pending_authorize_keeps_auth_busy_for_120_seconds() {
    let mut h = Harness::new(json!({"mute":false,"deaf":false}));
    assert!(!h.rpc.auth_busy());
    h.rpc.reset(2, true);
    let (mut f, p) = pair();
    h.rpc.attach(p, 3).unwrap();
    read(&mut f, 0);
    h.f = f;
    h.send(json!({"cmd":"DISPATCH","evt":"READY"}));
    h.request("AUTHORIZE");
    assert!(!h.rpc.auth.busy());
    assert!(h.rpc.poll(120004, h.c.epoch, false).is_ok());
    assert!(h.rpc.authorizing() && h.rpc.auth_busy());
    assert!(h.rpc.poll(120005, h.c.epoch, false).is_err());
    h.rpc.reset(120005, false);
    assert!(!h.rpc.authorizing() && !h.rpc.auth_busy());
}

#[test]
fn bdd11_during_pkce() {
    let mut h = Harness::new(json!({"mute":false,"deaf":false}));
    h.rpc.reset(2, true);
    let (mut f, p) = pair();
    h.rpc.attach(p, 3).unwrap();
    read(&mut f, 0);
    h.f = f;
    h.send(json!({"cmd":"DISPATCH","evt":"READY"}));
    let req = h.request("AUTHORIZE");
    assert_eq!(req["args"]["code_challenge_method"], "S256");
    assert_eq!(req["args"]["code_challenge"].as_str().unwrap().len(), 43);
    h.f.write_all(&frame(3, b"ping")).unwrap();
    assert_eq!(read(&mut h.f, 4), b"ping")
}

#[test]
fn bdd27_offline_backoff_reconnect_without_authorize() {
    let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
    let mut rpc = Rpc::new("42".into(), ControlMode::Rpc, dir.path().into());
    crate::auth::offline_then_success(&mut rpc.auth);
    for (epoch, now) in [(1, 0), (2, 500), (3, 1500)] {
        let (mut f, p) = pair();
        rpc.pipes.push_back(p);
        if now > 0 {
            assert!(rpc.poll(now - 1, epoch, true).unwrap().is_none());
            assert!(!rpc.connected());
        }
        rpc.poll(now, epoch, true).unwrap();
        read(&mut f, 0);
        f.write_all(&frame(1, br#"{"cmd":"DISPATCH","evt":"READY"}"#))
            .unwrap();
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < WAIT);
            if let Err(e) = rpc.poll(now, epoch, true) {
                assert!(epoch < 3);
                assert_eq!(e, crate::auth::Failure::Retry);
                rpc.fail(now, e);
                assert!(!rpc.needs_login && !rpc.auth.blocked);
                break;
            }
            if available(&f) >= 8 {
                let request: Value = serde_json::from_slice(&read(&mut f, 1)).unwrap();
                assert_eq!(request["cmd"], "AUTHENTICATE");
                assert_eq!(epoch, 3);
                assert_eq!(request["args"]["access_token"], "mock");
                assert_eq!(rpc.auth.saved.as_ref().unwrap().0.as_str(), "rotated");
                assert!(!dir.path().join("42/auth-state.json").exists());
                break;
            }
            thread::yield_now();
        }
    }
}

#[test]
fn bdd26_shutdown_restores_and_waits_for_save() {
    let mut h = Harness::new(json!({"mute":false,"deaf":false}));
    h.recording(1, true);
    h.change(true);
    h.wait(|h| matches!(h.c.ownership, MuteOwnership::Owned { .. }));
    let (tx, rx) = std::sync::mpsc::channel();
    crate::auth::pending_save(&mut h.rpc.auth, rx);
    let mut f = h.f;
    let server = thread::spawn(move || {
        let req: Value = serde_json::from_slice(&read(&mut f, 1)).unwrap();
        assert_eq!(req["cmd"], "SET_VOICE_SETTINGS");
        assert_eq!(req["args"]["mute"], false);
        let data = json!({"mute":false,"deaf":false});
        f.write_all(&frame(
            1,
            &serde_json::to_vec(
                &json!({"cmd":"DISPATCH","evt":"VOICE_SETTINGS_UPDATE","data":data}),
            )
            .unwrap(),
        ))
        .unwrap();
        let mut b = [0];
        assert!(matches!(f.read(&mut b), Ok(0) | Err(_)));
        tx.send(()).unwrap();
    });
    h.rpc.shutdown(&mut h.c, 10, || panic!());
    server.join().unwrap();
    assert!(h.c.shutdown && !h.c.warning);
    assert_eq!(h.c.ownership, MuteOwnership::None);
    assert_eq!(h.rpc.auth.saved.unwrap().0.as_str(), "rotated");
    assert!(!h.dir.path().join("1/auth-state.json").exists());
}

#[test]
fn bdd29_owned_manual_unmute_then_same_batch_restart() {
    let mut h = Harness::new(json!({"mute":false,"deaf":false}));
    h.recording(1, true);
    h.change(true);
    h.wait(|h| matches!(h.c.ownership, MuteOwnership::Owned { .. }));
    h.send(
        json!({"cmd":"DISPATCH","evt":"VOICE_SETTINGS_UPDATE","data":{"mute":false,"deaf":false}}),
    );
    h.wait(|h| h.c.ownership == MuteOwnership::None);
    assert_eq!(available(&h.f), 0);
    let restart = h.batch(&[(Origin::State, false), (Origin::State, true)]);
    assert_eq!(restart, DetectorEvent::Restarted);
    h.apply(10, restart.into());
    h.change(true);
    h.wait(|h| matches!(h.c.ownership, MuteOwnership::Owned { .. }));
}
