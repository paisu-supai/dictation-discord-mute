use dictation_discord_mute::{
    config::{Config, DetectorKind},
    soniox::{ProcessWatch, Tail},
    state::DetectorEvent,
    wasapi::{self, Command},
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
        probe: Option<bool>,
        emit: impl FnMut(DetectorEvent) + Send + 'static,
    ) -> io::Result<Self> {
        let (commands, rx) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("WASAPI".into())
            .spawn(move || {
                if let Err(error) = wasapi::watch(&names, probe, origin, rx, ready, emit)
                    && probe.is_some()
                {
                    eprintln!("WASAPI: {error}");
                }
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
        let (tx, rx) = mpsc::channel();
        let mut detector = Self {
            generation: 0,
            worker: None,
            log: LogWatch::default(),
            tx,
            rx,
            rpc_probe,
        };
        detector.start(cfg)?;
        Ok(detector)
    }
    fn start(&mut self, cfg: &Config) -> io::Result<()> {
        self.generation += 1;
        if self.rpc_probe {
            return Ok(());
        }
        match cfg.detector {
            DetectorKind::Wasapi => {
                let generation = self.generation;
                let tx = self.tx.clone();
                self.worker = Some(Worker::start(
                    cfg.wasapi.watch_processes.clone(),
                    if generation == 1 {
                        wasapi::Origin::Cold
                    } else {
                        wasapi::Origin::Resync
                    },
                    None,
                    move |event| {
                        let _ = tx.send((generation, event));
                    },
                )?);
                self.log = LogWatch::default();
            }
            DetectorKind::SonioxLog => {
                if self.log.tail.is_none() {
                    self.log.tail = Some(Tail::new(cfg.soniox.log_path.clone())?);
                }
                self.log.next_poll = 0;
            }
        }
        Ok(())
    }
    pub fn reload(&mut self, old: &Config, next: &Config) -> io::Result<bool> {
        if let Some(mut worker) = self.worker.take() {
            worker.stop()?
        }
        let saved =
            (old.soniox.log_path != next.soniox.log_path).then(|| std::mem::take(&mut self.log));
        if self.start(next).is_ok() {
            return Ok(true);
        }
        if let Some(log) = saved {
            self.log = log
        }
        self.start(old)?;
        Ok(false)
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
        if !self.rpc_probe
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
    let result =
        Worker::start(vec![], wasapi::Origin::Cold, Some(json), |_| {}).and_then(|mut worker| {
            while !QUIT.load(Ordering::Acquire) && !worker.thread.as_ref().unwrap().is_finished() {
                thread::sleep(Duration::from_millis(50));
            }
            worker.stop()
        });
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
    fn failed_reload_recovers_tail_and_discards_old_generation() {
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
        writeln!(
            file,
            "[soniox_lib::commands::shortcut::logic] Recording started, emitting event"
        )
        .unwrap();
        let mut invalid = cfg.clone();
        invalid.soniox.log_path = root.to_owned();
        assert!(!detector.reload(&cfg, &invalid).unwrap());
        assert_eq!(
            detector.poll(&cfg, 100, true).collect::<Vec<_>>(),
            [DetectorEvent::Started]
        );
    }
}
