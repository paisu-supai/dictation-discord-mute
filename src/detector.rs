use dictation_discord_mute::{
    config::{Config, DetectorKind},
    soniox::{ProcessWatch, Tail},
    state::DetectorEvent,
    wasapi::{self, Command, Origin, ProbeEvent, ProbeMessage, ProbeSessionState},
};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows_sys::Win32::System::Console::*;

struct Worker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}
impl Worker {
    fn start(
        names: Vec<String>,
        origin: wasapi::Origin,
        emit: impl FnMut(DetectorEvent) + Send + 'static,
    ) -> io::Result<Self> {
        let (commands, rx) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("WASAPI".into())
            .spawn(move || {
                let _ = wasapi::watch(&names, None, origin, rx, Some(ready), emit);
            })?;
        let worker = Self {
            commands,
            thread: Some(thread),
        };
        started.recv().map_err(io::Error::other)?;
        Ok(worker)
    }
    fn stop(&mut self) -> io::Result<()> {
        let _ = self.commands.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .map_err(|_| io::Error::other("WASAPI worker failed"))?;
        }
        Ok(())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Default)]
struct LogWatch {
    tail: Option<Tail>,
    process: ProcessWatch,
    next_check: u64,
    next_poll: u64,
    recording: bool,
    missing: bool,
}
impl LogWatch {
    fn poll(&mut self, cfg: &Config, now: u64, force: bool) -> Option<DetectorEvent> {
        if now < self.next_poll && !force {
            return None;
        }
        if self.tail.is_none() {
            self.tail = Tail::new(cfg.soniox.log_path.clone()).ok()
        }
        let update = self
            .tail
            .as_mut()
            .and_then(|tail| tail.poll_watched(&mut self.process, now).ok());
        self.missing = update.is_none();
        self.next_poll = now
            + if self.missing {
                500
            } else {
                cfg.soniox.poll_interval_ms
            };
        let event = update.flatten().map(|on| {
            let restart = self.recording;
            self.recording = on;
            self.next_check = now;
            if !on {
                self.process = ProcessWatch::default();
                DetectorEvent::Stopped
            } else if restart {
                DetectorEvent::Restarted
            } else {
                DetectorEvent::Started
            }
        });
        if self.recording && now >= self.next_check {
            self.next_check = now + 250;
            self.process.discover();
        }
        event
    }
}

pub struct Detector {
    generation: u64,
    worker: Option<Worker>,
    log: LogWatch,
    tx: Sender<(u64, DetectorEvent)>,
    rx: Receiver<(u64, DetectorEvent)>,
    rpc_probe: bool,
}
impl Detector {
    pub fn new(cfg: &Config, rpc_probe: bool) -> io::Result<Self> {
        let mut detector = Self::inactive(rpc_probe);
        detector.reload(cfg, cfg)?;
        Ok(detector)
    }
    pub fn inactive(rpc_probe: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            generation: 0,
            worker: None,
            log: LogWatch::default(),
            tx,
            rx,
            rpc_probe,
        }
    }
    pub fn reload(&mut self, old: &Config, next: &Config) -> io::Result<()> {
        let next_gen = self.generation + 1;
        if self.rpc_probe {
            self.generation = next_gen;
            return Ok(());
        }
        let (worker, log) = match next.detector {
            DetectorKind::Wasapi => {
                let tx = self.tx.clone();
                let worker = Worker::start(
                    next.wasapi.watch_processes.clone(),
                    if next_gen == 1 {
                        wasapi::Origin::Cold
                    } else {
                        wasapi::Origin::Resync
                    },
                    move |event| {
                        let _ = tx.send((next_gen, event));
                    },
                )?;
                (Some(worker), LogWatch::default())
            }
            DetectorKind::SonioxLog => {
                let log = if old.soniox.log_path == next.soniox.log_path && self.log.tail.is_some()
                {
                    std::mem::take(&mut self.log)
                } else {
                    LogWatch {
                        tail: Some(Tail::new(next.soniox.log_path.clone())?),
                        ..LogWatch::default()
                    }
                };
                (None, log)
            }
        };
        self.generation = next_gen;
        self.log = log;
        self.log.next_poll = 0;
        if let Some(mut previous) = std::mem::replace(&mut self.worker, worker) {
            let _ = previous.stop();
        }
        Ok(())
    }
    pub fn wake(&self) {
        if let Some(worker) = &self.worker {
            let _ = worker.commands.send(Command::Resync);
        }
    }
    pub fn log_missing(&self) -> bool {
        self.log.missing
    }
    pub fn poll(
        &mut self,
        cfg: &Config,
        now: u64,
        force: bool,
    ) -> impl Iterator<Item = DetectorEvent> + '_ {
        if self.generation != 0
            && !self.rpc_probe
            && cfg.detector == DetectorKind::SonioxLog
            && let Some(event) = self.log.poll(cfg, now, force)
        {
            let _ = self.tx.send((self.generation, event));
        }
        self.rx
            .try_iter()
            .filter_map(|(generation, event)| (generation == self.generation).then_some(event))
    }
}

