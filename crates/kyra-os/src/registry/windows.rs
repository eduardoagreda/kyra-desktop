use crate::win;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};

pub(super) fn texts(key: &str, name: &str) -> Vec<String> {
    let (Ok(key), Ok(name)) = (win::wide(key), win::wide(name)) else {
        return Vec::new();
    };
    let read = |root| {
        // A path, with room to spare; a longer text is not one.
        let mut text = [0_u16; 1024];
        let mut bytes = size_of_val(&text) as u32;
        // SAFETY: both names end in NUL, the buffer is as long as said, and all outlive the call. A predefined root
        // needs no closing.
        let code = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                text.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        (code == ERROR_SUCCESS).then(|| {
            let length = text.iter().position(|&unit| unit == 0);
            String::from_utf16_lossy(&text[..length.unwrap_or(text.len())])
        })
    };
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .filter_map(read)
        .collect()
}
