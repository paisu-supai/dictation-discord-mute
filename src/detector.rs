use dictation_discord_mute::{
    config::Config,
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

pub struct Detector {
    generation: u64,
    worker: Option<Worker>,
    tx: Sender<(u64, DetectorEvent)>,
    rx: Receiver<(u64, DetectorEvent)>,
    rpc_probe: bool,
}
impl Detector {
    pub fn new(cfg: &Config, rpc_probe: bool) -> io::Result<Self> {
        let mut detector = Self::inactive(rpc_probe);
        detector.reload(cfg)?;
        Ok(detector)
    }
    pub fn inactive(rpc_probe: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            generation: 0,
            worker: None,
            tx,
            rx,
            rpc_probe,
        }
    }
    pub fn reload(&mut self, next: &Config) -> io::Result<()> {
        self.reload_with(|tx, generation| {
            let origin = if generation == 1 {
                Origin::Cold
            } else {
                Origin::Resync
            };
            Worker::start(next.wasapi.watch_processes.clone(), origin, move |event| {
                let _ = tx.send((generation, event));
            })
        })
    }

    fn reload_with(
        &mut self,
        start: impl FnOnce(Sender<(u64, DetectorEvent)>, u64) -> io::Result<Worker>,
    ) -> io::Result<()> {
        let generation = self.generation + 1;
        let worker = if self.rpc_probe {
            None
        } else {
            Some(start(self.tx.clone(), generation)?)
        };
        self.generation = generation;
        self.worker = worker;
        Ok(())
    }
    pub fn wake(&self) {
        if let Some(worker) = &self.worker {
            let _ = worker.commands.send(Command::Resync);
        }
    }
    #[cfg(test)]
    pub fn enqueue(&self, event: DetectorEvent) {
        self.tx.send((self.generation, event)).unwrap();
    }
    pub fn poll(&self) -> impl Iterator<Item = DetectorEvent> + '_ {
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
    fn failed_start_keeps_worker_generation_and_queue() {
        let mut detector = Detector::inactive(false);
        let (commands, rx) = mpsc::channel();
        detector
            .reload_with(|_, _| {
                Ok(Worker {
                    commands,
                    thread: None,
                })
            })
            .unwrap();
        detector.enqueue(DetectorEvent::Started);
        assert!(
            detector
                .reload_with(|_, _| Err(io::Error::other("device")))
                .is_err()
        );
        assert_eq!(detector.generation, 1);
        detector.wake();
        assert!(matches!(rx.try_recv(), Ok(Command::Resync)));
        assert_eq!(
            detector.poll().collect::<Vec<_>>(),
            [DetectorEvent::Started]
        );
    }

    #[test]
    fn successful_reload_stops_previous_worker_and_discards_old_generation() {
        let mut detector = Detector::inactive(false);
        let (commands, rx) = mpsc::channel();
        detector
            .reload_with(|_, _| {
                Ok(Worker {
                    commands,
                    thread: None,
                })
            })
            .unwrap();
        detector.enqueue(DetectorEvent::Stopped);
        detector
            .reload_with(|tx, generation| {
                assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
                tx.send((generation, DetectorEvent::Started)).unwrap();
                Ok(Worker {
                    commands: mpsc::channel().0,
                    thread: None,
                })
            })
            .unwrap();
        assert!(matches!(rx.try_recv(), Ok(Command::Stop)));
        assert_eq!(detector.generation, 2);
        assert_eq!(
            detector.poll().collect::<Vec<_>>(),
            [DetectorEvent::Started]
        );
    }
}
