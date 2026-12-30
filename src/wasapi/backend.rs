use super::*;
use std::{
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{PROPERTYKEY, S_OK},
        Media::Audio::*,
        System::Com::{
            Marshal::{CoMarshalInterThreadInterfaceInStream, CoReleaseMarshalData},
            StructuredStorage::CoGetInterfaceAndReleaseStream,
            *,
        },
    },
    core::{BOOL, GUID, HRESULT, Interface, PCWSTR, PWSTR, Ref, Result, implement},
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::*,
};

const AUDCLNT_S_NO_SINGLE_PROCESS: HRESULT = HRESULT(0x0889_000d);

struct MarshaledSession(Option<IStream>);

// Only the single-use COM marshal stream crosses apartment boundaries.
unsafe impl Send for MarshaledSession {}
impl MarshaledSession {
    fn take(mut self) -> Result<IAudioSessionControl> {
        let stream = ManuallyDrop::new(self.0.take().unwrap());
        unsafe { CoGetInterfaceAndReleaseStream(&*stream) }
    }
}
impl Drop for MarshaledSession {
    fn drop(&mut self) {
        if let Some(stream) = &self.0 {
            unsafe {
                let _ = CoReleaseMarshalData(stream);
            }
        }
    }
}

enum Notice {
    Devices,
    Created(String, u64, MarshaledSession),
    State(Key, u64, AudioSessionState),
    Rebuild,
}

#[implement(IAudioSessionNotification)]
struct Created(Sender<Notice>, String, u64);
impl IAudioSessionNotification_Impl for Created_Impl {
    fn OnSessionCreated(&self, session: Ref<IAudioSessionControl>) -> Result<()> {
        let stream = unsafe {
            CoMarshalInterThreadInterfaceInStream(&IAudioSessionControl::IID, session.ok()?)
        };
        let notice = match stream {
            Ok(stream) => Notice::Created(self.1.clone(), self.2, MarshaledSession(Some(stream))),
            Err(_) => Notice::Rebuild,
        };
        let _ = self.0.send(notice);
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct Events(Sender<Notice>, Key, u64);
impl IAudioSessionEvents_Impl for Events_Impl {
    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        let _ = self.0.send(Notice::State(self.1.clone(), self.2, state));
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        let _ = self.0.send(Notice::Rebuild);
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct Devices(Sender<Notice>);
impl IMMNotificationClient_Impl for Devices_Impl {
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Notice::Devices);
        Ok(())
    }
    fn OnDeviceRemoved(&self, id: &PCWSTR) -> Result<()> {
        self.OnDeviceAdded(id)
    }
    fn OnDeviceStateChanged(&self, id: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.OnDeviceAdded(id)
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, id: &PCWSTR) -> Result<()> {
        self.OnDeviceAdded(id)
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

struct TaskString(PWSTR);
impl Drop for TaskString {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.0.cast())) }
    }
}
impl TaskString {
    fn read(self) -> String {
        unsafe { String::from_utf16_lossy(self.0.as_wide()) }
    }
}

struct Process {
    name: String,
    pid: u32,
    handle: Option<OwnedHandle>,
}
impl Process {
    fn identify(
        session: &IAudioSessionControl2,
        names: &[String],
        probe: bool,
    ) -> Result<Option<Self>> {
        unsafe {
            let system = session.IsSystemSoundsSession();
            system.ok()?;
            if system == S_OK {
                return Ok(None);
            }
            let mut pid = 0;
            let vt: &IAudioSessionControl2_Vtbl = session.vtable();
            let hr = (vt.GetProcessId)(session.as_raw(), &mut pid);
            hr.ok()?;
            if hr == AUDCLNT_S_NO_SINGLE_PROCESS {
                return Ok(probe.then(|| Self {
                    name: "(multi-process)".into(),
                    pid: 0,
                    handle: None,
                }));
            }
            if hr != S_OK {
                return Ok(None);
            }
            let open = |rights| {
                let h = OpenProcess(rights, 0, pid);
                (!h.is_null()).then(|| OwnedHandle::from_raw_handle(h))
            };
            let handle = open(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE);
            let query = if handle.is_none() {
                open(PROCESS_QUERY_LIMITED_INFORMATION)
            } else {
                None
            };
            let mut buf = vec![0u16; 32768];
            let mut len = buf.len() as u32;
            let name = if let Some(h) = handle.as_ref().or(query.as_ref())
                && QueryFullProcessImageNameW(h.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len) != 0
            {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                path.rsplit('\\').next().unwrap().to_owned()
            } else {
                "(unknown)".into()
            };
            Ok(
                (probe || (name != "(unknown)" && matches_process(names, &name, false, false)))
                    .then_some(Self { name, pid, handle }),
            )
        }
    }
}

