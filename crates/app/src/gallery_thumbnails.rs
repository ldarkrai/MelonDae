use std::{collections::HashMap, io::Cursor, sync::mpsc, thread};

use eframe::egui;
use melondae_media::ExportControl;

pub const CAPACITY: usize = 48;
const SIDE: u32 = 128;

#[derive(Default)]
pub struct Thumbnails {
    cache: HashMap<String, Entry>,
    age: u64,
    worker: Option<Worker>,
    pending: Option<(String, ExportControl)>,
}

struct Entry {
    texture: Option<egui::TextureHandle>,
    age: u64,
}

struct Worker {
    send: mpsc::SyncSender<(String, ExportControl)>,
    receive: mpsc::Receiver<Option<image::RgbaImage>>,
}

impl Worker {
    fn new(ctx: &egui::Context) -> Option<Self> {
        let (send, work) = mpsc::sync_channel::<(String, ExportControl)>(1);
        let (reply, receive) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("melondae-gallery-thumbs".into())
            .spawn(move || {
                while let Ok((url, control)) = work.recv() {
                    let image = (!control.is_cancelled())
                        .then(|| load(&url, &control))
                        .flatten();
                    if reply.send(image).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Self { send, receive })
    }
}

impl Thumbnails {
    pub fn get(&mut self, url: &str) -> Option<Option<&egui::TextureHandle>> {
        let entry = self.cache.get_mut(url)?;
        self.age += 1;
        entry.age = self.age;
        Some(entry.texture.as_ref())
    }

    pub fn update(&mut self, ctx: &egui::Context, visible: &[&str]) {
        if let Some(worker) = &self.worker {
            match worker.receive.try_recv() {
                Ok(pixels) => {
                    if let Some((url, control)) = self.pending.take()
                        && !control.is_cancelled()
                    {
                        let texture = pixels.map(|pixels| {
                            let image = egui::ColorImage::from_rgba_unmultiplied(
                                [pixels.width() as usize, pixels.height() as usize],
                                pixels.as_raw(),
                            );
                            ctx.load_texture(
                                "gallery-thumbnail",
                                image,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        self.insert(url, texture);
                        ctx.request_repaint();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let visible = &visible[..visible.len().min(CAPACITY)];
        if let Some((url, control)) = &self.pending {
            if !visible.contains(&url.as_str()) {
                control.cancel();
            }
            return;
        }
        if let Some(&url) = visible.iter().find(|&&url| !self.cache.contains_key(url)) {
            if self.worker.is_none() {
                self.worker = Worker::new(ctx);
            }
            if let Some(worker) = &self.worker {
                let control = ExportControl::default();
                if worker
                    .send
                    .try_send((url.to_owned(), control.clone()))
                    .is_ok()
                {
                    self.pending = Some((url.to_owned(), control));
                }
            }
        }
    }

    pub fn pause(&self) {
        if let Some((_, control)) = &self.pending {
            control.cancel();
        }
    }

    fn insert(&mut self, url: String, texture: Option<egui::TextureHandle>) {
        if self.cache.len() == CAPACITY
            && let Some(url) = self
                .cache
                .iter()
                .min_by_key(|(_, value)| value.age)
                .map(|(url, _)| url.clone())
        {
            self.cache.remove(&url);
        }
        self.age += 1;
        self.cache.insert(
            url,
            Entry {
                texture,
                age: self.age,
            },
        );
    }
}

impl Drop for Thumbnails {
    fn drop(&mut self) {
        self.pause();
    }
}

fn load(url: &str, control: &ExportControl) -> Option<image::RgbaImage> {
    let url = reqwest::Url::parse(url).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("cdn.imgchest.com")
        || !url.path().starts_with("/files/thumb/")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
    {
        return None;
    }
    let bytes = crate::download::thumbnail_bytes(&url, control).ok()?;
    if control.is_cancelled() {
        return None;
    }
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1600);
    limits.max_image_height = Some(1600);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let pixels = reader.decode().ok()?;
    Some(
        if pixels.width().max(pixels.height()) > SIDE {
            pixels.thumbnail(SIDE, SIDE)
        } else {
            pixels
        }
        .into_rgba8(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_cache_evicts_the_least_recently_visible_entry() {
        let mut cache = Thumbnails::default();
        for n in 0..1000 {
            cache.insert(n.to_string(), None);
            cache.get("0");
        }
        assert_eq!(cache.cache.len(), CAPACITY);
        assert!(cache.cache.contains_key("0"));
        assert!(!cache.cache.contains_key("1"));
    }

    #[test]
    fn thumbnail_decode_bounds_output_and_rejects_non_images() {
        let bytes = include_bytes!("../../../assets/brand/melondae.png");
        let pixels = decode(bytes).unwrap();
        assert!(pixels.width().max(pixels.height()) <= SIDE);
        assert!(decode(b"<html>Not an image</html>").is_none());
    }
}
