#[cfg(target_os = "windows")]
mod win32 {
    use eframe::egui;
    use std::sync::OnceLock;
    use tokio::sync::mpsc::UnboundedSender;

    use crate::core::audio::PlayerCommand;

    const WM_APP: u32 = 0x8000;
    const WM_TRAY_CALLBACK: u32 = WM_APP + 101;

    const NIM_ADD: u32 = 0x00000000;
    const NIM_MODIFY: u32 = 0x00000001;
    const NIM_DELETE: u32 = 0x00000002;

    const NIF_MESSAGE: u32 = 0x00000001;
    const NIF_ICON: u32 = 0x00000002;
    const NIF_TIP: u32 = 0x00000004;

    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_RBUTTONUP: u32 = 0x0205;

    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_NONOTIFY: u32 = 0x0080;
    const TPM_RIGHTALIGN: u32 = 0x0008;
    const TPM_BOTTOMALIGN: u32 = 0x0020;

    const MF_STRING: u32 = 0x00000000;
    const MF_SEPARATOR: u32 = 0x00000800;

    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;

    const WM_HOTKEY: u32 = 0x0312;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_NOREPEAT: u32 = 0x4000;

    const HOTKEY_PLAY_PAUSE: i32 = 101;
    const HOTKEY_NEXT_TRACK: i32 = 102;
    const HOTKEY_PREV_TRACK: i32 = 103;
    const HOTKEY_TOGGLE_LIKE: i32 = 104;
    const HOTKEY_TOGGLE_WINDOW: i32 = 105;
    const HOTKEY_VOL_UP: i32 = 106;
    const HOTKEY_VOL_DOWN: i32 = 107;

    const NIF_INFO: u32 = 0x00000010;
    const NIIF_INFO: u32 = 0x00000001;
    const NIN_BALLOONUSERCLICK: u32 = 0x0405;