pub struct LiveProbe {
    commands: Sender<Command>,
    messages: Receiver<ProbeMessage>,
    thread: Option<JoinHandle<()>>,
}
impl LiveProbe {
    pub fn start() -> io::Result<Self> {
        let (commands, rx) = mpsc::channel();
        let (tx, messages) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("WASAPI probe".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(|| {
                    wasapi::watch(&[], Some(&tx), Origin::Cold, rx, None, |_| {})
                });
                let error = match result {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(error.to_string()),
                    Err(_) => Some("WASAPI worker failed".into()),
                };
                if let Some(error) = error {
                    let _ = tx.send(ProbeMessage::Error(error));
                }
                let _ = tx.send(ProbeMessage::Stopped);
            })?;
        Ok(Self {
            commands,
            messages,
            thread: Some(thread),
        })
    }
    pub fn request_stop(&mut self) {
        let _ = self.commands.send(Command::Stop);
    }
    pub fn try_reap(&mut self) -> bool {
        if self
            .thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
        {
            return false;
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        true
    }
    pub fn messages(&self) -> &Receiver<ProbeMessage> {
        &self.messages
    }
}

fn probe_line(event: &ProbeEvent, json: bool) -> String {
    let label = match event.state {
        ProbeSessionState::Active => "Active",
        ProbeSessionState::Inactive => "Inactive",
        ProbeSessionState::Expired => "Expired",
    };
    let ProbeEvent {
        process: name,
        pid,
        device_id: device,
        ..
    } = event;
    if json {
        serde_json::json!({"process":name,"pid":pid,"state":label,"device":device}).to_string()
    } else {
        format!("{label:8} {pid:6} {name}  {device}")
    }
}

fn run_probe(json: bool) -> io::Result<()> {
    use std::io::Write;
    let mut probe = LiveProbe::start()?;
    let mut result = Ok(());
    loop {
        if QUIT.swap(false, Ordering::AcqRel) {
            probe.request_stop();
        }
        match probe.messages().recv_timeout(Duration::from_millis(50)) {
            Ok(ProbeMessage::Event(event)) => {
                println!("{}", probe_line(&event, json));
                let _ = io::stdout().flush();
            }
            Ok(ProbeMessage::Error(error)) => {
                result = Err(io::Error::other(format!("WASAPI: {error}")))
            }
            Ok(ProbeMessage::Stopped) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {}
        }
    }
    while !probe.try_reap() {
        thread::yield_now();
    }
    result
}

