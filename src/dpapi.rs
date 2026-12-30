//! Shared Windows user-scope data protection. Keep output compatible across local stores.
#[cfg(windows)]
mod windows {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
    };
    type Handle = *mut c_void;
    #[repr(C)]
    struct Blob {
        size: u32,
        data: *mut u8,
    }
    #[link(name = "Crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            input: *mut Blob,
            description: *const u16,
            entropy: *mut Blob,
            reserved: Handle,
            prompt: Handle,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *mut Blob,
            description: *mut *mut u16,
            entropy: *mut Blob,
            reserved: Handle,
            prompt: Handle,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }
    #[link(name = "Kernel32")]
    unsafe extern "system" {
        fn LocalFree(ptr: Handle) -> Handle;
    }
    fn crypt(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
        let mut input = Blob {
            size: bytes.len().try_into().map_err(|_| "密钥数据过大")?,
            data: bytes.as_ptr().cast_mut(),
        };
        let mut out = Blob {
            size: 0,
            data: null_mut(),
        };
        // User-scope DPAPI; forbid interactive prompts.
        let ok = unsafe {
            if encrypt {
                CryptProtectData(
                    &mut input,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    1,
                    &mut out,
                )
            } else {
                CryptUnprotectData(
                    &mut input,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    1,
                    &mut out,
                )
            }
        };
        if ok == 0 || out.data.is_null() {
            return Err("无法使用 Windows 用户密钥保护".into());
        }
        let data = unsafe { std::slice::from_raw_parts_mut(out.data, out.size as usize) };
        let vec = data.to_vec();
        data.fill(0);
        unsafe { LocalFree(out.data.cast()) };
        Ok(vec)
    }
    pub fn protect(bytes: &[u8]) -> Result<Vec<u8>, String> {
        crypt(bytes, true)
    }
    pub fn unprotect(bytes: &[u8]) -> Result<Vec<u8>, String> {
        crypt(bytes, false)
    }
}
#[cfg(windows)]
pub(crate) use windows::{protect, unprotect};

#[cfg(not(windows))]
pub(crate) fn protect(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("本机数据保护需要 Windows".into())
}
#[cfg(not(windows))]
pub(crate) fn unprotect(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("本机数据保护需要 Windows".into())
}
