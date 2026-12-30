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
        wide(&format!(
            "dictation-discord-mute:discord-rpc-refresh-token:v1:{}",
            self.0
        ))
    }
    pub fn read(&self) -> io::Result<Option<Secret>> {
        unsafe {
            let mut ptr = std::ptr::null_mut();
            if CredReadW(self.target().as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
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
            && self.read().ok().flatten().is_some_and(|v| v.0 == s.0)
    }
}