struct Session {
    control: IAudioSessionControl2,
    events: IAudioSessionEvents,
    process: Process,
    serial: u64,
    state: Option<AudioSessionState>,
}
impl Session {
    fn unregister(&self) {
        unsafe {
            let _ = self
                .control
                .UnregisterAudioSessionNotification(&self.events);
        }
    }
}
struct Endpoint {
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
    serial: u64,
}
impl Endpoint {
    fn unregister(&self) {
        unsafe {
            let _ = self.manager.UnregisterSessionNotification(&self.created);
        }
    }
}

struct Monitor<'a> {
    tx: Sender<Notice>,
    rx: Receiver<Notice>,
    sessions: HashMap<Key, Session>,
    endpoints: HashMap<String, Endpoint>,
    devices: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    registered_client: bool,
    names: &'a [String],
    probe: Option<Sender<ProbeMessage>>,
    serial: u64,
    changes: Vec<Change>,
    _apartment: Apartment,
}
impl Drop for Monitor<'_> {
    fn drop(&mut self) {
        for s in self.sessions.values() {
            s.unregister()
        }
        for e in self.endpoints.values() {
            e.unregister()
        }
        if self.registered_client {
            unsafe {
                let _ = self
                    .devices
                    .UnregisterEndpointNotificationCallback(&self.client);
            }
        }
        for notice in self.rx.try_iter() {
            drop(notice)
        }
    }
}
impl<'a> Monitor<'a> {
    fn new(
        names: &'a [String],
        probe: Option<&Sender<ProbeMessage>>,
        marker: ProbeMessage,
        origin: Origin,
    ) -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        let apartment = Apartment;
        let (tx, rx) = mpsc::channel();
        let client: IMMNotificationClient = Devices(tx.clone()).into();
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            // Publish a complete snapshot only after enumeration succeeds.
            let snapshot = probe.map(|_| mpsc::channel());
            let mut monitor = Self {
                tx,
                rx,
                sessions: HashMap::new(),
                endpoints: HashMap::new(),
                devices,
                client,
                registered_client: false,
                names,
                probe: snapshot.as_ref().map(|(tx, _)| tx.clone()),
                serial: 0,
                changes: vec![],
                _apartment: apartment,
            };
            monitor
                .devices
                .RegisterEndpointNotificationCallback(&monitor.client)?;
            monitor.registered_client = true;
            monitor.enumerate(origin)?;
            if let (Some(tx), Some((_, events))) = (probe, snapshot) {
                monitor.probe = Some(tx.clone());
                let _ = tx.send(marker);
                for event in events.try_iter() {
                    let _ = tx.send(event);
                }
            }
            Ok(monitor)
        }
    }
    fn enumerate(&mut self, origin: Origin) -> Result<bool> {
        let mut removed: Vec<_> = self.endpoints.keys().cloned().collect();
        unsafe {
            let list = self
                .devices
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            for i in 0..list.GetCount()? {
                let device = list.Item(i)?;
                let id = TaskString(device.GetId()?).read();
                removed.retain(|old| old != &id);
                if self.endpoints.contains_key(&id) {
                    continue;
                }
                let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
                self.serial += 1;
                let created: IAudioSessionNotification =
                    Created(self.tx.clone(), id.clone(), self.serial).into();
                manager.RegisterSessionNotification(&created)?;
                self.endpoints.insert(
                    id.clone(),
                    Endpoint {
                        manager,
                        created,
                        serial: self.serial,
                    },
                );
                let sessions = self.endpoints[&id].manager.GetSessionEnumerator()?;
                let count = sessions.GetCount()?;
                for j in 0..count {
                    self.attach(&id, sessions.GetSession(j)?, origin)?;
                }
            }
        }
        for id in &removed {
            self.sessions.retain(|key, s| {
                if key.0 != *id {
                    return true;
                }
                s.unregister();
                false
            });
        }
        let changed = !removed.is_empty();
        for id in removed {
            self.endpoints.remove(&id).unwrap().unregister();
            if let Some(tx) = &self.probe {
                let _ = tx.send(ProbeMessage::DeviceRemoved(id.clone()));
            }
            self.changes.push(Change::DeviceRemoved(id));
        }
        Ok(changed)
    }
    fn attach(&mut self, id: &str, session: IAudioSessionControl, origin: Origin) -> Result<()> {
        unsafe {
            let control: IAudioSessionControl2 = session.cast()?;
            let key = Key(
                id.into(),
                TaskString(control.GetSessionInstanceIdentifier()?).read(),
            );
            if !self.sessions.contains_key(&key) {
                let Some(process) = Process::identify(&control, self.names, self.probe.is_some())?
                else {
                    return Ok(());
                };
                self.serial += 1;
                let events: IAudioSessionEvents =
                    Events(self.tx.clone(), key.clone(), self.serial).into();
                control.RegisterAudioSessionNotification(&events)?;
                self.sessions.insert(
                    key.clone(),
                    Session {
                        control,
                        events,
                        process,
                        serial: self.serial,
                        state: None,
                    },
                );
            }
            let state = self.sessions[&key].control.GetState()?;
            self.update(key, state, origin);
            Ok(())
        }
    }
    fn update(&mut self, key: Key, state: AudioSessionState, origin: Origin) {
        let s = self.sessions.get_mut(&key).unwrap();
        let active = state == AudioSessionStateActive;
        let expired = state == AudioSessionStateExpired;
        if let Some(tx) = &self.probe
            && s.state != Some(state)
        {
            let state = if active {
                ProbeSessionState::Active
            } else if expired {
                ProbeSessionState::Expired
            } else {
                ProbeSessionState::Inactive
            };
            let _ = tx.send(ProbeMessage::Event(ProbeEvent {
                device_id: key.0.clone(),
                session_id: key.1.clone(),
                pid: s.process.pid,
                process: s.process.name.clone(),
                state,
                origin,
            }));
        }
        s.state = Some(state);
        if expired {
            self.sessions.remove(&key).unwrap().unregister();
            self.changes.push(Change::Removed(key));
        } else {
            self.changes.push(Change::Session(key, origin, active));
        }
    }
    fn check_processes(&mut self) -> Result<()> {
        let mut updates = vec![];
        for (key, s) in &self.sessions {
            if s.state != Some(AudioSessionStateActive) {
                continue;
            }
            unsafe {
                let state = match s
                    .process
                    .handle
                    .as_ref()
                    .map(|h| WaitForSingleObject(h.as_raw_handle(), 0))
                {
                    Some(WAIT_TIMEOUT) => continue,
                    Some(WAIT_OBJECT_0) => AudioSessionStateExpired,
                    _ => s.control.GetState()?,
                };
                updates.push((key.clone(), state));
            }
        }
        for (key, state) in updates {
            self.update(key, state, Origin::State)
        }
        Ok(())
    }
    fn poll(&mut self, check: bool) -> Result<bool> {
        let mut removed = false;
        let mut next = self.rx.recv_timeout(Duration::from_millis(10)).ok();
        while let Some(notice) = next {
            match notice {
                Notice::Devices => removed |= self.enumerate(Origin::Resync)?,
                Notice::Created(id, serial, stream) => {
                    if self.endpoints.get(&id).is_some_and(|e| e.serial == serial) {
                        self.attach(&id, stream.take()?, Origin::Created)?;
                    }
                }
                Notice::State(key, serial, state) => {
                    if self.sessions.get(&key).is_some_and(|s| s.serial == serial) {
                        self.update(key, state, Origin::State)
                    }
                }
                Notice::Rebuild => return Err(windows::Win32::Foundation::E_FAIL.into()),
            }
            next = self.rx.try_recv().ok();
        }
        if check {
            self.check_processes()?;
        }
        Ok(removed)
    }
}

