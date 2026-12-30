use std::{
    env,
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    ptr::null_mut,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        System::Registry::*,
    },
    core::w,
};
const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: *const u16 = w!("DictationDiscordMute");
const QUOTE: u16 = b'"' as u16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutostartStatus {
    Disabled,
    EnabledCurrent,
    EnabledOther(PathBuf),
}

fn units(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().collect()
}

fn drive_path(path: &Path) -> Option<PathBuf> {
    if let Some(Component::Prefix(p)) = path.components().next()
        && matches!(p.kind(), Prefix::VerbatimDisk(_))
        && path.is_absolute()
    {
        return Some(OsString::from_wide(&units(path)[4..]).into());
    }
    None
}

fn short_drive_path(path: &Path, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    drive_path(path).filter(|p| units(p).len() + 2 <= 260 && is_file(p))
}

fn command(path: &Path, is_file: impl Fn(&Path) -> bool) -> io::Result<Vec<u16>> {
    let plain = short_drive_path(path, &is_file);
    let exe = plain.as_deref().unwrap_or(path);
    let raw = units(exe);
    if raw.len() + 2 > 260 || raw.contains(&0) || raw.contains(&QUOTE) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if !is_file(exe) {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok([QUOTE].into_iter().chain(raw).chain([QUOTE, 0]).collect())
}

fn same_path(a: &Path, b: &Path) -> bool {
    let a = units(a);
    let b = units(b);
    unsafe {
        CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1)
            == CSTR_EQUAL
    }
}

fn classify(value: &[u16], current: &Path) -> AutostartStatus {
    let path = match value {
        [QUOTE, inner @ .., QUOTE] => inner,
        other => other,
    };
    let stored = PathBuf::from(OsString::from_wide(path));
    if same_path(&stored, current)
        || short_drive_path(current, Path::is_file).is_some_and(|p| same_path(&stored, &p))
        || short_drive_path(&stored, |p| same_path(p, current) && current.is_file()).is_some()
    {
        AutostartStatus::EnabledCurrent
    } else {
        AutostartStatus::EnabledOther(stored)
    }
}

pub fn status() -> AutostartStatus {
    let mut buf = vec![0u16; 32768];
    let mut size = (buf.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS {
        return AutostartStatus::Disabled;
    }
    buf.truncate(size as usize / 2);
    let current = env::current_exe().unwrap_or_default();
    classify(buf.strip_suffix(&[0]).unwrap_or(&buf), &current)
}

pub fn enabled() -> bool {
    matches!(status(), AutostartStatus::EnabledCurrent)
}

pub fn set_enabled(on: bool) -> io::Result<()> {
    let result = if on {
        let value = command(&env::current_exe()?, Path::is_file)?;
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND if !on => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

pub fn toggle() -> bool {
    set_enabled(!enabled()).is_ok()
}

fn under(path: &Path, dir: &Path) -> bool {
    let path = drive_path(path).unwrap_or_else(|| path.to_owned());
    let dir = drive_path(dir).unwrap_or_else(|| dir.to_owned());
    let mut parts = path.components();
    dir.is_absolute()
        && dir.components().all(|d| {
            parts
                .next()
                .is_some_and(|p| same_path(p.as_ref(), d.as_ref()))
        })
}

pub fn is_temp_path(path: &Path) -> bool {
    under(path, &env::temp_dir())
        || env::var_os("TEMP").is_some_and(|dir| under(path, Path::new(&dir)))
}
pub fn running_from_temp() -> bool {
    env::current_exe().is_ok_and(|p| is_temp_path(&p))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_quotes_and_checks_utf16_limit() {
        let path = format!("C:\\{}🎙.exe", "a".repeat(249));
        let value = command(Path::new(&path), |_| true).unwrap();
        assert_eq!(value.len(), 261);
        assert_eq!(value, dictation_discord_mute::wide(&format!("\"{path}\"")));
        for bad in [format!("{path}x"), "a\"b".into(), "a\0b".into()] {
            assert!(command(Path::new(&bad), |_| true).is_err());
        }
        assert!(command(Path::new("missing"), |_| false).is_err());
    }
    #[test]
    fn strip_only_accessible_short_drive_paths() {
        let drive = Path::new(r"\\?\C:\My App\app.exe");
        let unc = Path::new(r"\\?\UNC\server\share\app.exe");
        for (path, expected) in [(drive, r"C:\My App\app.exe"), (unc, unc.to_str().unwrap())] {
            assert_eq!(
                command(path, |_| true).unwrap(),
                dictation_discord_mute::wide(&format!("\"{expected}\""))
            );
        }
        assert_eq!(
            command(drive, |p| p == drive).unwrap(),
            dictation_discord_mute::wide(&format!("\"{}\"", drive.display()))
        );
        assert!(
            command(
                Path::new(&format!(r"\\?\C:\{}.exe", "x".repeat(252))),
                |_| true
            )
            .is_err()
        );
    }
    #[test]
    fn classify_run_value() {
        let app = Path::new(r"C:\My App\app.exe");
        for value in [r#""c:\my app\APP.exe""#, r"C:\My App\app.exe"] {
            assert_eq!(
                classify(&units(Path::new(value)), app),
                AutostartStatus::EnabledCurrent
            );
        }
        let old = Path::new(r"D:\old.exe");
        assert_eq!(
            classify(&units(old), app),
            AutostartStatus::EnabledOther(old.into())
        );
    }
    #[test]
    fn temp_uses_directory_boundaries() {
        assert!(is_temp_path(&env::temp_dir().join("dir/app.exe")));
        let dir = Path::new(r"C:\Temp");
        assert!(under(Path::new(r"\\?\c:\TEMP\app.exe"), dir));
        assert!(!under(Path::new(r"C:\Temp2\app.exe"), dir));
    }
}
