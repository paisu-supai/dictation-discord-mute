use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Copy, Clone, Hash, PartialEq, Eq, Debug)]
pub enum Status {
    Starting,
    Setup,
    InvalidConfig,
    Waiting,
    Ready,
    Recording,
    Muted,
    Paused,
    RestoreUnconfirmed,
    Reauthorize,
    LogUnavailable,
    RegistryError,
    CommandError,
}
impl Status {
    pub fn label(self) -> &'static str {
        use Status::*;
        match self {
            Starting => "起動中",
            Setup => "要設定・client_id",
            InvalidConfig => "設定エラー",
            Waiting => "Discord 接続待ち",
            Ready => "待機中",
            Recording => "録音中・自動ミュート未確認",
            Muted => "自動ミュート中",
            Paused => "一時停止中",
            RestoreUnconfirmed => "ミュート復元未確認",
            Reauthorize => "Discord 再認証が必要です",
            LogUnavailable => "Soniox ログを開けません",
            RegistryError => "自動起動の変更に失敗しました",
            CommandError => "ミュート操作に失敗しました",
        }
    }
}
pub struct Log {
    path: PathBuf,
    last: HashMap<Status, u64>,
}
impl Log {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            last: HashMap::new(),
        }
    }
    pub fn record_warning(&mut self, state: &mut crate::state::Controller) -> bool {
        if std::mem::take(&mut state.warning) {
            self.write(Status::RestoreUnconfirmed);
            true
        } else {
            false
        }
    }
    pub fn write(&mut self, status: Status) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if self
            .last
            .get(&status)
            .is_some_and(|t| now.saturating_sub(*t) < 30)
        {
            return;
        }
        self.last.insert(status, now);
        let line = format!("{now} {status:?}\n");
        if fs::metadata(&self.path).is_ok_and(|m| m.len() + line.len() as u64 > 1 << 20) {
            let _ = fs::rename(&self.path, self.path.with_extension("log.1"));
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

use std::time::Instant;
#[derive(Default)]
pub(crate) struct Probe {
    pub output: Option<Box<dyn FnMut(String) + Send>>,
    starts: HashMap<&'static str, Instant>,
}
impl Probe {
    pub fn begin(&mut self, name: &'static str) {
        if self.output.is_some() {
            self.starts.insert(name, Instant::now());
        }
    }
    pub fn end(&mut self, name: &'static str, ok: bool) {
        if let Some(start) = self.starts.remove(name) {
            self.report(name, ok, start);
        }
    }
    pub fn report(&mut self, name: &'static str, ok: bool, start: Instant) {
        if let Some(output) = &mut self.output {
            let result = if ok { "ok" } else { "failed" };
            output(format!(
                "{name} {result} {} ms",
                start.elapsed().as_millis()
            ));
        }
    }
    pub fn cancel(&mut self) {
        for (name, start) in std::mem::take(&mut self.starts) {
            self.report(name, false, start);
        }
    }
}
