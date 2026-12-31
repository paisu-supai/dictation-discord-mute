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

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum LegacyDetector {
    Wasapi,
    SonioxLog,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacySoniox {
    #[serde(default, rename = "log_path")]
    _log_path: Option<serde::de::IgnoredAny>,
    #[serde(default, rename = "poll_interval_ms")]
    _poll_interval_ms: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    detector: Option<LegacyDetector>,
    #[serde(default)]
    wasapi: Option<Wasapi>,
    mode: ControlMode,
    unmute_delay_ms: u64,
    #[serde(default, rename = "soniox")]
    _soniox: Option<LegacySoniox>,
    discord_rpc: Discord,
    keybind: Keybind,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wasapi {
    pub watch_processes: Vec<String>,
}
impl Default for Wasapi {
    fn default() -> Self {
        Self {
            watch_processes: vec!["textinputhost.exe".into()],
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
#[derive(Clone, Serialize)]
pub struct Config {
    pub mode: ControlMode,
    pub unmute_delay_ms: u64,
    pub wasapi: Wasapi,
    pub discord_rpc: Discord,
    pub keybind: Keybind,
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
impl Default for Config {
    fn default() -> Self {
        Self {
            wasapi: Wasapi::default(),
            mode: ControlMode::Rpc,
            unmute_delay_ms: 100,
            discord_rpc: Discord {
                client_id: String::new(),
            },
            keybind: Keybind {
                toggle_mute: "F24".into(),
            },
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> io::Result<Self> {
        if !path.try_exists()? {
            Self::default().save(path)?;
        }
        Self::load_existing(path)
    }

    pub fn load_existing(path: &Path) -> io::Result<Self> {
        let raw: RawConfig =
            toml::from_str(&fs::read_to_string(path)?).map_err(|_| io::ErrorKind::InvalidData)?;
        let mut cfg = Self {
            mode: raw.mode,
            unmute_delay_ms: raw.unmute_delay_ms,
            wasapi: raw.wasapi.unwrap_or_default(),
            discord_rpc: raw.discord_rpc,
            keybind: raw.keybind,
        };
        cfg.normalize(matches!(raw.detector, Some(LegacyDetector::SonioxLog)))?;
        Ok(cfg)
    }

    pub fn validate(&mut self) -> io::Result<()> {
        self.normalize(false)
    }

    fn normalize(&mut self, migrate_soniox: bool) -> io::Result<()> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let names = &mut self.wasapi.watch_processes;
        if !migrate_soniox && !(1..=64).contains(&names.len()) {
            return Err(invalid());
        }
        for name in names.iter_mut() {
            *name = executable(name).ok_or_else(invalid)?;
        }
        let mut seen = HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
        if migrate_soniox && !seen.contains("soniox.exe") {
            if *names == Wasapi::default().watch_processes {
                names.clear();
            }
            names.push("soniox.exe".into());
        }
        let id = &self.discord_rpc.client_id;
        if names.len() > 64
            || self.unmute_delay_ms > 5000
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

    pub fn validate_connectable(&mut self) -> io::Result<()> {
        self.validate()?;
        if self.discord_rpc.client_id.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    pub fn backup_existing(path: &Path) -> io::Result<Option<PathBuf>> {
        let mut source = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        for n in 0u64.. {
            let mut candidate = name.to_owned();
            if n > 0 {
                candidate.push(format!(".{n}"));
            }
            candidate.push(".bak");
            let backup = path.with_file_name(candidate);
            match fs::File::create_new(&backup) {
                Ok(mut file) => {
                    if let Err(e) = io::copy(&mut source, &mut file).and_then(|_| file.sync_all()) {
                        drop(file);
                        let _ = fs::remove_file(&backup);
                        return Err(e);
                    }
                    return Ok(Some(backup));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut cfg = self.clone();
        cfg.validate()?;
        let text = toml::to_string_pretty(&cfg).map_err(io::Error::other)?;
        atomic_write(path, true, |file| file.write_all(text.as_bytes()))
    }
}

fn atomic_write(
    path: &Path,
    replace: bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let (tmp, mut file) = loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!("hushcord.{}.{n}.tmp", std::process::id()));
        match fs::File::create_new(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let written = write(&mut file).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| {
        if !replace && path.try_exists()? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(&tmp, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn copy_new(source: &Path, destination: &Path) -> io::Result<()> {
    let mut input = fs::File::open(source)?;
    atomic_write(destination, false, |output| {
        io::copy(&mut input, output).map(|_| ())
    })
}

pub fn config_path(roaming: &Path) -> PathBuf {
    roaming.join(r"hushcord\config.toml")
}

pub fn migrate_legacy_storage(roaming: &Path, local: &Path) -> io::Result<bool> {
    const LEGACY: &str = "dictation-discord-mute";
    let current = config_path(roaming);
    let legacy = roaming.join(LEGACY).join("config.toml");
    if current.try_exists()? || !legacy.try_exists()? {
        return Ok(false);
    }

    let legacy_local = local.join(LEGACY);
    if legacy_local.try_exists()? {
        for entry in fs::read_dir(legacy_local)? {
            let entry = entry?;
            let id = entry.file_name();
            if !id.as_encoded_bytes().iter().all(u8::is_ascii_digit) || !entry.file_type()?.is_dir()
            {
                continue;
            }
            let source = entry.path().join("auth-state.json");
            let destination = local.join("hushcord").join(id).join("auth-state.json");
            if source.try_exists()? && !destination.try_exists()? {
                copy_new(&source, &destination)?;
            }
        }
    }
    copy_new(&legacy, &current)?;
    Ok(true)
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
        let mut cfg = Config::load(&path).unwrap();
        assert!(cfg.validate_connectable().is_err());
        cfg.discord_rpc.client_id = "42".into();
        cfg.validate_connectable().unwrap();
        cfg.wasapi.watch_processes = vec!["Test".into(), "test.exe".into()];
        let old = fs::File::open(&path).unwrap();
        cfg.save(&path).unwrap();
        assert_eq!(cfg.wasapi.watch_processes.len(), 2);
        assert!(
            io::read_to_string(old)
                .unwrap()
                .contains("client_id = \"\"")
        );
        let saved = Config::load(&path).unwrap();
        assert_eq!(saved.wasapi.watch_processes, ["test.exe"]);
        assert_eq!(saved.discord_rpc.client_id, "42");
    }

    #[test]
    fn failed_save_preserves_original_and_removes_temp() {
        let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
        let root = dir.path();
        let path = root.join("config.toml");
        let mut cfg = Config::load(&path).unwrap();
        let original = fs::read(&path).unwrap();
        cfg.discord_rpc.client_id = "01".into();
        assert!(cfg.save(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        cfg.discord_rpc.client_id = "42".into();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(cfg.save(&path).is_err());
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }
}
