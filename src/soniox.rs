use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{Diagnostics::ToolHelp::*, Threading::*},
};

#[derive(Default)]
enum SonioxRecordingState {
    #[default]
    Idle,
    Starting,
    Connected,
}
#[derive(Default)]
struct Parser {
    state: SonioxRecordingState,
    cleanup: Option<u64>,
    starts: u64,
    line: Vec<u8>,
    overflow: bool,
}
impl Parser {
    fn active(&self) -> bool {
        !matches!(self.state, SonioxRecordingState::Idle)
    }
    fn read_chunk(
        &mut self,
        file: &mut File,
        offset: &mut u64,
        size: u64,
        now: u64,
    ) -> io::Result<()> {
        file.seek(SeekFrom::Start(*offset))?;
        let mut bytes = vec![0; (size - *offset).min(1 << 20) as usize];
        file.read_exact(&mut bytes)?;
        *offset += bytes.len() as u64;
        self.feed(&bytes, now);
        Ok(())
    }
    fn feed(&mut self, bytes: &[u8], now: u64) {
        let mut released = false;
        for &b in bytes {
            if b == b'\n' {
                if !self.overflow {
                    let was_active = self.active();
                    self.parse(now, &mut released);
                    if !was_active && self.active() {
                        self.starts += 1;
                    }
                }
                self.line.clear();
                self.overflow = false
            } else if self.line.len() == 65536 {
                self.overflow = true
            } else if !self.overflow {
                self.line.push(b)
            }
        }
    }
    fn parse(&mut self, now: u64, released: &mut bool) {
        let after_release = std::mem::take(released);
        use SonioxRecordingState::*;
        let Ok(s) = std::str::from_utf8(&self.line) else {
            return;
        };
        let s = s.trim_end();
        if s.contains("[DICTATION]: Processing dictation") {
            return;
        }
        let shortcut = s.contains("[soniox_lib::commands::shortcut::logic]");
        if (shortcut && s.contains("Recording started, emitting event"))
            || s.contains("[overlay] placed at")
            || s.contains("[DICTATION]: Recording started event received")
        {
            if !self.active() {
                self.state = Starting
            }
        } else if let Some((_, transition)) = s.split_once("[DICTATION] State: ") {
            let dest = transition.split_whitespace().last();
            if transition.starts_with("Idle ")
                && matches!(dest, Some("Connecting" | "Connected" | "Recording"))
            {
                self.state = Connected
            } else if matches!(self.state, Connected) && matches!(dest, Some("Closed" | "Canceled"))
            {
                self.state = Idle;
                self.cleanup = Some(now + 15000)
            }
        } else if shortcut && s.contains("Recording stopped, emitting event") {
            self.state = Idle;
            self.cleanup = Some(now + 15000)
        } else if s.ends_with("released all held keys") || s.contains("Discard transcription") {
            if after_release && s.contains("Discard transcription") {
                return;
            }
            if self.cleanup.take().is_some_and(|until| now <= until) {
                *released = s.ends_with("released all held keys");
            } else {
                self.state = Idle;
            }
        }
    }
}
fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
}
fn identity(f: &File) -> io::Result<(u32, u32, u32)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}
fn fingerprint(f: &mut File, size: u64) -> io::Result<Vec<u8>> {
    let mut buf = vec![0; size.min(64) as usize];
    f.rewind()?;
    f.read_exact(&mut buf)?;
    Ok(buf)
}
pub struct Tail {
    path: PathBuf,
    file: Option<File>,
    offset: u64,
    head: Vec<u8>,
    check: u64,
    parser: Parser,
    reported: bool,
    folding: bool,
    rotating: bool,
    pending_restart: bool,
}
impl Tail {
    pub fn new(path: PathBuf) -> io::Result<Self> {
        let mut tail = Self {
            path,
            file: None,
            offset: 0,
            head: Vec::new(),
            check: 500,
            parser: Parser::default(),
            reported: false,
            folding: false,
            rotating: false,
            pending_restart: false,
        };
        match open(&tail.path) {
            Ok(mut f) => {
                tail.offset = f.metadata()?.len();
                tail.head = fingerprint(&mut f, tail.offset)?;
                tail.file = Some(f)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(tail)
    }
    fn clear_fold(&mut self) {
        self.folding = false;
        self.rotating = false;
        self.pending_restart = false;
    }
    pub fn poll_watched(&mut self, watch: &mut ProcessWatch, now: u64) -> io::Result<Option<bool>> {
        let exited = watch.exited();
        if exited {
            self.parser = Parser::default();
            self.reported = false;
            self.clear_fold();
        }
        match self.poll(now) {
            Ok(Some(on)) => Ok(Some(on)),
            _ if exited => Ok(Some(false)),
            result => result,
        }
    }
    pub fn poll(&mut self, now: u64) -> io::Result<Option<bool>> {
        let check = now >= self.check;
        let mut reset = false;
        if check || self.file.is_none() {
            self.check = now + 500;
            let f = open(&self.path)?;
            if let Some(old) = &mut self.file {
                if identity(&f)? != identity(old)? {
                    let starts_before = self.parser.starts;
                    let old_size = old.metadata()?.len();
                    while old_size > self.offset {
                        self.parser
                            .read_chunk(old, &mut self.offset, old_size, now)?;
                    }
                    self.pending_restart |= self.parser.starts != starts_before;
                    self.rotating = true;
                    self.file = Some(f);
                    self.offset = 0;
                    self.head.clear();
                    self.parser.line.clear();
                    self.parser.overflow = false;
                    self.folding = true;
                    reset = true
                }
            } else {
                self.file = Some(f)
            }
        }
        let f = self.file.as_mut().unwrap();
        let size = f.metadata()?.len();
        if !reset && !check && size == self.offset {
            return Ok(None);
        }
        let head = fingerprint(f, size)?;
        if !reset && (size < self.offset || !head.starts_with(&self.head)) {
            self.offset = 0;
            self.parser.line.clear();
            self.parser.overflow = false;
            self.folding = true;
        }
        let starts = self.parser.starts;
        self.head = head;
        if size > self.offset {
            self.parser.read_chunk(f, &mut self.offset, size, now)?;
            if self.rotating {
                self.pending_restart |= self.parser.starts != starts;
            }
        }
        if self.folding && self.offset < size {
            return Ok(None);
        }
        let active = self.parser.active();
        let restarted = (!self.folding && self.parser.starts != starts) || self.pending_restart;
        self.clear_fold();
        if active == self.reported && !(active && restarted) {
            return Ok(None);
        }
        self.reported = active;
        Ok(Some(active))
    }
}
#[derive(Default)]
pub struct ProcessWatch(Option<OwnedHandle>);
impl ProcessWatch {
    pub fn from_handle(handle: OwnedHandle) -> Self {
        Self(Some(handle))
    }
    fn exited(&mut self) -> bool {
        unsafe {
            if let Some(h) = &self.0 {
                let done = WaitForSingleObject(h.as_raw_handle(), 0) == WAIT_OBJECT_0;
                if done {
                    self.0 = None
                }
                return done;
            }
            false
        }
    }
    pub fn discover(&mut self) {
        if self.0.is_some() {
            return;
        }
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return;
            }
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..len])
                    .eq_ignore_ascii_case("soniox.exe")
                {
                    let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, entry.th32ProcessID);
                    if !handle.is_null() {
                        self.0 = Some(OwnedHandle::from_raw_handle(handle))
                    }
                    break;
                }
                ok = Process32NextW(snap, &mut entry)
            }
            CloseHandle(snap);
        }
    }
}
