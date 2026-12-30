use windows_sys::Win32::{Foundation::*, Security::*, System::Threading::*};
pub fn medium() -> bool {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut buf = [0usize; 64];
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut size,
        );
        CloseHandle(token);
        if ok == 0 {
            return false;
        }
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let n = *GetSidSubAuthorityCount(sid);
        n > 0 && *GetSidSubAuthority(sid, (n - 1) as u32) >= 0x2000
    }
}
