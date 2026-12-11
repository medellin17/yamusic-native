use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Результат декодирования изображения в рабочем пуле Tokio
struct DecodedImage {
    url: String,
    pixels: Vec<u8>,
    size: [usize; 2],
}

/// Высокопроизводительный кэш обложек: скачивание и декодирование JPEG/PNG
/// происходят полностью в фоновом пуле потоков Tokio, не блокируя UI-поток eframe.
pub struct ImageCache {
    textures: HashMap<String, TextureHandle>,
    in_flight: HashSet<String>,
    tx: Sender<DecodedImage>,
    rx: Receiver<DecodedImage>,
    semaphore: Arc<Semaphore>,
}

impl ImageCache {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            textures: HashMap::new(),
            in_flight: HashSet::new(),
            tx,
            rx,
            semaphore: Arc::new(Semaphore::new(8)), // Максимум 8 параллельных загрузок
        }
    }

    /// В UI-потоке выполняется только мгновенная регистрация готовых RGBA-пикселей в текстуры
    pub fn update(&mut self, ctx: &egui::Context) {
        let mut count = 0;
        // Ограничиваем регистрацию 4 текстурами за кадр, чтобы исключить микрофризы GPU
        while let Ok(decoded) = self.rx.try_recv() {
            self.in_flight.remove(&decoded.url);
            let color_image = ColorImage::from_rgba_unmultiplied(decoded.size, &decoded.pixels);
            let texture = ctx.load_texture(&decoded.url, color_image, TextureOptions::LINEAR);
            self.textures.insert(decoded.url, texture);

            count += 1;
            if count >= 4 {
                break;
            }
        }
    }

    /// Получает готовую текстуру или ставит в очередь фоновой загрузки и декодирования
    pub fn get_or_load(&mut self, url: &str) -> Option<&TextureHandle> {
        if let Some(tex) = self.textures.get(url) {
            return Some(tex);
        }

        if !self.in_flight.contains(url) {
            self.in_flight.insert(url.to_string());
            let tx = self.tx.clone();
            let url_string = url.to_string();
            let sem = self.semaphore.clone();

            tokio::spawn(async move {
                let _permit = sem.acquire().await;
                if let Ok(resp) = reqwest::get(&url_string).await {
                    if let Ok(bytes) = resp.bytes().await {
                        // Декодирование JPEG/PNG выполняется строго в фоне!
                        if let Ok(image) = image::load_from_memory(&bytes) {
                            let size = [image.width() as usize, image.height() as usize];
                            let image_buffer = image.to_rgba8();
                            let pixels = image_buffer.into_raw();

                            let _ = tx.send(DecodedImage {
                                url: url_string,
                                pixels,
                                size,
                            });
                        }
                    }
                }
            });
        }

        None
    }
}
