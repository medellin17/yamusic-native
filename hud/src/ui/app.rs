use eframe::egui::{
    self, Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, TextureHandle, Vec2,
};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use crate::smtc::{SmtcCommand, SmtcEvent, TrackInfo};

pub struct HudApp {
    event_rx: Receiver<SmtcEvent>,
    cmd_tx: Sender<SmtcCommand>,
    track: TrackInfo,
    has_session: bool,
    thumbnail_texture: Option<TextureHandle>,
    last_thumb_bytes: Option<Vec<u8>>,
    yandex_icon_texture: Option<TextureHandle>,

    // Анимация раскрытия из центра
    anim_progress: f32, // 0.0 (свернут в иконку) .. 1.0 (полная карточка)
    last_hover_time: Instant,
    is_hovered: bool,
    tool_window_set: bool,
}

#[cfg(windows)]
fn ensure_tool_window() {
    unsafe {
        #[link(name = "user32")]
        extern "system" {
            fn EnumThreadWindows(
                dw_thread_id: u32,
                lp_fn: unsafe extern "system" fn(isize, isize) -> i32,
                l_param: isize,
            ) -> i32;
            fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
            fn SetWindowLongPtrW(hwnd: isize, index: i32, new_long: isize) -> isize;
            fn SetWindowPos(
                hwnd: isize,
                insert_after: isize,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                flags: u32,
            ) -> i32;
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
                lp_param: *const u8,
            ) -> isize;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThreadId() -> u32;
        }

        unsafe extern "system" fn thread_proc(hwnd: isize, _lparam: isize) -> i32 {
            const GWL_EXSTYLE: i32 = -20;
            const GWLP_HWNDPARENT: i32 = -8;
            const WS_EX_TOOLWINDOW: isize = 0x00000080;
            const WS_EX_APPWINDOW: isize = 0x00040000;
            const SWP_NOMOVE: u32 = 0x0002;
            const SWP_NOSIZE: u32 = 0x0001;
            const SWP_NOZORDER: u32 = 0x0004;
            const SWP_FRAMECHANGED: u32 = 0x0020;

            // 1. Создаем скрытое фиктивное окно-владельца (Owner Window)
            let static_class: [u16; 7] = [
                b's' as u16,
                b't' as u16,
                b'a' as u16,
                b't' as u16,
                b'i' as u16,
                b'c' as u16,
                0,
            ];
            let dummy_owner = CreateWindowExW(
                0,
                static_class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                std::ptr::null(),
            );

            if dummy_owner != 0 {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, dummy_owner);
            }

            // 2. Выставляем WS_EX_TOOLWINDOW и убираем WS_EX_APPWINDOW без вызова медленного ShowWindow(SW_HIDE)
            let current_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let updated_ex = (current_ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;

            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated_ex);
            SetWindowPos(
                hwnd,
                0,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );

            1
        }

        let thread_id = GetCurrentThreadId();
        EnumThreadWindows(thread_id, thread_proc, 0);
    }
}

impl HudApp {
    pub fn new(event_rx: Receiver<SmtcEvent>, cmd_tx: Sender<SmtcCommand>) -> Self {
        Self {
            event_rx,
            cmd_tx,
            track: TrackInfo::default(),
            has_session: false,
            thumbnail_texture: None,
            last_thumb_bytes: None,
            yandex_icon_texture: None,
            anim_progress: 0.0,
            last_hover_time: Instant::now() - Duration::from_secs(5),
            is_hovered: false,
            tool_window_set: false,
        }
    }

