use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    Rpc,
    RpcReadKeybind,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectorKind {
    #[default]
    Wasapi,
    SonioxLog,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wasapi {
    pub watch_processes: Vec<String>,
}
impl Default for Wasapi {
    fn default() -> Self {
        Self {
            watch_processes: vec!["TextInputHost.exe".into()],
        }
    }
}
pub fn executable(name: &str) -> Option<String> {
    if name.is_empty()
        || name.trim() != name
        || matches!(name, "(unknown)" | "(multi-process)")
        || name.contains(['\\', '/', ':', '"', '<', '>', '|', '?', '*'])
        || name
            .chars()
            .any(|c| c.is_control() || (c.is_whitespace() && c != ' '))
    {
        return None;
    }
    let mut exe = name.to_ascii_lowercase();
    if !exe.ends_with(".exe") {
        exe.push_str(".exe")
    }
    match exe.as_str() {
        ".exe"
        | "discord.exe"
        | "discordptb.exe"
        | "discordcanary.exe"
        | "discorddevelopment.exe" => None,
        _ => Some(exe),
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub detector: DetectorKind,
    #[serde(default)]
    pub wasapi: Wasapi,
    pub mode: ControlMode,
    pub unmute_delay_ms: u64,
    pub soniox: Soniox,
    pub discord_rpc: Discord,
    pub keybind: Keybind,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Soniox {
    #[serde(default)]
    pub log_path: PathBuf,
    pub poll_interval_ms: u64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discord {
    pub client_id: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keybind {
    pub toggle_mute: String,
}
impl Keybind {
    pub fn vk(&self) -> Option<u16> {
        (1..=24)
            .find(|i| self.toggle_mute == format!("F{i}"))
            .map(|i| 0x6f + i)
    }
}
impl Config {
    fn default_log_path(local: &Path) -> PathBuf {
        local.join(r"com.soniox.sonioxdesktop\logs\Soniox.log")
    }

    pub fn default_for(local: &Path) -> Self {
        Self {
            detector: DetectorKind::Wasapi,
            wasapi: Wasapi::default(),
            mode: ControlMode::Rpc,
            unmute_delay_ms: 100,
            soniox: Soniox {
                log_path: Self::default_log_path(local),
                poll_interval_ms: 15,
            },
            discord_rpc: Discord {
                client_id: String::new(),
            },
            keybind: Keybind {
                toggle_mute: "F24".into(),
            },
        }
    }

    pub fn load(path: &Path, local: &Path) -> io::Result<Self> {
        if !path.try_exists()? {
            Self::default_for(local).save(path, local)?;
        }
        let mut cfg: Self =
            toml::from_str(&fs::read_to_string(path)?).map_err(|_| io::ErrorKind::InvalidData)?;
        cfg.validate(local)?;
        Ok(cfg)
    }

    pub fn validate(&mut self, local: &Path) -> io::Result<()> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        if self.soniox.log_path.as_os_str().is_empty() {
            self.soniox.log_path = Self::default_log_path(local);
        }
        if self.detector == DetectorKind::Wasapi {
            let names = &mut self.wasapi.watch_processes;
            if !(1..=64).contains(&names.len()) {
                return Err(invalid());
            }
            for name in names.iter_mut() {
                *name = executable(name).ok_or_else(invalid)?;
            }
            let mut seen = HashSet::new();
            names.retain(|name| seen.insert(name.clone()));
        }
        let id = &self.discord_rpc.client_id;
        if self.unmute_delay_ms > 5000
            || !(10..=500).contains(&self.soniox.poll_interval_ms)
            || !self.soniox.log_path.is_absolute()
            || self
                .soniox
                .log_path
                .as_os_str()
                .to_string_lossy()
                .contains('\0')
            || self.keybind.vk().is_none()
            || (!id.is_empty()
                && (!id.bytes().all(|b| b.is_ascii_digit())
                    || id.starts_with('0')
                    || id.parse::<u64>().is_err()))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn validate_connectable(&mut self, local: &Path) -> io::Result<()> {
        self.validate(local)?;
        if self.discord_rpc.client_id.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    pub fn save(&self, path: &Path, local: &Path) -> io::Result<()> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut cfg = self.clone();
        cfg.validate(local)?;
        let text = toml::to_string_pretty(&cfg).map_err(io::Error::other)?;
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(parent)?;
        let (tmp, mut file) = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let tmp = parent.join(format!("config.{}.{n}.tmp", std::process::id()));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
            {
                Ok(file) => break (tmp, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let written = file
            .write_all(text.as_bytes())
            .and_then(|_| file.sync_all());
        drop(file);
        let result = written.and_then(|_| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn save_replaces_and_normalizes_without_mutating_input() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        let path = root.join("settings/config.toml");
        let mut cfg = Config::load(&path, root).unwrap();
        assert!(cfg.validate_connectable(root).is_err());
        cfg.discord_rpc.client_id = "42".into();
        cfg.validate_connectable(root).unwrap();
        cfg.wasapi.watch_processes = vec!["Test".into(), "test.exe".into()];
        let old = fs::File::open(&path).unwrap();
        cfg.save(&path, root).unwrap();
        assert_eq!(cfg.wasapi.watch_processes.len(), 2);
        assert!(
            io::read_to_string(old)
                .unwrap()
                .contains("client_id = \"\"")
        );
        let saved = Config::load(&path, root).unwrap();
        assert_eq!(saved.wasapi.watch_processes, ["test.exe"]);
        assert_eq!(saved.discord_rpc.client_id, "42");
    }

    #[test]
    fn failed_save_preserves_original_and_removes_temp() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        let path = root.join("config.toml");
        let mut cfg = Config::load(&path, root).unwrap();
        let original = fs::read(&path).unwrap();
        cfg.discord_rpc.client_id = "01".into();
        assert!(cfg.save(&path, root).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        cfg.discord_rpc.client_id = "42".into();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(cfg.save(&path, root).is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn legacy_soniox_without_wasapi_or_log_path_round_trips() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        let path = root.join("config.toml");
        fs::write(
            &path,
            r#"detector = "soniox_log"
mode = "rpc"
unmute_delay_ms = 100
[soniox]
poll_interval_ms = 15
[discord_rpc]
client_id = ""
[keybind]
toggle_mute = "F24"
"#,
        )
        .unwrap();
        Config::load(&path, root)
            .unwrap()
            .save(&path, root)
            .unwrap();
        let cfg = Config::load(&path, root).unwrap();
        assert_eq!(cfg.detector, DetectorKind::SonioxLog);
        assert_eq!(cfg.soniox.log_path, Config::default_log_path(root));
    }
}
