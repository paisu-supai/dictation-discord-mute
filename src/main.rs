#![windows_subsystem = "windows"]
pub mod autostart;
mod detector;
mod integrity;
mod settings_ui;
mod tray;
use detector::Detector;
use hushcord::{
    config::{Config, config_path, migrate_legacy_storage},
    discord_rpc::Rpc,
    i18n::{Text, system_lang},
    keybind,
    logging::{Log, Status},
    state::*,
};
use std::{
    env, fs,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tray::{ApplyState, Menu, Reason};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{Console::*, Threading::*},
    },
    core::w,
};

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let lang = system_lang();
    if env::args_os().any(|x| x == "--probe-wasapi") {
        if let Err(error) = detector::probe(env::args_os().any(|x| x == "--json")) {
            eprintln!("{error}");
            std::process::exit(1)
        }
        return;
    }
    let probe = env::args_os().any(|x| x == "--probe-rpc");
    if probe {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    let check = env::args_os().any(|x| x == "--check-integrity");
    if !integrity::medium() {
        if !check {
            tray::message(lang.text(Text::Integrity))
        }
        std::process::exit(1)
    }
    if check {
        return;
    }
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, w!("Local\\HushCordSingleInstance"));
        if mutex.is_null() {
            tray::message(tray::tr(
                "単一起動を確認できません。",
                "Could not create the instance mutex.",
            ));
            return;
        }
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        let _instance = OwnedHandle::from_raw_handle(mutex);
        if existing {
            if !probe {
                tray::show_existing();
            }
            return;
        }
        if run(probe).is_err() {
            if probe {
                eprintln!("{}", lang.text(Text::StartupFailed));
                std::process::exit(1);
            }
            tray::message(lang.text(Text::StartupFailed))
        }
    }
}
fn open(path: &Path) {
    let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
}
fn run(probe: bool) -> std::io::Result<()> {
    let local = PathBuf::from(env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?);
    let root = local.join("hushcord");
    fs::create_dir_all(&root)?;
    let roaming = PathBuf::from(env::var_os("APPDATA").ok_or(std::io::ErrorKind::NotFound)?);
    let path = config_path(&roaming);
    let log_path = root.join("app.log");
    let mut log = Log::new(log_path.clone());
    log.write(Status::Starting);
    let (mut cfg, mut detector, mut recovery) = startup(&roaming, &local, probe, Detector::new)?;
    if probe && cfg.discord_rpc.client_id.is_empty() {
        println!("Configure discord_rpc.client_id first.");
        return Ok(());
    }
    let setup = cfg.discord_rpc.client_id.is_empty();
    let (menu, window) = tray::start(path.clone(), recovery, setup, probe);
    let (tx, commands) = mpsc::channel();
    if probe {
        println!(
            "Probe: In a private call type mute, release, disconnect (inspect Discord), reconnect, login or quit."
        );
        thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
            let _ = tx.send("quit".into());
        });
    }
    let mut paused = false;
    let mut exiting = false;
    let mut warning = false;
    let start = Instant::now();
    let mut login_pending = false;
    while !exiting {
        let mut rpc = Rpc::new(cfg.discord_rpc.client_id.clone(), cfg.mode, root.clone());
        if probe {
            rpc.probe(|line| println!("{line}"));
        }
        let mut state = Controller::new(cfg.mode, cfg.unmute_delay_ms);
        state.paused = paused;

        let mut last = None;
        let mut offline = false;
        let mut reload_pending = None;

        loop {
            let now = start.elapsed().as_millis() as u64;
            let mut event = Event::Tick;
            {
                let mut choice = menu.try_recv().ok();
                if probe && let Ok(line) = commands.try_recv() {
                    match line.trim() {
                        "mute"
                            if !state.capture.recording
                                && matches!(
                                    state.voice,
                                    DiscordVoiceState::InCall {
                                        audio: AudioState::Unmuted,
                                        ..
                                    }
                                ) =>
                        {
                            event = Event::Recording(true)
                        }
                        "release" => event = Event::Recording(false),
                        "disconnect" | "reconnect" => {
                            offline = line.trim() == "disconnect";
                            rpc.reset(now, false);
                            event = Event::Discord(state.epoch, Update::Disconnected);
                            state.capture.recording = false;
                            println!("Inspect Discord mute and the call now.")
                        }
                        "quit" => choice = Some(Menu::Exit),
                        "login" => choice = Some(Menu::Login),
                        _ => println!("Ignored. Mute requires a confirmed unmuted call."),
                    }
                }
                if let Some(m) = choice {
                    match m {
                        Menu::Exit => {
                            exiting = true;
                        }
                        Menu::Config => open(&path),
                        Menu::Log => open(&log_path),
                        Menu::Pause => {
                            paused = !paused;
                            event = Event::Pause(paused)
                        }
                        Menu::Wake => {
                            detector.wake();
                            rpc.reset(now, false);
                            event = Event::Discord(state.epoch, Update::Disconnected)
                        }
                        Menu::Reload(generation) => reload_pending = Some(generation),
                        Menu::Login => login_pending = true,
                    }
                }
            }
            let mut apply = |e: Event, c: &mut Controller, r: &mut Rpc| {
                if let Some(a) = c.step(now, e) {
                    if probe {
                        println!("Request {a:?}")
                    }
                    if r.action(a, now, || keybind::toggle(cfg.keybind.vk().unwrap()))
                        .is_err()
                    {
                        log.write(Status::CommandError);
                        if let Action::SetMute(id, ..) = a {
                            c.step(now, Event::Discord(c.epoch, Update::Result(id, false)));
                        }
                    }
                }
            };
            if exiting {
                rpc.shutdown(&mut state, now, || {
                    keybind::toggle(cfg.keybind.vk().unwrap())
                });
                if state.warning {
                    log.write(Status::RestoreUnconfirmed);
                }
                break;
            }
            if !offline && recovery.is_none() {
                for _ in 0..32 {
                    match rpc.poll(now, state.epoch, state.idle()) {
                        Ok(Some(u)) => apply(Event::Discord(state.epoch, u), &mut state, &mut rpc),
                        Ok(None) => break,
                        Err(e) => {
                            rpc.fail(now, e);
                            apply(
                                Event::Discord(state.epoch, Update::Disconnected),
                                &mut state,
                                &mut rpc,
                            );
                            break;
                        }
                    }
                }
            }
            if !matches!(event, Event::Tick) {
                apply(event, &mut state, &mut rpc);
            }
            for change in detector.poll() {
                apply(change.into(), &mut state, &mut rpc);
            }
            apply(Event::Tick, &mut state, &mut rpc);
            if take_login(&mut login_pending, &state) {
                rpc.auth.discard();
                rpc.reset(now, true);
                apply(
                    Event::Discord(state.epoch, Update::Disconnected),
                    &mut state,
                    &mut rpc,
                );
            }
            use Status::*;
            warning |= log.record_warning(&mut state);
            let status = if recovery.is_some() {
                InvalidConfig
            } else if cfg.discord_rpc.client_id.is_empty() {
                Setup
            } else if rpc.needs_login {
                Reauthorize
            } else if state.paused {
                Paused
            } else if matches!(
                state.ownership,
                MuteOwnership::Owned { .. } | MuteOwnership::PendingUnmute { .. }
            ) {
                Muted
            } else if state.capture.recording {
                Recording
            } else if state.voice == DiscordVoiceState::Unknown {
                Waiting
            } else {
                Ready
            };
            tray::status(
                status,
                state.paused,
                warning,
                rpc.authorizing(),
                login_pending,
            );
            if last != Some(status) {
                log.write(status);

                last = Some(status);
            }
            if probe {
                let snapshot = (&state.voice, &state.ownership, status);
                probe_report(snapshot)
            }
            if let Some(generation) = reload_pending {
                let reason = pending_reason(&state, rpc.auth_busy());
                tray::publish(ApplyState::Pending { generation, reason }, recovery);
                if reason == Reason::Applying {
                    reload_pending = None;
                    let mut message = system_lang().text(Text::InvalidConfig);
                    if let Ok(next) = Config::load_existing(&path) {
                        match apply_config(&mut cfg, &mut detector, &mut recovery, next) {
                            Ok(()) => {
                                tray::publish(ApplyState::Applied { generation }, recovery);
                                break;
                            }
                            Err(error) => message = error,
                        }
                    }
                    log.write(Status::InvalidConfig);
                    tray::publish(
                        ApplyState::Failed {
                            generation,
                            message,
                        },
                        recovery,
                    );
                }
            }
            thread::sleep(Duration::from_millis(5))
        }
    }
    tray::finish();
    let _ = window.join();
    Ok(())
}
fn probe_report((voice, ownership, status): (&DiscordVoiceState, &MuteOwnership, Status)) {
    use std::sync::Mutex;
    static LAST: Mutex<String> = Mutex::new(String::new());
    let audio = match voice {
        DiscordVoiceState::Unknown => "unknown",
        DiscordVoiceState::NotInCall => "not in call",
        DiscordVoiceState::InCall { audio, .. } => match audio {
            AudioState::Muted => "muted",
            AudioState::Unmuted => "unmuted",
            AudioState::Deafened => "deafened",
        },
    };
    let text = format!(
        "{status:?}: {audio}, confirmed ownership={}",
        matches!(ownership, MuteOwnership::Owned { .. })
    );
    let mut last = LAST.lock().unwrap();
    if *last != text {
        println!("{text}");
        *last = text
    }
}