pub enum Command {
    Stop,
    Resync,
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

const GRACE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct RecordingReport {
    reported: bool,
    interrupted: bool,
    unhealthy_since: Option<Instant>,
    hold_until: Option<Instant>,
}
impl RecordingReport {
    pub fn hold(&mut self, now: Instant) {
        self.hold_until = Some(now + GRACE);
    }
    pub fn observe(&mut self, event: Option<DetectorEvent>) {
        use DetectorEvent::*;
        self.interrupted |= self.reported && matches!(event, Some(Stopped | Restarted));
    }
    pub fn update(&mut self, now: Instant, recording: Option<bool>) -> Option<DetectorEvent> {
        use DetectorEvent::*;
        let active = match recording {
            None => {
                let since = *self.unhealthy_since.get_or_insert(now);
                if now.duration_since(since) < GRACE {
                    return None;
                }
                false
            }
            Some(active) => {
                if let Some(since) = self.unhealthy_since.take()
                    && self.reported
                {
                    self.hold_until = Some(since + GRACE);
                }
                if self.reported && !active && self.hold_until.is_some_and(|until| now < until) {
                    self.interrupted = true;
                    return None;
                }
                active
            }
        };
        let event = match (self.reported, active, self.interrupted) {
            (true, false, _) => Some(Stopped),
            (false, true, _) => Some(Started),
            (true, true, true) => Some(Restarted),
            _ => None,
        };
        self.reported = active;
        self.interrupted = false;
        event
    }
    fn retry_delay(&self, now: Instant) -> Duration {
        let retry = Duration::from_millis(500);
        if self.reported
            && let Some(since) = self.unhealthy_since
        {
            return retry.min((since + GRACE).saturating_duration_since(now));
        }
        retry
    }
}

pub fn watch(
    names: &[String],
    probe: Option<&Sender<ProbeMessage>>,
    initial: Origin,
    commands: Receiver<Command>,
    ready: Option<Sender<()>>,
    mut emit: impl FnMut(DetectorEvent),
) -> Result<()> {
    let mut first = Monitor::new(names, probe, ProbeMessage::Ready, initial)?;
    let mut tracker = WasapiTracker::default();
    tracker.batch(first.changes.drain(..));
    let mut monitor = Some(first);
    if let Some(ready) = ready {
        let _ = ready.send(());
    }
    let mut report = RecordingReport::default();
    let mut check = Instant::now();
    loop {
        match commands.try_recv() {
            Ok(Command::Stop) | Err(mpsc::TryRecvError::Disconnected) => break,
            Ok(Command::Resync) => monitor = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if monitor.is_none() {
            if let Some(event) = report.update(Instant::now(), None) {
                emit(event);
            }
            match Monitor::new(names, probe, ProbeMessage::Resynced, Origin::Resync) {
                Ok(mut next) => {
                    report.observe(tracker.resync(next.changes.drain(..)));
                    monitor = Some(next);
                }
                Err(_) => match commands.recv_timeout(report.retry_delay(Instant::now())) {
                    Err(RecvTimeoutError::Timeout) | Ok(Command::Resync) => continue,
                    _ => break,
                },
            }
        }
        let current = monitor.as_mut().unwrap();
        let due = Instant::now() >= check;
        if due {
            check = Instant::now() + Duration::from_secs(1)
        }
        let result = current.poll(due);
        report.observe(tracker.batch(current.changes.drain(..)));
        let now = Instant::now();
        let recording = match result {
            Err(_) => {
                monitor = None;
                None
            }
            Ok(removed) => {
                if removed {
                    report.hold(now);
                }
                (!current.endpoints.is_empty()).then(|| tracker.recording())
            }
        };
        if let Some(event) = report.update(now, recording) {
            emit(event);
        }
    }
    Ok(())
}