    const MF_CHECKED: u32 = 0x00000008;
    const MF_UNCHECKED: u32 = 0x00000000;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: isize,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: isize,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        h_balloon_icon: isize,
    }

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: isize,
        h_icon: isize,
        h_cursor: isize,
        hbr_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: isize,
    }

    #[repr(C)]
    struct WinMsg {
        hwnd: isize,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
    }

    #[repr(C)]
    struct IconInfo {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        hbm_mask: isize,
        hbm_color: isize,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassExW(lp_wcx: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: isize,
            h_menu: isize,
            h_instance: isize,
            lp_param: *mut std::ffi::c_void,
        ) -> isize;
        fn DefWindowProcW(h_wnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn GetMessageW(
            lp_msg: *mut std::ffi::c_void,
            h_wnd: isize,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn TranslateMessage(lp_msg: *const std::ffi::c_void) -> i32;
        fn DispatchMessageW(lp_msg: *const std::ffi::c_void) -> isize;
        fn GetCursorPos(lp_point: *mut Point) -> i32;
        fn SetForegroundWindow(h_wnd: isize) -> i32;
        fn ShowWindow(h_wnd: isize, n_cmd_show: i32) -> i32;
        pub fn IsWindowVisible(h_wnd: isize) -> i32;
        fn CreatePopupMenu() -> isize;
        fn AppendMenuW(
            h_menu: isize,
            u_flags: u32,
            u_id_new_item: usize,
            lp_new_item: *const u16,
        ) -> i32;
        fn TrackPopupMenu(
            h_menu: isize,
            u_flags: u32,
            x: i32,
            y: i32,
            n_reserved: i32,
            h_wnd: isize,
            prc_rect: *const std::ffi::c_void,
        ) -> i32;
        fn DestroyMenu(h_menu: isize) -> i32;
        fn PostMessageW(h_wnd: isize, msg: u32, w_param: usize, l_param: isize) -> i32;
        fn CreateIconIndirect(piconinfo: *const IconInfo) -> isize;
        fn DestroyIcon(h_icon: isize) -> i32;
        fn LoadIconW(h_instance: isize, lp_icon_name: *const u16) -> isize;
        fn RegisterHotKey(h_wnd: isize, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(h_wnd: isize, id: i32) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateBitmap(
            n_width: i32,
            n_height: i32,
            n_planes: u32,
            n_bit_count: u32,
            lp_bits: *const u8,
        ) -> isize;
        fn DeleteObject(ho: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *mut NotifyIconDataW) -> i32;
    }

    static GLOBAL_TRAY_STATE: OnceLock<TrayState> = OnceLock::new();

    struct TrayState {
        app_hwnd: isize,
        egui_ctx: egui::Context,
        player_cmd_tx: UnboundedSender<PlayerCommand>,
    }

    pub struct TrayService {
        app_hwnd: isize,
        tray_hwnd: isize,
    }

    impl TrayService {
        pub fn new(
            app_hwnd: isize,
            egui_ctx: egui::Context,
            player_cmd_tx: UnboundedSender<PlayerCommand>,
        ) -> Result<Self, String> {
            let (hwnd_tx, hwnd_rx) = std::sync::mpsc::channel();

            std::thread::spawn(move || {
                unsafe {
                    let instance = GetModuleHandleW(std::ptr::null());
                    let class_name: Vec<u16> = "YaMusicTrayWindowClass\0".encode_utf16().collect();

                    let wc = WndClassExW {
                        cb_size: std::mem::size_of::<WndClassExW>() as u32,
                        style: 0,
                        lpfn_wnd_proc: tray_wnd_proc,
                        cb_cls_extra: 0,
                        cb_wnd_extra: 0,
                        h_instance: instance,
                        h_icon: 0,
                        h_cursor: 0,
                        hbr_background: 0,
                        lpsz_menu_name: std::ptr::null(),
                        lpsz_class_name: class_name.as_ptr(),
                        h_icon_sm: 0,
                    };
                    RegisterClassExW(&wc);

                    let hwnd = CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        class_name.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        instance,
                        std::ptr::null_mut(),
                    );

                    if hwnd == 0 {
                        let _ =
                            hwnd_tx.send(Err("Не удалось создать служебное окно трея".to_string()));
                        return;
                    }

                    // Создаем фирменную жёлтую иконку 16x16 для трея (желтый круг с глифом ноты)
                    let h_icon = create_yamusic_tray_icon();

                    let _ = GLOBAL_TRAY_STATE.set(TrayState {
                        app_hwnd,
                        egui_ctx,
                        player_cmd_tx,
                    });

                    let mut nid: NotifyIconDataW = std::mem::zeroed();
                    nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
                    nid.hwnd = hwnd;
                    nid.u_id = 1;
                    nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                    nid.u_callback_message = WM_TRAY_CALLBACK;
                    nid.h_icon = h_icon;

                    let tip = "YaMusic Desktop\0".encode_utf16().collect::<Vec<u16>>();
                    let len = tip.len().min(nid.sz_tip.len());
                    nid.sz_tip[..len].copy_from_slice(&tip[..len]);

                    Shell_NotifyIconW(NIM_ADD, &mut nid);

                    // Регистрируем глобальные системные горячие клавиши Windows
                    let ctrl_shift = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
                    let _ = RegisterHotKey(
                        hwnd,
                        HOTKEY_PLAY_PAUSE,
                        ctrl_shift,
                        0x20, /* VK_SPACE */
                    );
                    let _ = RegisterHotKey(
                        hwnd,
                        HOTKEY_NEXT_TRACK,
                        ctrl_shift,
                        0x27, /* VK_RIGHT */
                    );
                    let _ = RegisterHotKey(
                        hwnd,
                        HOTKEY_PREV_TRACK,
                        ctrl_shift,
                        0x25, /* VK_LEFT */
                    );
                    let _ =
                        RegisterHotKey(hwnd, HOTKEY_TOGGLE_LIKE, ctrl_shift, 0x4C /* 'L' */);
                    let _ =
                        RegisterHotKey(hwnd, HOTKEY_TOGGLE_WINDOW, ctrl_shift, 0x48 /* 'H' */);
                    let _ = RegisterHotKey(hwnd, HOTKEY_VOL_UP, ctrl_shift, 0x26 /* VK_UP */);
                    let _ =
                        RegisterHotKey(hwnd, HOTKEY_VOL_DOWN, ctrl_shift, 0x28 /* VK_DOWN */);

                    let _ = hwnd_tx.send(Ok(hwnd));

                    let mut msg = std::mem::zeroed::<WinMsg>();
                    while GetMessageW((&mut msg as *mut WinMsg) as *mut std::ffi::c_void, 0, 0, 0)
                        > 0
                    {
                        TranslateMessage((&msg as *const WinMsg) as *const std::ffi::c_void);
                        DispatchMessageW((&msg as *const WinMsg) as *const std::ffi::c_void);
                    }

                    // Снимаем регистрацию горячих клавиш при завершении цикла сообщений
                    UnregisterHotKey(hwnd, HOTKEY_PLAY_PAUSE);
                    UnregisterHotKey(hwnd, HOTKEY_NEXT_TRACK);
                    UnregisterHotKey(hwnd, HOTKEY_PREV_TRACK);
                    UnregisterHotKey(hwnd, HOTKEY_TOGGLE_LIKE);
                    UnregisterHotKey(hwnd, HOTKEY_TOGGLE_WINDOW);
                    UnregisterHotKey(hwnd, HOTKEY_VOL_UP);
                    UnregisterHotKey(hwnd, HOTKEY_VOL_DOWN);

                    // При выходе из цикла удаляем иконку из трея
                    Shell_NotifyIconW(NIM_DELETE, &mut nid);
                    if h_icon != 0 {
                        DestroyIcon(h_icon);
                    }
                }
            });

            let hwnd = hwnd_rx.recv().map_err(|e| e.to_string())??;
            Ok(Self {
                app_hwnd,
                tray_hwnd: hwnd,
            })
        }

        /// Показывает главное окно приложения
        pub fn show_window(&self) {
            unsafe {
                ShowWindow(self.app_hwnd, SW_RESTORE);
                ShowWindow(self.app_hwnd, SW_SHOW);
                SetForegroundWindow(self.app_hwnd);
            }
        }

        /// Скрывает главное окно приложения в системный трей
        pub fn hide_window(&self) {
            unsafe {
                ShowWindow(self.app_hwnd, SW_HIDE);
            }
        }

        /// Проверяет, отображается ли главное окно приложения
        pub fn is_window_visible(&self) -> bool {
            unsafe { IsWindowVisible(self.app_hwnd) != 0 }
        }

        /// Обновляет всплывающую подсказку иконки в системном трее
        pub fn update_tooltip(&self, text: &str) {
            unsafe {
                let mut nid: NotifyIconDataW = std::mem::zeroed();
                nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
                nid.hwnd = self.tray_hwnd;
                nid.u_id = 1;
                nid.u_flags = NIF_TIP;

                let mut tip_utf16: Vec<u16> = text.encode_utf16().collect();
                tip_utf16.push(0);
                let len = tip_utf16.len().min(nid.sz_tip.len());
                nid.sz_tip[..len].copy_from_slice(&tip_utf16[..len]);

                Shell_NotifyIconW(NIM_MODIFY, &mut nid);
            }
        }

        /// Выводит системное всплывающее Toast/Balloon уведомление Windows при смене трека
        pub fn show_notification(&self, title: &str, text: &str) {
            unsafe {
                let mut nid: NotifyIconDataW = std::mem::zeroed();
                nid.cb_size = std::mem::size_of::<NotifyIconDataW>() as u32;
                nid.hwnd = self.tray_hwnd;
                nid.u_id = 1;
                nid.u_flags = NIF_INFO;
                nid.dw_info_flags = NIIF_INFO;

                let mut title_utf16: Vec<u16> = title.encode_utf16().collect();
                title_utf16.push(0);
                let title_len = title_utf16.len().min(nid.sz_info_title.len());
                nid.sz_info_title[..title_len].copy_from_slice(&title_utf16[..title_len]);

                let mut text_utf16: Vec<u16> = text.encode_utf16().collect();
                text_utf16.push(0);
                let text_len = text_utf16.len().min(nid.sz_info.len());
                nid.sz_info[..text_len].copy_from_slice(&text_utf16[..text_len]);

                Shell_NotifyIconW(NIM_MODIFY, &mut nid);
            }
        }
    }

    impl Drop for TrayService {
        fn drop(&mut self) {
            unsafe {
                if self.tray_hwnd != 0 {
                    PostMessageW(self.tray_hwnd, 0x0010 /* WM_CLOSE */, 0, 0);
                }
            }
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: isize,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        if msg == WM_HOTKEY {
            let hotkey_id = w_param as i32;
            if let Some(state) = GLOBAL_TRAY_STATE.get() {
                match hotkey_id {
                    HOTKEY_PLAY_PAUSE => {
                        let _ = state.player_cmd_tx.send(PlayerCommand::TogglePlayPause);
                    }
                    HOTKEY_NEXT_TRACK => {
                        let _ = state.player_cmd_tx.send(PlayerCommand::NextTrack);
                    }
                    HOTKEY_PREV_TRACK => {
                        let _ = state.player_cmd_tx.send(PlayerCommand::PreviousTrack);
                    }
                    HOTKEY_TOGGLE_LIKE => {
                        let _ = state
                            .player_cmd_tx
                            .send(PlayerCommand::ToggleLikeCurrentTrack);
                    }
                    HOTKEY_TOGGLE_WINDOW => {
                        let is_vis = IsWindowVisible(state.app_hwnd) != 0;
                        if is_vis {
                            ShowWindow(state.app_hwnd, SW_HIDE);
                        } else {
                            ShowWindow(state.app_hwnd, SW_RESTORE);
                            ShowWindow(state.app_hwnd, SW_SHOW);
                            SetForegroundWindow(state.app_hwnd);
                            state.egui_ctx.request_repaint();
                        }
                    }
                    HOTKEY_VOL_UP => {
                        let _ = state.player_cmd_tx.send(PlayerCommand::AdjustVolume(0.05));
                    }
                    HOTKEY_VOL_DOWN => {
                        let _ = state.player_cmd_tx.send(PlayerCommand::AdjustVolume(-0.05));
                    }
                    _ => {}
                }
            }
            return 0;
        }

        if msg == WM_TRAY_CALLBACK {
            let event = l_param as u32;
            if let Some(state) = GLOBAL_TRAY_STATE.get() {
                if event == WM_LBUTTONUP
                    || event == WM_LBUTTONDBLCLK
                    || event == NIN_BALLOONUSERCLICK
                {
                    // Клик ЛКМ или клик по всплывающему уведомлению Windows: развернуть и сфокусировать окно
                    ShowWindow(state.app_hwnd, SW_RESTORE);
                    ShowWindow(state.app_hwnd, SW_SHOW);
                    SetForegroundWindow(state.app_hwnd);
                    state.egui_ctx.request_repaint();
                    return 0;
                } else if event == WM_RBUTTONUP {
                    // Клик правой кнопкой мыши: нативное контекстное меню
                    let mut pt = Point { x: 0, y: 0 };
                    GetCursorPos(&mut pt);

                    let hmenu = CreatePopupMenu();

                    let is_vis = IsWindowVisible(state.app_hwnd) != 0;
                    let toggle_title: Vec<u16> = if is_vis {
                        "Скрыть плеер\0".encode_utf16().collect()
                    } else {
                        "Показать плеер\0".encode_utf16().collect()
                    };

                    let play_pause_title: Vec<u16> = "Воспроизведение / Пауза (Ctrl+Shift+Space)\0"
                        .encode_utf16()
                        .collect();
                    let next_title: Vec<u16> = "Следующий трек (Ctrl+Shift+Right)\0"
                        .encode_utf16()
                        .collect();
                    let like_title: Vec<u16> =
                        "❤️ Мне нравится (Ctrl+Shift+L)\0".encode_utf16().collect();
                    let wave_title: Vec<u16> = "🌊 Включить Мою Волну\0".encode_utf16().collect();

                    let is_auto = crate::core::autostart::is_autostart_enabled();
                    let autostart_title: Vec<u16> =
                        "Запускать вместе с Windows\0".encode_utf16().collect();
                    let autostart_flags =
                        MF_STRING | (if is_auto { MF_CHECKED } else { MF_UNCHECKED });

                    let exit_title: Vec<u16> = "Выход из YaMusic\0".encode_utf16().collect();

                    AppendMenuW(hmenu, MF_STRING, 1, toggle_title.as_ptr());
                    AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                    AppendMenuW(hmenu, MF_STRING, 2, play_pause_title.as_ptr());
                    AppendMenuW(hmenu, MF_STRING, 3, next_title.as_ptr());
                    AppendMenuW(hmenu, MF_STRING, 4, like_title.as_ptr());
                    AppendMenuW(hmenu, MF_STRING, 5, wave_title.as_ptr());
                    AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                    AppendMenuW(hmenu, autostart_flags, 6, autostart_title.as_ptr());
                    AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                    AppendMenuW(hmenu, MF_STRING, 7, exit_title.as_ptr());

                    SetForegroundWindow(hwnd);
                    let cmd = TrackPopupMenu(
                        hmenu,
                        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
                        pt.x,
                        pt.y,
                        0,
                        hwnd,
                        std::ptr::null(),
                    );
                    PostMessageW(hwnd, 0, 0, 0);
                    DestroyMenu(hmenu);

                    match cmd {
                        1 => {
                            if is_vis {
                                ShowWindow(state.app_hwnd, SW_HIDE);
                            } else {
                                ShowWindow(state.app_hwnd, SW_RESTORE);
                                ShowWindow(state.app_hwnd, SW_SHOW);
                                SetForegroundWindow(state.app_hwnd);
                                state.egui_ctx.request_repaint();
                            }
                        }
                        2 => {
                            let _ = state.player_cmd_tx.send(PlayerCommand::TogglePlayPause);
                        }
                        3 => {
                            let _ = state.player_cmd_tx.send(PlayerCommand::NextTrack);
                        }
                        4 => {
                            let _ = state
                                .player_cmd_tx
                                .send(PlayerCommand::ToggleLikeCurrentTrack);
                        }
                        5 => {
                            let _ = state.player_cmd_tx.send(PlayerCommand::PlayWave);
                        }
                        6 => {
                            let current = crate::core::autostart::is_autostart_enabled();
                            let _ = crate::core::autostart::set_autostart_enabled(!current);
                        }
                        7 => {
                            // Полный выход из приложения
                            ShowWindow(state.app_hwnd, SW_HIDE);
                            std::process::exit(0);
                        }
                        _ => {}
                    }
                    return 0;
                }
            }
        }
        DefWindowProcW(hwnd, msg, w_param, l_param)
    }

    /// Генерирует 16x16 RGBA иконку YaMusic (фирменный жёлтый круг со значком ноты)
    unsafe fn create_yamusic_tray_icon() -> isize {
        let size = 16;
        let mut color_pixels = vec![0u32; (size * size) as usize];
        let mut mask_pixels = vec![0u8; (size * size / 8) as usize];

        let center = 7.5f32;
        let radius = 7.0f32;

        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 - center;
                let dy = y as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();

                let idx = (y * size + x) as usize;
                if dist <= radius {
                    // Внутри круга: фирменный насыщенный желтый #FFCC00 (BGR: 0x00, 0xCC, 0xFF)
                    if (x >= 6 && x <= 7 && y >= 4 && y <= 11)
                        || (x >= 8 && x <= 10 && y >= 4 && y <= 6)
                        || (x >= 4 && x <= 7 && y >= 10 && y <= 12)
                    {
                        // Тёмный глиф ноты внутри желтого круга (черный #111111)
                        color_pixels[idx] = 0xFF141518;
                    } else {
                        color_pixels[idx] = 0xFFFFCC00;
                    }
                } else {
                    // Прозрачный пиксель
                    color_pixels[idx] = 0x00000000;
                    let bit_idx = (y * size + x) as usize;
                    mask_pixels[bit_idx / 8] |= 1 << (7 - (bit_idx % 8));
                }
            }
        }

        let hbm_color = CreateBitmap(size, size, 1, 32, color_pixels.as_ptr() as *const u8);
        let hbm_mask = CreateBitmap(size, size, 1, 1, mask_pixels.as_ptr());

        let icon_info = IconInfo {
            f_icon: 1,
            x_hotspot: 0,
            y_hotspot: 0,
            hbm_mask,
            hbm_color,
        };

        let h_icon = CreateIconIndirect(&icon_info);

        DeleteObject(hbm_color);
        DeleteObject(hbm_mask);

        if h_icon != 0 {
            h_icon
        } else {
            // Фолбэк на стандартную системную иконку приложения
            LoadIconW(0, 32512 as *const u16)
        }
    }
}

#[cfg(target_os = "windows")]
pub use win32::TrayService;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub use linux::{is_ready, SharedTray, TrayService, TrayState};

/// Заглушка для платформ без Linux-трея: сервис живёт в UI, как на Windows.
#[cfg(not(target_os = "linux"))]
#[derive(Clone, Default)]
pub struct SharedTray;

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)] // UI-вызовы под cfg(target_os = "linux")
pub fn is_ready() -> bool {
    false
}

#[cfg(not(any(windows, target_os = "linux")))]
pub struct TrayService;

#[cfg(not(any(windows, target_os = "linux")))]
impl TrayService {
    pub fn show_window(&self) {}
    pub fn hide_window(&self) {}
    pub fn is_window_visible(&self) -> bool {
        true
    }
    pub fn update_tooltip(&self, _text: &str) {}
    pub fn show_notification(&self, _title: &str, _text: &str) {}
}
