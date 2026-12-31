use crate::wide;
use std::io;
use windows_sys::Win32::{Foundation::*, Security::Credentials::*};
use zeroize::{Zeroize, Zeroizing};
pub struct Secret(pub(crate) Zeroizing<String>);
impl Secret {
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        if bytes.is_empty() || bytes.len() > 2560 || bytes.iter().any(|b| matches!(b, 0 | 10 | 13))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self(Zeroizing::new(
            std::str::from_utf8(bytes)
                .map_err(|_| io::ErrorKind::InvalidData)?
                .to_owned(),
        )))
    }
}
pub struct Store(pub String);
impl Store {
    fn target(&self) -> Vec<u16> {
        wide(&format!("hushcord:discord-rpc-refresh-token:v1:{}", self.0))
    }

    fn legacy_target(&self) -> Vec<u16> {
        wide(&format!(
            "dictation-discord-mute:discord-rpc-refresh-token:v1:{}",
            self.0
        ))
    }
    pub fn read(&self) -> io::Result<Option<Secret>> {
        self.read_with(Self::read_target)
    }

    fn read_with(
        &self,
        mut read: impl FnMut(&[u16]) -> io::Result<Option<Secret>>,
    ) -> io::Result<Option<Secret>> {
        match read(&self.target())? {
            Some(secret) => Ok(Some(secret)),
            None => read(&self.legacy_target()),
        }
    }

    fn read_target(target: &[u16]) -> io::Result<Option<Secret>> {
        unsafe {
            let mut ptr = std::ptr::null_mut();
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
                if GetLastError() == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                return Err(io::Error::last_os_error());
            }
            let c = &*ptr;
            let result = if c.CredentialBlob.is_null() {
                Err(io::ErrorKind::InvalidData.into())
            } else {
                let data =
                    std::slice::from_raw_parts_mut(c.CredentialBlob, c.CredentialBlobSize as usize);
                let result = Secret::parse(data);
                data.zeroize();
                result.map(Some)
            };
            CredFree(ptr.cast());
            result
        }
    }
    pub fn save(&self, s: &Secret) -> bool {
        let mut target = self.target();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            TargetName: target.as_mut_ptr(),
            CredentialBlob: s.0.as_ptr().cast_mut(),
            CredentialBlobSize: s.0.len() as u32,
            ..Default::default()
        };
        (unsafe { CredWriteW(&c, 0) != 0 })
            && Self::read_target(&target)
                .ok()
                .flatten()
                .is_some_and(|v| v.0 == s.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_scoped_to_client() {
        let store = Store("42".into());
        assert_eq!(
            store.target(),
            wide("hushcord:discord-rpc-refresh-token:v1:42")
        );
        assert_eq!(
            store.legacy_target(),
            wide("dictation-discord-mute:discord-rpc-refresh-token:v1:42")
        );
    }

    #[test]
    fn current_token_takes_priority() {
        let store = Store("42".into());
        let token = store
            .read_with(|target| {
                assert_eq!(target, store.target());
                Secret::parse(b"current").map(Some)
            })
            .unwrap()
            .unwrap();
        assert_eq!(token.0.as_str(), "current");
    }

    #[test]
    fn only_missing_current_token_allows_legacy_read() {
        let store = Store("42".into());
        let mut calls = Vec::new();
        let token = store
            .read_with(|target| {
                calls.push(target.to_vec());
                if target == store.target() {
                    Ok(None)
                } else {
                    Secret::parse(b"legacy").map(Some)
                }
            })
            .unwrap()
            .unwrap();
        assert_eq!(calls, [store.target(), store.legacy_target()]);
        assert_eq!(token.0.as_str(), "legacy");
    }

    #[test]
    fn current_read_error_stops_lookup() {
        let store = Store("42".into());
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::PermissionDenied] {
            let result = store.read_with(|target| {
                assert_eq!(target, store.target());
                Err(kind.into())
            });
            assert!(matches!(result, Err(e) if e.kind() == kind));
        }
    }
}