fn startup(
    roaming: &Path,
    local: &Path,
    probe: bool,
    create: impl FnOnce(&Config, bool) -> std::io::Result<Detector>,
) -> std::io::Result<(Config, Detector, Option<Text>)> {
    if let Err(error) = migrate_legacy_storage(roaming, local) {
        if probe {
            return Err(error);
        }
        return Ok((
            Config::default(),
            Detector::inactive(false),
            Some(Text::StartupFailed),
        ));
    }
    let cfg = match Config::load(&config_path(roaming)) {
        Ok(cfg) => cfg,
        Err(_) if !probe => {
            return Ok((
                Config::default(),
                Detector::inactive(false),
                Some(Text::InvalidConfig),
            ));
        }
        Err(e) => return Err(e),
    };
    match create(&cfg, probe) {
        Ok(detector) => Ok((cfg, detector, None)),
        Err(_) if !probe => Ok((cfg, Detector::inactive(false), Some(Text::StartupFailed))),
        Err(e) => Err(e),
    }
}

fn apply_config(
    cfg: &mut Config,
    detector: &mut Detector,
    recovery: &mut Option<Text>,
    next: Config,
) -> Result<(), &'static str> {
    apply_config_with(cfg, recovery, next, |next| detector.reload(next))
}

fn apply_config_with(
    cfg: &mut Config,
    recovery: &mut Option<Text>,
    next: Config,
    reload: impl FnOnce(&Config) -> std::io::Result<()>,
) -> Result<(), &'static str> {
    reload(&next).map_err(|_| {
        if recovery.is_some() {
            system_lang().text(Text::StartupFailed)
        } else {
            tray::tr(
                "保存済み・旧設定で稼働中。再試行できます。",
                "Saved. Using previous settings. Retry when ready.",
            )
        }
    })?;
    *cfg = next;
    *recovery = None;
    Ok(())
}

