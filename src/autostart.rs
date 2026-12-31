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
const NAME: *const u16 = w!("HushCord");
const LEGACY_NAME: *const u16 = w!("DictationDiscordMute");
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

fn stored_path(value: &[u16]) -> PathBuf {
    let value = value.strip_suffix(&[0]).unwrap_or(value);
    let path = match value {
        [QUOTE, inner @ .., QUOTE] => inner,
        other => other,
    };
    PathBuf::from(OsString::from_wide(path))
}

fn classify_entries(
    current_val: Option<&[u16]>,
    legacy_val: Option<&[u16]>,
    current: &Path,
) -> AutostartStatus {
    if let Some(legacy) = legacy_val {
        return AutostartStatus::EnabledOther(stored_path(legacy));
    }
    let Some(value) = current_val else {
        return AutostartStatus::Disabled;
    };
    let stored = stored_path(value);
    if same_path(&stored, current)
        || short_drive_path(current, |_| true).is_some_and(|p| same_path(&stored, &p))
        || short_drive_path(&stored, |_| true).is_some_and(|p| same_path(&p, current))
    {
        AutostartStatus::EnabledCurrent
    } else {
        AutostartStatus::EnabledOther(stored)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Current,
    Legacy,
}

impl Entry {
    fn name(&self) -> *const u16 {
        match self {
            Self::Current => NAME,
            Self::Legacy => LEGACY_NAME,
        }
    }
}

fn read_entry(entry: Entry) -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 32768];
    let mut size = (buf.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            entry.name(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    buf.truncate(size as usize / 2);
    Some(buf)
}

pub fn status() -> AutostartStatus {
    classify_entries(
        read_entry(Entry::Current).as_deref(),
        read_entry(Entry::Legacy).as_deref(),
        &env::current_exe().unwrap_or_default(),
    )
}

pub fn enabled() -> bool {
    matches!(status(), AutostartStatus::EnabledCurrent)
}

fn write_current() -> io::Result<()> {
    let value = command(&env::current_exe()?, Path::is_file)?;
    let result = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

fn apply_enabled(
    on: bool,
    write: impl FnOnce() -> io::Result<()>,
    mut delete: impl FnMut(Entry) -> WIN32_ERROR,
) -> io::Result<()> {
    let mut remove = |name| match delete(name) {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    };
    if on {
        write()?;
    } else {
        remove(Entry::Current)?;
    }
    remove(Entry::Legacy)
}

pub fn set_enabled(on: bool) -> io::Result<()> {
    apply_enabled(on, write_current, |entry| unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, entry.name())
    })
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
        assert_eq!(value, hushcord::wide(&format!("\"{path}\"")));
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
                hushcord::wide(&format!("\"{expected}\""))
            );
        }
        assert_eq!(
            command(drive, |p| p == drive).unwrap(),
            hushcord::wide(&format!("\"{}\"", drive.display()))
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
                classify_entries(Some(&units(Path::new(value))), None, app),
                AutostartStatus::EnabledCurrent
            );
        }
        let old = Path::new(r"D:\old.exe");
        assert_eq!(
            classify_entries(Some(&units(old)), None, app),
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

    #[test]
    fn legacy_registration_always_requires_switching() {
        let app = Path::new(r"C:\HushCord.exe");
        let current = command(app, |_| true).unwrap();
        let old = Path::new(r"D:\old.exe");
        let legacy = command(old, |_| true).unwrap();
        assert_eq!(classify_entries(None, None, app), AutostartStatus::Disabled);
        assert_eq!(
            classify_entries(Some(&current), None, app),
            AutostartStatus::EnabledCurrent
        );
        for value in [None, Some(current.as_slice())] {
            assert_eq!(
                classify_entries(value, Some(&legacy), app),
                AutostartStatus::EnabledOther(old.into())
            );
        }
        assert_eq!(
            classify_entries(None, Some(&current), app),
            AutostartStatus::EnabledOther(app.into())
        );
    }

    #[test]
    fn enable_writes_before_removing_legacy() {
        let written = std::cell::Cell::new(false);
        let mut removed = Vec::new();
        apply_enabled(
            true,
            || {
                written.set(true);
                Ok(())
            },
            |name| {
                assert!(written.get());
                removed.push(name);
                ERROR_SUCCESS
            },
        )
        .unwrap();
        assert_eq!(removed, [Entry::Legacy]);
        assert!(
            apply_enabled(
                true,
                || Err(io::ErrorKind::PermissionDenied.into()),
                |_| panic!()
            )
            .is_err()
        );
        assert!(apply_enabled(true, || Ok(()), |_| ERROR_ACCESS_DENIED).is_err());
    }

    #[test]
    fn disable_removes_both_even_when_entries_are_missing() {
        for result in [ERROR_SUCCESS, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND] {
            let mut removed = Vec::new();
            apply_enabled(
                false,
                || panic!(),
                |name| {
                    removed.push(name);
                    result
                },
            )
            .unwrap();
            assert_eq!(removed, [Entry::Current, Entry::Legacy]);
        }
    }
}
