use dictation_discord_mute::wide;
use std::{env, path::PathBuf, ptr::null_mut};
use windows_sys::{
    Win32::{Foundation::*, System::Registry::*},
    core::w,
};
const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: *const u16 = w!("DictationDiscordMute");
fn command() -> (PathBuf, Vec<u16>) {
    let path = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap())
        .join(r"Programs\dictation-discord-mute\dictation-discord-mute.exe");
    let value = wide(&format!("\"{}\"", path.display()));
    (path, value)
}
pub fn enabled() -> bool {
    let (_, expected) = command();
    let mut buf = vec![0u16; expected.len()];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        ) == ERROR_SUCCESS
            && buf == expected
    }
}
pub fn toggle() -> bool {
    let (path, value) = command();
    unsafe {
        if enabled() {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) == ERROR_SUCCESS && !enabled();
        }
        path.is_file()
            && RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            ) == ERROR_SUCCESS
            && enabled()
    }
}