fn take_login(pending: &mut bool, state: &Controller) -> bool {
    state.idle() && std::mem::take(pending)
}
fn pending_reason(state: &Controller, auth_busy: bool) -> Reason {
    if !state.idle() {
        Reason::Recording
    } else if auth_busy {
        Reason::Authorizing
    } else {
        Reason::Applying
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushcord::config::ControlMode;
    #[test]
    fn login_waits_through_recording_and_owned_mute() {
        let mut state = Controller::new(ControlMode::Rpc, 100);
        let mut pending = true;
        state.capture.recording = true;
        assert!(!take_login(&mut pending, &state));
        assert!(!state.paused);
        assert_eq!(pending_reason(&state, false), Reason::Recording);
        state.capture.recording = false;
        state.ownership = MuteOwnership::Owned {
            session: VoiceSession {
                connection_epoch: 0,
                channel_id: "test".into(),
                call_epoch: 0,
            },
        };
        assert!(!take_login(&mut pending, &state));
        state.ownership = MuteOwnership::None;
        assert!(take_login(&mut pending, &state));
        assert!(!take_login(&mut pending, &state));
    }
    #[test]
    fn reload_never_bypasses_pending_authorize() {
        let state = Controller::new(ControlMode::Rpc, 100);
        assert_eq!(pending_reason(&state, true), Reason::Authorizing);
        assert_eq!(pending_reason(&state, false), Reason::Applying);
    }
    #[test]
    fn failed_apply_keeps_rpc_polling_and_preserves_startup_recovery() {
        for reason in [None, Some(Text::InvalidConfig), Some(Text::StartupFailed)] {
            let mut cfg = Config::default();
            let mut recovery = reason;
            let next = Config {
                unmute_delay_ms: 700,
                ..Config::default()
            };
            assert!(
                apply_config_with(&mut cfg, &mut recovery, next, |_| Err(
                    std::io::Error::other("device")
                ))
                .is_err()
            );
            assert_eq!(recovery, reason);
            assert_eq!(cfg.unmute_delay_ms, 100);
        }
    }

    #[test]
    fn successful_apply_clears_recovery_and_discards_stale_events() {
        for reason in [None, Some(Text::StartupFailed)] {
            let mut cfg = Config::default();
            let mut recovery = reason;
            let mut detector = if reason.is_some() {
                Detector::inactive(true)
            } else {
                Detector::new(&cfg, true).unwrap()
            };
            detector.enqueue(DetectorEvent::Stopped);
            let next = Config {
                unmute_delay_ms: 700,
                ..Config::default()
            };
            apply_config(&mut cfg, &mut detector, &mut recovery, next).unwrap();
            assert_eq!(cfg.unmute_delay_ms, 700);
            assert_eq!(recovery, None);
            assert!(detector.poll().next().is_none());
        }
    }
    #[test]
    fn recovery_preserves_corrupt_and_unstartable_settings() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        let path = config_path(root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "broken = [").unwrap();
        let (_, _, reason) = startup(root, root, false, |_, _| panic!()).unwrap();
        assert_eq!(reason, Some(Text::InvalidConfig));
        assert_eq!(fs::read_to_string(&path).unwrap(), "broken = [");
        assert!(startup(root, root, true, |_, _| panic!()).is_err());
        Config::default().save(&path).unwrap();
        let original = fs::read(&path).unwrap();
        let (_, _, reason) = startup(root, root, false, |_, _| {
            Err(std::io::Error::other("device"))
        })
        .unwrap();
        assert_eq!(reason, Some(Text::StartupFailed));
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn failed_migration_leaves_config_absent_for_retry() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        let legacy = root.join("dictation-discord-mute");
        fs::create_dir_all(legacy.join("42")).unwrap();
        fs::write(legacy.join("config.toml"), "broken = [").unwrap();
        fs::write(legacy.join("42/auth-state.json"), "blocked").unwrap();
        let obstruction = root.join("hushcord/42");
        fs::create_dir_all(root.join("hushcord")).unwrap();
        fs::write(&obstruction, "keep").unwrap();
        let (_, _, reason) = startup(root, root, false, |_, _| panic!()).unwrap();
        assert_eq!(reason, Some(Text::StartupFailed));
        assert!(startup(root, root, true, |_, _| panic!()).is_err());
        assert!(Config::load_existing(&config_path(root)).is_err());
        assert!(!config_path(root).exists());
        assert_eq!(fs::read(&obstruction).unwrap(), b"keep");
        fs::remove_file(obstruction).unwrap();
        let (_, _, reason) = startup(root, root, false, |_, _| panic!()).unwrap();
        assert_eq!(reason, Some(Text::InvalidConfig));
        assert_eq!(fs::read(config_path(root)).unwrap(), b"broken = [");
    }
}
