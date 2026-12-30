use serde::{Deserialize, Serialize};
use std::{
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

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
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
    pub fn load(path: &Path, local: &Path) -> io::Result<Self> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let default_log_path = || local.join(r"com.soniox.sonioxdesktop\logs\Soniox.log");
        if !path.try_exists()? {
            fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
            let cfg = Self {
                mode: ControlMode::Rpc,
                unmute_delay_ms: 100,
                soniox: Soniox {
                    log_path: default_log_path(),
                    poll_interval_ms: 15,
                },
                discord_rpc: Discord {
                    client_id: String::new(),
                },
                keybind: Keybind {
                    toggle_mute: "F24".into(),
                },
            };
            fs::File::create_new(path)?.write_all(
                toml::to_string_pretty(&cfg)
                    .map_err(|_| invalid())?
                    .as_bytes(),
            )?;
        }
        let mut cfg: Self = toml::from_str(&fs::read_to_string(path)?).map_err(|_| invalid())?;
        if cfg.soniox.log_path.as_os_str().is_empty() {
            cfg.soniox.log_path = default_log_path();
        }
        let id = &cfg.discord_rpc.client_id;
        if cfg.unmute_delay_ms > 5000
            || !(10..=500).contains(&cfg.soniox.poll_interval_ms)
            || !cfg.soniox.log_path.is_absolute()
            || cfg
                .soniox
                .log_path
                .as_os_str()
                .to_string_lossy()
                .contains('\0')
            || cfg.keybind.vk().is_none()
            || (!id.is_empty()
                && (!id.bytes().all(|b| b.is_ascii_digit())
                    || id.starts_with('0')
                    || id.parse::<u64>().is_err()))
        {
            return Err(invalid());
        }
        Ok(cfg)
    }
}
