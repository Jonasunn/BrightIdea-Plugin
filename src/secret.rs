//! Keeps the BrightSign sign-in between starts without storing it readable on disk:
//! on Windows the token is sealed with the user's own Windows key (DPAPI), so only
//! this Windows user on this computer can open it. Elsewhere nothing is remembered.

use base64::Engine as _;

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};

    fn run(data: &[u8], protect: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // CRYPTPROTECT_UI_FORBIDDEN = 0x1
        let ok = unsafe {
            if protect {
                CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0x1, &mut output)
            } else {
                CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0x1, &mut output)
            }
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let out = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
        unsafe {
            LocalFree(output.pbData as _);
        }
        Some(out)
    }

    pub fn seal(data: &[u8]) -> Option<Vec<u8>> {
        run(data, true)
    }
    pub fn open(data: &[u8]) -> Option<Vec<u8>> {
        run(data, false)
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn seal(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn open(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

pub fn seal(text: &str) -> Option<String> {
    imp::seal(text.as_bytes()).map(|b| base64::engine::general_purpose::STANDARD.encode(b))
}

pub fn open(sealed: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(sealed).ok()?;
    imp::open(&bytes).and_then(|b| String::from_utf8(b).ok())
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn round_trip() {
        let s = super::seal("leyndó").unwrap();
        assert!(!s.contains("leyndó"));
        assert_eq!(super::open(&s).unwrap(), "leyndó");
    }
}