static QUIT: AtomicBool = AtomicBool::new(false);
unsafe extern "system" fn ctrl(signal: u32) -> i32 {
    if matches!(signal, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        QUIT.store(true, Ordering::Release);
        return 1;
    }
    0
}
pub fn probe(json: bool) -> io::Result<()> {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            let error = io::Error::last_os_error();
            if GetConsoleProcessList(&mut 0, 1) == 0 {
                return Err(error);
            }
        }
        if SetConsoleCtrlHandler(None, 0) == 0 {
            return Err(io::Error::last_os_error());
        }
        if SetConsoleCtrlHandler(Some(ctrl), 1) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let result = run_probe(json);
    unsafe {
        SetConsoleCtrlHandler(Some(ctrl), 0);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn inactive_does_not_open_log_even_when_forced() {
        let mut detector = Detector::inactive(false);
        let mut cfg = Config::default_for(std::path::Path::new(r"C:\test"));
        cfg.detector = DetectorKind::SonioxLog;
        assert!(detector.poll(&cfg, 0, true).next().is_none());
        assert!(!detector.log_missing());
        assert!(detector.log.tail.is_none());
    }

    #[test]
    fn probe_output_preserves_text_and_json() {
        let mut event = ProbeEvent {
            device_id: "mic".into(),
            session_id: "private".into(),
            pid: 42,
            process: "My App.exe".into(),
            state: ProbeSessionState::Active,
            origin: Origin::Created,
        };
        assert_eq!(probe_line(&event, false), "Active       42 My App.exe  mic");
        for (state, label) in [
            (ProbeSessionState::Active, "Active"),
            (ProbeSessionState::Inactive, "Inactive"),
            (ProbeSessionState::Expired, "Expired"),
        ] {
            event.state = state;
            assert_eq!(
                probe_line(&event, true),
                serde_json::json!({"process":"My App.exe","pid":42,"state":label,"device":"mic"})
                    .to_string()
            );
        }
    }

    #[test]
    fn probe_stop_and_reap_do_not_wait_for_worker() {
        let (commands, rx) = mpsc::channel();
        let (tx, messages) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let thread = thread::spawn(move || {
            assert!(matches!(rx.recv(), Ok(Command::Stop)));
            wait.recv().unwrap();
            tx.send(ProbeMessage::Stopped).unwrap();
        });
        let mut probe = LiveProbe {
            commands,
            messages,
            thread: Some(thread),
        };
        probe.request_stop();
        assert!(!probe.try_reap());
        release.send(()).unwrap();
        assert_eq!(
            probe
                .messages()
                .recv_timeout(Duration::from_secs(2))
                .unwrap(),
            ProbeMessage::Stopped
        );
        while !probe.try_reap() {
            thread::yield_now();
        }
        assert!(probe.try_reap());
    }

    #[test]
    fn failed_reload_keeps_log_position_and_queued_events() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        let mut cfg = Config::load(&root.join("config.toml"), root).unwrap();
        cfg.detector = DetectorKind::SonioxLog;
        cfg.soniox.log_path = root.join("Soniox.log");
        let mut file = fs::File::create(&cfg.soniox.log_path).unwrap();
        let mut detector = Detector::new(&cfg, false).unwrap();
        detector
            .tx
            .send((detector.generation, DetectorEvent::Stopped))
            .unwrap();
        write!(file, "[soniox_lib::commands::shortcut::logic] ").unwrap();
        let mut invalid = cfg.clone();
        invalid.soniox.log_path = root.to_owned();
        let generation = detector.generation;
        assert!(detector.reload(&cfg, &invalid).is_err());
        assert_eq!(detector.generation, generation);
        assert!(detector.log.tail.is_some());
        writeln!(file, "Recording started, emitting event").unwrap();
        assert_eq!(
            detector.poll(&cfg, 100, true).collect::<Vec<_>>(),
            [DetectorEvent::Stopped, DetectorEvent::Started]
        );
    }

    #[test]
    fn failed_reload_keeps_wasapi_worker_and_generation() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let mut cfg = Config::default_for(dir.path());
        cfg.detector = DetectorKind::Wasapi;
        let mut detector = Detector::inactive(false);
        let generation = 1;
        detector.generation = generation;
        let (commands, rx) = mpsc::channel();
        let tx = detector.tx.clone();
        let thread = thread::spawn(move || {
            if matches!(rx.recv(), Ok(Command::Resync)) {
                tx.send((generation, DetectorEvent::Started)).unwrap();
            }
        });
        detector.worker = Some(Worker {
            commands,
            thread: Some(thread),
        });
        let mut invalid = cfg.clone();
        invalid.detector = DetectorKind::SonioxLog;
        invalid.soniox.log_path = dir.path().to_owned();
        assert!(detector.reload(&cfg, &invalid).is_err());
        assert_eq!(detector.generation, generation);
        detector.wake();
        detector.worker.as_mut().unwrap().stop().unwrap();
        assert_eq!(
            detector.poll(&cfg, 100, false).next(),
            Some(DetectorEvent::Started)
        );
    }

    #[test]
    fn successful_reload_discards_old_generation() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let mut cfg = Config::default_for(dir.path());
        cfg.detector = DetectorKind::SonioxLog;
        cfg.soniox.log_path = dir.path().join("Soniox.log");
        let mut detector = Detector::new(&cfg, false).unwrap();
        let generation = detector.generation;
        detector
            .tx
            .send((generation, DetectorEvent::Stopped))
            .unwrap();
        detector.reload(&cfg, &cfg).unwrap();
        assert_eq!(detector.generation, generation + 1);
        assert!(detector.poll(&cfg, 100, true).next().is_none());
    }
}