    fn ensure_yandex_icon(&mut self, ctx: &egui::Context) {
        if self.yandex_icon_texture.is_none() {
            // Вшиваем официальную иконку Яндекс Музыки из assets
            let icon_bytes = include_bytes!("../../assets/icon_48x48.png");
            if let Ok(img) = image::load_from_memory(icon_bytes) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let pixels = rgba.as_flat_samples();
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());
                self.yandex_icon_texture = Some(ctx.load_texture(
                    "yandex_icon",
                    color_image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
        if let Some(bytes) = &self.track.thumbnail_bytes {
            let need_reload = match &self.last_thumb_bytes {
                Some(prev) => prev != bytes,
                None => true,
            };

            if need_reload {
                self.last_thumb_bytes = Some(bytes.clone());
                if let Ok(img) = image::load_from_memory(bytes) {
                    let rgba = img.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let pixels = rgba.as_flat_samples();
                    let color_image =
                        egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());
                    self.thumbnail_texture = Some(ctx.load_texture(
                        "album_art",
                        color_image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        } else {
            self.thumbnail_texture = None;
            self.last_thumb_bytes = None;
        }
    }
}

impl eframe::App for HudApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Полностью прозрачный фон окна за пределами стеклянной карточки
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.tool_window_set {
            #[cfg(windows)]
            ensure_tool_window();
            self.tool_window_set = true;
        }

        self.ensure_yandex_icon(ctx);

        // 1. Читаем новые события из потока SMTC
        while let Ok(event) = self.event_rx.try_recv() {
            match event {
                SmtcEvent::TrackChanged(info) => {
                    self.track = info;
                    self.has_session = true;
                    self.update_texture(ctx);
                }
                SmtcEvent::PlaybackStateChanged(playing) => {
                    self.track.is_playing = playing;
                }
                SmtcEvent::SessionFound(_) => {
                    self.has_session = true;
                }
                SmtcEvent::SessionLost => {
                    self.has_session = false;
                }
            }
        }

        // 2. Расчет плавной шелковистой анимации (Debounce 700 мс при уходе мыши)
        let now = Instant::now();
        let target_progress = if self.is_hovered {
            self.last_hover_time = now;
            1.0
        } else if now.duration_since(self.last_hover_time) < Duration::from_millis(700) {
            1.0 // Держим развернутым 700 мс для защиты от случайного ухода курсора
        } else {
            0.0
        };

        let dt = ctx.input(|i| i.stable_dt).min(0.08);
        let speed = 7.2; // Шелковистая кинематографичная скорость анимации
        self.anim_progress += (target_progress - self.anim_progress) * (1.0 - (-speed * dt).exp());
        if (self.anim_progress - target_progress).abs() < 0.003 {
            self.anim_progress = target_progress;
        }

        if (self.anim_progress - target_progress).abs() > 0.001 || self.is_hovered {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        // 3. Геометрия окна и симметричной плавающей капсулы (rounded-full как в prism-app)
        let screen_rect = ctx.available_rect();
        let center = screen_rect.center();

        let collapsed_w = 52.0;
        let expanded_w = 360.0;
        let card_w = egui::lerp(collapsed_w..=expanded_w, self.anim_progress);
        let card_h = 52.0;
        let card_rounding = Rounding::same(card_h / 2.0); // 26.0 px - идеальная капсула / pill

        // Симметричное раскрытие точно из центра в обе стороны
        let card_rect = Rect::from_center_size(
            Pos2::new(center.x, center.y - 4.0),
            Vec2::new(card_w, card_h),
        );

        // Отслеживание наведения мыши и перетаскивания (Drag)
        let mouse_pos = ctx.input(|i| i.pointer.hover_pos());
        self.is_hovered = mouse_pos.map_or(false, |pos| card_rect.contains(pos));

        if self.is_hovered
            && ctx.input(|i| i.pointer.primary_down() && i.pointer.delta().length() > 0.5)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        // 4. Отрисовка Аутентичного Стекла (.craft-glass)
        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                // Мягкая нейтральная глубинная тень (без жестких цветных подложек и без синей обводки!)
                ui.painter().rect_filled(
                    card_rect.translate(Vec2::new(0.0, 3.0)).expand(1.0),
                    card_rounding,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 18),
                );
                ui.painter().rect_filled(
                    card_rect.translate(Vec2::new(0.0, 6.0)).expand(2.5),
                    card_rounding,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 12),
                );

                // Полупрозрачное молочное стекло: ~45-55% альфа (настоящая прозрачность unmultiplied, фон просвечивает!)
                let glass_alpha = (108.0 + 28.0 * self.anim_progress) as u8;
                let glass_bg = Color32::from_rgba_unmultiplied(252, 253, 255, glass_alpha);

                // Тонкий деликатный контур стекла
                let glass_border = Color32::from_rgba_unmultiplied(0, 0, 0, 24);

                ui.painter().rect(
                    card_rect,
                    card_rounding,
                    glass_bg,
                    Stroke::new(1.0, glass_border),
                );

                // 5. Отрисовка содержимого с жестким клиппингом по границам капсулы
                ui.set_clip_rect(card_rect);

                if self.anim_progress < 0.25 {
                    // === СОСТОЯНИЕ ПОКОЯ: ИКОНКА ЯНДЕКС МУЗЫКИ ===
                    let icon_fade = (1.0 - self.anim_progress / 0.25).clamp(0.0, 1.0);
                    let icon_alpha_u8 = (icon_fade * 255.0) as u8;
                    let icon_size = Vec2::new(38.0, 38.0);
                    let icon_rect = Rect::from_center_size(card_rect.center(), icon_size);

                    if let Some(tex) = &self.yandex_icon_texture {
                        ui.painter().image(
                            tex.id(),
                            icon_rect,
                            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                            Color32::from_white_alpha(icon_alpha_u8),
                        );
                    } else {
                        ui.painter().text(
                            card_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "☀️",
                            FontId::proportional(26.0),
                            Color32::from_rgb(255, 204, 0),
                        );
                    }

                    // Индикатор статуса воспроизведения (пилюля под иконкой)
                    let pill_center = Pos2::new(card_rect.center().x, card_rect.max.y + 5.5);
                    let pill_rect = Rect::from_center_size(pill_center, Vec2::new(14.0, 3.5));
                    let pill_color = if self.track.is_playing {
                        Color32::from_rgb(255, 204, 0)
                    } else if self.has_session {
                        Color32::from_rgba_unmultiplied(90, 95, 110, icon_alpha_u8.min(160))
                    } else {
                        Color32::from_rgba_unmultiplied(160, 165, 180, icon_alpha_u8.min(100))
                    };
                    ui.painter()
                        .rect_filled(pill_rect, Rounding::same(2.0), pill_color);
                } else {
                    // === РАЗВЕРНУТОЕ СОСТОЯНИЕ: СТЕКЛЯННАЯ КАРТОЧКА ===
                    // Плавное появление контента карточки (обложка + текст)
                    let text_alpha = ((self.anim_progress - 0.25) / 0.50).clamp(0.0, 1.0);
                    let text_alpha_u8 = (text_alpha * 255.0) as u8;

                    // Кнопки управления появляются ТОЛЬКО когда строка почти полностью развернулась (> 0.72)!
                    let btns_alpha = ((self.anim_progress - 0.72) / 0.28).clamp(0.0, 1.0);
                    let btns_alpha_u8 = (btns_alpha * 255.0) as u8;

                    // Внутренний паддинг: слева 14px (уход от закругления капсулы), справа 10px
                    let inner_rect = Rect::from_min_max(
                        Pos2::new(card_rect.min.x + 14.0, card_rect.min.y + 6.0),
                        Pos2::new(card_rect.max.x - 10.0, card_rect.max.y - 6.0),
                    );

                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);

                            // --- Обложка трека (40x40 px) ---
                            let cover_size = Vec2::new(40.0, 40.0);
                            let (cover_rect, _) =
                                ui.allocate_exact_size(cover_size, Sense::hover());

                            if let Some(texture) = &self.thumbnail_texture {
                                ui.painter().rect_filled(
                                    cover_rect,
                                    Rounding::same(9.0),
                                    Color32::from_rgb(220, 224, 235),
                                );
                                ui.painter().image(
                                    texture.id(),
                                    cover_rect,
                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                    Color32::from_white_alpha(text_alpha_u8),
                                );
                            } else if let Some(tex) = &self.yandex_icon_texture {
                                ui.painter().image(
                                    tex.id(),
                                    cover_rect,
                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                    Color32::from_white_alpha(text_alpha_u8),
                                );
                            } else {
                                ui.painter().rect_filled(
                                    cover_rect,
                                    Rounding::same(9.0),
                                    Color32::from_rgb(255, 204, 0),
                                );
                            }

                            // --- Текст трека и артиста (контрастный графитовый, сдвинут правее) ---
                            ui.vertical(|ui| {
                                ui.set_width(162.0);
                                ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);

                                if self.has_session && !self.track.title.is_empty() {
                                    let title = if self.track.title.chars().count() > 21 {
                                        format!(
                                            "{}...",
                                            self.track.title.chars().take(20).collect::<String>()
                                        )
                                    } else {
                                        self.track.title.clone()
                                    };
                                    ui.label(
                                        egui::RichText::new(title)
                                            .color(Color32::from_rgba_unmultiplied(
                                                18,
                                                20,
                                                26,
                                                text_alpha_u8,
                                            ))
                                            .font(FontId::proportional(13.5))
                                            .strong(),
                                    );

                                    let artist = if self.track.artist.chars().count() > 25 {
                                        format!(
                                            "{}...",
                                            self.track.artist.chars().take(24).collect::<String>()
                                        )
                                    } else {
                                        self.track.artist.clone()
                                    };
                                    ui.label(
                                        egui::RichText::new(artist)
                                            .color(Color32::from_rgba_unmultiplied(
                                                95,
                                                100,
                                                115,
                                                text_alpha_u8,
                                            ))
                                            .font(FontId::proportional(11.5)),
                                    );
                                } else {
                                    ui.label(
                                        egui::RichText::new("Яндекс Музыка")
                                            .color(Color32::from_rgba_unmultiplied(
                                                18,
                                                20,
                                                26,
                                                text_alpha_u8,
                                            ))
                                            .font(FontId::proportional(13.5))
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new("Ожидание плеера...")
                                            .color(Color32::from_rgba_unmultiplied(
                                                120,
                                                125,
                                                140,
                                                text_alpha_u8,
                                            ))
                                            .font(FontId::proportional(11.5)),
                                    );
                                }
                            });

                            // --- Кнопки управления (только при развернутой строке btns_alpha > 0.05) ---
                            if btns_alpha > 0.05 {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 0.0);

                                    // Prev
                                    let prev_btn = egui::Button::new(
                                        egui::RichText::new("⏮").size(14.0).color(
                                            Color32::from_rgba_unmultiplied(
                                                25,
                                                28,
                                                35,
                                                btns_alpha_u8,
                                            ),
                                        ),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(
                                        0,
                                        0,
                                        0,
                                        (14.0 * btns_alpha) as u8,
                                    ))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(28.0, 28.0));
                                    if ui.add(prev_btn).clicked() {
                                        let _ = self.cmd_tx.send(SmtcCommand::Previous);
                                    }

                                    // Play/Pause (фирменный жёлтый Яндекс круг)
                                    let play_icon =
                                        if self.track.is_playing { "⏸" } else { "▶" };
                                    let yellow =
                                        Color32::from_rgba_unmultiplied(255, 204, 0, btns_alpha_u8);
                                    let play_btn = egui::Button::new(
                                        egui::RichText::new(play_icon)
                                            .size(15.0)
                                            .color(Color32::from_black_alpha(btns_alpha_u8))
                                            .strong(),
                                    )
                                    .fill(yellow)
                                    .rounding(Rounding::same(15.0))
                                    .min_size(Vec2::new(30.0, 30.0));
                                    if ui.add(play_btn).clicked() {
                                        let _ = self.cmd_tx.send(SmtcCommand::TogglePlayPause);
                                    }

                                    // Next
                                    let next_btn = egui::Button::new(
                                        egui::RichText::new("⏭").size(14.0).color(
                                            Color32::from_rgba_unmultiplied(
                                                25,
                                                28,
                                                35,
                                                btns_alpha_u8,
                                            ),
                                        ),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(
                                        0,
                                        0,
                                        0,
                                        (14.0 * btns_alpha) as u8,
                                    ))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(28.0, 28.0));
                                    if ui.add(next_btn).clicked() {
                                        let _ = self.cmd_tx.send(SmtcCommand::Next);
                                    }

