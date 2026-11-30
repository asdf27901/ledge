use anyhow::Result;

#[cfg(windows)]
pub fn set_logon_startup(enabled: bool) -> Result<()> {
    use anyhow::anyhow;
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_WRITE, REG_SZ,
    };

    let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let value_name = w!("Ledge");

    unsafe {
        let mut hkey = HKEY::default();
        let st = RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_WRITE, &mut hkey);
        if st.is_err() {
            return Err(anyhow!("无法打开开机自启注册表项"));
        }

        let res = if enabled {
            let exe = std::env::current_exe()?;
            let quoted = format!("\"{}\"", exe.to_string_lossy());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let st2 = RegSetValueExW(hkey, value_name, 0, REG_SZ, Some(bytes));
            if st2.is_err() {
                Err(anyhow!("写入开机自启失败"))
            } else {
                Ok(())
            }
        } else {
            let _ = RegDeleteValueW(hkey, value_name);
            Ok(())
        };

        let _ = RegCloseKey(hkey);
        let _ = PCWSTR::null();
        res
    }
}

#[cfg(windows)]
pub fn is_logon_startup_enabled() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut size = 0u32;
        let exists = RegQueryValueExW(hkey, w!("Ledge"), None, None, None, Some(&mut size)).is_ok()
            && size > 2;
        let _ = RegCloseKey(hkey);
        exists
    }
}

#[cfg(not(windows))]
pub fn set_logon_startup(_enabled: bool) -> Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub fn is_logon_startup_enabled() -> bool {
    false
}
