//! Модуль управления автозапуском приложения при старте Windows через системный реестр.

#[cfg(target_os = "windows")]
mod win32 {
    const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001
    const KEY_READ: u32 = 0x20019;
    const KEY_WRITE: u32 = 0x20006;
    const REG_SZ: u32 = 1;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            h_key: isize,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            h_key: isize,
            lp_value_name: *const u16,
            lp_reserved: *const u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            h_key: isize,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(h_key: isize, lp_value_name: *const u16) -> i32;
        fn RegCloseKey(h_key: isize) -> i32;
    }

    const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const APP_VALUE_NAME: &str = "YaMusicDesktop";

    /// Проверяет, включен ли автозапуск в реестре Windows (HKCU\...\Run)
    pub fn is_autostart_enabled() -> bool {
        unsafe {
            let sub_key: Vec<u16> = format!("{RUN_KEY_PATH}\0").encode_utf16().collect();
            let mut hkey: isize = 0;
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub_key.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
                return false;
            }

            let val_name: Vec<u16> = format!("{APP_VALUE_NAME}\0").encode_utf16().collect();
            let mut val_type: u32 = 0;
            let mut data_len: u32 = 0;
            let res = RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null(),
                &mut val_type,
                std::ptr::null_mut(),
                &mut data_len,
            );
            RegCloseKey(hkey);
            res == 0 && data_len > 0
        }
    }

    /// Включает или выключает автозапуск приложения со стартом Windows
    pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
        let exe_path = std::env::current_exe()
            .map_err(|e| format!("Не удалось определить путь к exe: {e}"))?;
        unsafe {
            let sub_key: Vec<u16> = format!("{RUN_KEY_PATH}\0").encode_utf16().collect();
            let mut hkey: isize = 0;
            let open_res =
                RegOpenKeyExW(HKEY_CURRENT_USER, sub_key.as_ptr(), 0, KEY_WRITE, &mut hkey);
            if open_res != 0 {
                return Err(format!(
                    "Не удалось открыть ключ реестра (код ошибки {open_res})"
                ));
            }

            let val_name: Vec<u16> = format!("{APP_VALUE_NAME}\0").encode_utf16().collect();

            if enabled {
                let cmd = format!("\"{}\" --tray\0", exe_path.display());
                let cmd_utf16: Vec<u16> = cmd.encode_utf16().collect();
                let bytes_len = (cmd_utf16.len() * 2) as u32;
                let set_res = RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd_utf16.as_ptr() as *const u8,
                    bytes_len,
                );
                RegCloseKey(hkey);
                if set_res != 0 {
                    return Err(format!(
                        "Не удалось записать значение в реестр (код {set_res})"
                    ));
                }
            } else {
                let del_res = RegDeleteValueW(hkey, val_name.as_ptr());
                RegCloseKey(hkey);
                if del_res != 0 && del_res != 2 {
                    return Err(format!(
                        "Не удалось удалить значение из реестра (код {del_res})"
                    ));
                }
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "autostart_xdg.rs"]
mod xdg;

#[cfg(not(any(windows, target_os = "linux")))]
mod win32 {
    pub fn is_autostart_enabled() -> bool {
        false
    }
    pub fn set_autostart_enabled(_enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub use xdg::{
    exec_from_file, is_autostart_enabled, set_autostart_enabled, set_show_window, uses_tray,
};

#[cfg(not(target_os = "linux"))]
pub use win32::*;

// Заглушки, чтобы Linux-only UI/CLI-код не ломал сборку остальных платформ.
#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn uses_tray() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn exec_from_file() -> Option<String> {
    None
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn set_show_window(_show: bool) -> Result<(), String> {
    Err("XDG-автозапуск доступен только на Linux".into())
}
