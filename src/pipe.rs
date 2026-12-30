use std::{
    collections::VecDeque,
    io::{self, Error},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    pin::Pin,
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::*,
    Storage::FileSystem::*,
    System::{IO::*, Pipes::GetNamedPipeServerProcessId, Threading::*},
};
use zeroize::Zeroize;

const LIMIT: usize = 1 << 20;
fn event() -> io::Result<OwnedHandle> {
    let h = unsafe { CreateEventW(null(), 1, 0, null()) };
    if h.is_null() {
        return Err(Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}
struct Operation {
    pipe: HANDLE,
    event: OwnedHandle,
    overlap: Pin<Box<OVERLAPPED>>,
    data: Pin<Box<[u8]>>,
    pending: bool,
}
impl Operation {
    fn new(pipe: HANDLE, len: usize) -> io::Result<Self> {
        let event = event()?;
        let overlap = Box::pin(OVERLAPPED {
            hEvent: event.as_raw_handle(),
            ..Default::default()
        });
        Ok(Self {
            pipe,
            event,
            overlap,
            data: Box::into_pin(vec![0; len].into_boxed_slice()),
            pending: false,
        })
    }
    fn start(&mut self, read: bool) -> io::Result<bool> {
        debug_assert!(!self.pending);
        unsafe {
            ResetEvent(self.event.as_raw_handle());
            let ov = &mut *self.overlap;
            let len = self.data.len() as u32;
            let ok = if read {
                ReadFile(self.pipe, self.data.as_mut_ptr(), len, null_mut(), ov)
            } else {
                WriteFile(self.pipe, self.data.as_ptr(), len, null_mut(), ov)
            };
            if ok == 0 && GetLastError() != ERROR_IO_PENDING {
                return Err(Error::last_os_error());
            }
            self.pending = true;
            Ok(ok == 0)
        }
    }
    fn finish(&mut self) -> io::Result<usize> {
        let mut n = 0;
        let ok = unsafe { GetOverlappedResult(self.pipe, &*self.overlap, &mut n, 1) };
        self.pending = false;
        unsafe { ResetEvent(self.event.as_raw_handle()) };
        if ok == 0 || n == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(n as usize)
    }
}
impl Drop for Operation {
    fn drop(&mut self) {
        if self.pending {
            unsafe { CancelIoEx(self.pipe, &*self.overlap) };
            let _ = self.finish();
        }
        self.data.zeroize()
    }
}
pub fn frame(op: u32, body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(body.len() + 8);
    buf.extend(op.to_le_bytes());
    buf.extend((body.len() as u32).to_le_bytes());
    buf.extend(body);
    buf
}
struct Shared {
    #[cfg(test)]
    pending_write: SyncSender<()>,
    stop: OwnedHandle,
    cmd: OwnedHandle,
    queue: Mutex<VecDeque<Vec<u8>>>,
}
impl Shared {
    fn send(&self, data: Vec<u8>) -> io::Result<()> {
        let mut q = self.queue.lock().unwrap();
        if q.len() >= 32 || data.len() > LIMIT + 8 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        q.push_back(data);
        unsafe { SetEvent(self.cmd.as_raw_handle()) };
        Ok(())
    }
    fn pump(&self, f: OwnedHandle, tx: SyncSender<Vec<u8>>) -> io::Result<()> {
        let h = f.as_raw_handle();
        let mut read = Operation::new(h, 16384)?;
        let mut write = Operation::new(h, 0)?;
        let handles = [
            self.stop.as_raw_handle(),
            self.cmd.as_raw_handle(),
            read.event.as_raw_handle(),
            write.event.as_raw_handle(),
        ];
        let mut bytes = Vec::new();
        read.start(true)?;
        loop {
            if !write.pending
                && let Some(buf) = self.queue.lock().unwrap().pop_front()
            {
                write.data = Box::into_pin(buf.into_boxed_slice());
                let _pending = write.start(false)?;
                #[cfg(test)]
                if _pending
                    && unsafe {
                        WaitForSingleObject(handles[3], 0) == WAIT_TIMEOUT
                            && WaitForSingleObject(handles[2], 0) == WAIT_TIMEOUT
                    }
                {
                    let _ = self.pending_write.try_send(());
                }
            }
            match unsafe { WaitForMultipleObjects(4, handles.as_ptr(), 0, INFINITE) } {
                0 => return Ok(()),
                1 => {
                    unsafe { ResetEvent(handles[1]) };
                }
                2 => {
                    let n = read.finish()?;
                    bytes.extend_from_slice(&read.data[..n]);
                    let mut offset = 0;
                    while bytes.len() - offset >= 8 {
                        let b = &bytes[offset..];
                        let op = u32::from_le_bytes(b[..4].try_into().unwrap());
                        let len = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
                        if len > LIMIT {
                            return Err(io::ErrorKind::InvalidData.into());
                        }
                        if b.len() < len + 8 {
                            break;
                        }
                        let body = &b[8..8 + len];
                        match op {
                            1 => tx
                                .try_send(body.to_vec())
                                .map_err(|_| io::ErrorKind::WouldBlock)?,
                            3 => self.send(frame(4, body))?,
                            4 => {}
                            _ => return Err(io::ErrorKind::BrokenPipe.into()),
                        }
                        offset += 8 + len;
                    }
                    bytes.drain(..offset);
                    read.start(true)?;
                }
                3 => {
                    if write.finish()? != write.data.len() {
                        return Err(io::ErrorKind::WriteZero.into());
                    }
                    write.data.zeroize()
                }
                _ => return Err(Error::last_os_error()),
            }
        }
    }
}
fn discord_path(local: &std::path::Path, image: &std::path::Path) -> bool {
    let Some(app) = image.parent() else {
        return false;
    };
    let Some(version) = app
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("app-"))
    else {
        return false;
    };
    if version.split('.').count() != 3
        || !version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    [
        "Discord",
        "DiscordPTB",
        "DiscordCanary",
        "DiscordDevelopment",
    ]
    .iter()
    .any(|name| {
        let expected = local
            .join(name)
            .join(format!("app-{version}"))
            .join(format!("{name}.exe"));
        image.as_os_str().eq_ignore_ascii_case(expected.as_os_str())
    })
}
fn token_user(process: HANDLE) -> io::Result<Box<[usize; 64]>> {
    unsafe {
        let mut raw = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return Err(Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut buf = Box::new([0usize; 64]);
        let mut len = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of_val(&*buf) as u32,
            &mut len,
        ) == 0
        {
            return Err(Error::last_os_error());
        }
        Ok(buf)
    }
}
fn verify_server(pipe: &OwnedHandle) -> io::Result<()> {
    unsafe {
        let mut pid = 0;
        if GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) == 0 {
            return Err(Error::last_os_error());
        }
        let raw = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if raw.is_null() {
            return Err(Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(raw);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) == 0
        {
            return Err(Error::last_os_error());
        }
        let denied = io::ErrorKind::PermissionDenied;
        let image = std::path::PathBuf::from(
            String::from_utf16(&path[..len as usize]).map_err(|_| denied)?,
        );
        let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(denied)?);
        if !local.is_absolute()
            || !discord_path(&local, &image)
            || !image.is_file()
            || !discord_path(&local.canonicalize()?, &image.canonicalize()?)
        {
            return Err(denied.into());
        }
        let me = token_user(GetCurrentProcess())?;
        let server = token_user(process.as_raw_handle())?;
        if EqualSid(
            (*me.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*server.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        ) == 0
            || WaitForSingleObject(process.as_raw_handle(), 0) != WAIT_TIMEOUT
        {
            return Err(denied.into());
        }
        Ok(())
    }
}
pub struct Pipe {
    #[cfg(test)]
    pub(crate) pending_write: Receiver<()>,
    shared: Arc<Shared>,
    pub rx: Receiver<Vec<u8>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Pipe {
    #[cfg(not(test))]
    pub(crate) fn discord(mut report: impl FnMut(&'static str, bool)) -> io::Result<Self> {
        for i in 0..10 {
            let Ok(file) = Self::open(&format!(r"\\.\pipe\discord-ipc-{i}")) else {
                continue;
            };
            report("pipe", true);
            let trusted = verify_server(&file).is_ok();
            report("server_identity", trusted);
            if trusted {
                return Self::spawn(file);
            }
        }
        report("pipe", false);
        Err(io::ErrorKind::NotConnected.into())
    }
    #[cfg(test)]
    pub(crate) fn connect(name: &str) -> io::Result<Self> {
        assert!(name.starts_with(r"\\.\pipe\dictation-test-"));
        let file = Self::open(name)?;
        assert!(verify_server(&file).is_err());
        Self::spawn(file)
    }
    fn open(name: &str) -> io::Result<OwnedHandle> {
        let h = unsafe {
            CreateFileW(
                crate::wide(name).as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error());
        }
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
    fn spawn(f: OwnedHandle) -> io::Result<Self> {
        #[cfg(test)]
        let (pending_write, rx_pending) = mpsc::sync_channel(1);
        let shared = Arc::new(Shared {
            #[cfg(test)]
            pending_write,
            stop: event()?,
            cmd: event()?,
            queue: Mutex::default(),
        });
        let io = shared.clone();
        let (tx, rx) = mpsc::sync_channel(128);
        let worker = thread::Builder::new().spawn(move || {
            let _ = io.pump(f, tx);
        })?;
        Ok(Self {
            #[cfg(test)]
            pending_write: rx_pending,
            shared,
            rx,
            worker: Some(worker),
        })
    }
    pub fn send(&self, op: u32, body: &[u8]) -> io::Result<()> {
        self.shared.send(frame(op, body))
    }
}
impl Drop for Pipe {
    fn drop(&mut self) {
        unsafe { SetEvent(self.shared.stop.as_raw_handle()) };
        let _result = self.worker.take().unwrap().join();
        #[cfg(test)]
        if let Err(panic) = _result
            && !thread::panicking()
        {
            std::panic::resume_unwind(panic);
        }
    }
}

#[test]
fn only_standard_discord_images() {
    use std::path::Path;
    let root = Path::new(r"C:\local");
    for name in [
        "Discord",
        "DiscordPTB",
        "DiscordCanary",
        "DiscordDevelopment",
    ] {
        assert!(discord_path(
            root,
            &root.join(format!(r"{name}\app-1.0.123\{name}.exe"))
        ));
    }
    for image in [
        r"C:\other\Discord\app-1.0.0\Discord.exe",
        r"C:\local\Discord\app-1.0.0\evil.exe",
        r"C:\local\Discord\app-test\Discord.exe",
    ] {
        assert!(!discord_path(root, Path::new(image)));
    }
}