                                    // ВЕКТОРНАЯ КНОПКА ЗАКРЫТИЯ (аккуратный крестик)
                                    let (close_rect, close_resp) = ui
                                        .allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
                                    let is_close_hover = close_resp.hovered();
                                    if is_close_hover {
                                        ui.painter().circle_filled(
                                            close_rect.center(),
                                            10.0,
                                            Color32::from_rgba_unmultiplied(
                                                0,
                                                0,
                                                0,
                                                (20.0 * btns_alpha) as u8,
                                            ),
                                        );
                                    }
                                    let cross_col = if is_close_hover {
                                        Color32::from_rgba_unmultiplied(220, 40, 40, btns_alpha_u8)
                                    } else {
                                        Color32::from_rgba_unmultiplied(
                                            120,
                                            125,
                                            140,
                                            btns_alpha_u8,
                                        )
                                    };
                                    let half = 3.5;
                                    let c = close_rect.center();
                                    ui.painter().line_segment(
                                        [c + Vec2::new(-half, -half), c + Vec2::new(half, half)],
                                        Stroke::new(1.6, cross_col),
                                    );
                                    ui.painter().line_segment(
                                        [c + Vec2::new(-half, half), c + Vec2::new(half, -half)],
                                        Stroke::new(1.6, cross_col),
                                    );
                                    if close_resp.on_hover_text("Закрыть HUD").clicked() {
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                });
                            }
                        });
                    });
                }
            });
    }
}
