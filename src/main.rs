#![windows_subsystem = "windows"]
mod autostart;
mod integrity;
mod tray;
use dictation_discord_mute::{
    config::Config,
    discord_rpc::Rpc,
    keybind,
    logging::{Log, Status},
    soniox::{ProcessWatch, Tail},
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
use tray::Menu;
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{Console::*, Threading::*},
    },
    core::w,
};

fn main() {
    let probe = env::args_os().any(|x| x == "--probe-rpc");
    if probe {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    let check = env::args_os().any(|x| x == "--check-integrity");
    if !integrity::medium() {
        if !check {
            tray::message(
                "Medium 以上の整合性レベルが必要です。install-local.ps1 で配備してください。",
            )
        }
        std::process::exit(1)
    }
    if check {
        return;
    }
    unsafe {
        let mutex = CreateMutexW(
            std::ptr::null(),
            0,
            w!("Local\\DictationDiscordMuteSingleInstance"),
        );
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        let instance = (!mutex.is_null()).then(|| OwnedHandle::from_raw_handle(mutex));
        if instance.is_none() || existing {
            tray::message("起動済み、または単一起動を確認できません。");
            return;
        }
        if run(probe).is_err() {
            tray::message("設定ファイルまたは保存先を確認してください。")
        }
    }
}
fn open(path: &Path) {
    let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
}
fn run(probe: bool) -> std::io::Result<()> {
    let local = PathBuf::from(env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?);
    let root = local.join("dictation-discord-mute");
    fs::create_dir_all(&root)?;
    let path = PathBuf::from(env::var_os("APPDATA").ok_or(std::io::ErrorKind::NotFound)?)
        .join(r"dictation-discord-mute\config.toml");
    let log_path = root.join("app.log");
    let mut log = Log::new(log_path.clone());
    log.write(Status::Starting);
    let mut cfg = Config::load(&path, &local)?;
    if probe && cfg.discord_rpc.client_id.is_empty() {
        println!("Configure discord_rpc.client_id first.");
        return Ok(());
    }
    let (menu, window) = tray::start();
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
    let mut tail = None;
    let mut warning = false;
    let start = Instant::now();
    while !exiting {
        let mut rpc = Rpc::new(cfg.discord_rpc.client_id.clone(), cfg.mode, root.clone());
        if probe {
            rpc.probe(|line| println!("{line}"));
        }
        let mut state = Controller::new(cfg.mode, cfg.unmute_delay_ms);
        state.paused = paused;

        let mut watch = ProcessWatch::default();
        let mut next_check = 0;
        let mut next_poll = 0;
        let mut log_missing = false;
        let mut last = None;
        let mut offline = false;
        let mut reload_pending = false;
        let mut login = false;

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
                            rpc.reset(now, false);
                            event = Event::Discord(state.epoch, Update::Disconnected)
                        }
                        Menu::Reload => reload_pending = true,
                        Menu::Login => {
                            login = true;
                            event = Event::Pause(true)
                        }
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
            if login && rpc.auth.busy() {
                rpc.auth.discard();
            }
            if !offline {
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
            if login && state.ownership == MuteOwnership::None {
                rpc.reset(now, true);
                apply(
                    Event::Discord(state.epoch, Update::Disconnected),
                    &mut state,
                    &mut rpc,
                );
                apply(Event::Pause(paused), &mut state, &mut rpc);
                login = false
            }
            if !probe && (now >= next_poll || (reload_pending && state.idle())) {
                next_poll = now + cfg.soniox.poll_interval_ms;
                if tail.is_none() {
                    tail = Tail::new(cfg.soniox.log_path.clone()).ok()
                }
                let update = tail
                    .as_mut()
                    .and_then(|t| t.poll_watched(&mut watch, now).ok());
                log_missing = update.is_none();
                if log_missing {
                    next_poll = now + 500
                }
                if let Some(on) = update.flatten() {
                    apply(Event::Recording(on), &mut state, &mut rpc);
                    if on {
                        next_check = now
                    }
                }
                if state.capture.recording && now >= next_check {
                    next_check = now + 250;
                    watch.discover();
                }
                if !state.capture.recording {
                    watch = ProcessWatch::default()
                }
            }
            apply(Event::Tick, &mut state, &mut rpc);
            use Status::*;
            warning |= log.record_warning(&mut state);
            let status = if cfg.discord_rpc.client_id.is_empty() {
                Setup
            } else if rpc.needs_login {
                Reauthorize
            } else if state.paused {
                Paused
            } else if log_missing {
                LogUnavailable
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
            tray::status(status, state.paused, warning);
            if last != Some(status) {
                log.write(status);

                last = Some(status);
            }
            if probe {
                let snapshot = (&state.voice, &state.ownership, status);
                probe_report(snapshot)
            }
            if reload_pending && state.idle() && !rpc.auth.busy() {
                reload_pending = false;
                match Config::load(&path, &local) {
                    Ok(next) => {
                        if next.soniox.log_path != cfg.soniox.log_path {
                            tail = None;
                        }
                        cfg = next;
                        break;
                    }
                    Err(_) => {
                        log.write(Status::InvalidConfig);
                        tray::invalid_config();
                    }
                }
            }
            thread::sleep(Duration::from_millis(cfg.soniox.poll_interval_ms.min(15)))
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
