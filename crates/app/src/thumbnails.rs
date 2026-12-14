use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    path::Path,
    sync::Arc,
};

use image::RgbaImage;
use melondae_media::{self as media, Error};

pub const SIDE: u32 = 64;
const SLOTS: u64 = 512;
const HEADER: usize = 16;

pub fn load(directory: &Path, source: &Path) -> Result<RgbaImage, Error> {
    let metadata = fs::metadata(source)?;
    let mut hasher = DefaultHasher::new();
    (source, metadata.len(), metadata.modified().ok()).hash(&mut hasher);
    let key = hasher.finish();
    let cache = directory.join(format!("{}.rgba", key % SLOTS));
    if let Some(pixels) = read(&cache, key) {
        return Ok(pixels);
    }

    let thumbnail = render(source, SIDE)?;
    // A read-only cache still permits displaying the freshly decoded thumbnail.
    let _ = store(&cache, key, &thumbnail);
    Ok(thumbnail)
}

pub(crate) fn render(source: &Path, side: u32) -> Result<RgbaImage, Error> {
    match media::open_still(source) {
        Ok(still) => media::source_preview_max(&still, side),
        Err(Error::Animated) => {
            let animation = Arc::new(media::open_animation(source)?);
            let image = media::FrameReader::new(animation)?.read(0)?;
            media::source_preview_max(&image, side)
        }
        Err(error) => Err(error),
    }
}

fn read(path: &Path, key: u64) -> Option<RgbaImage> {
    let mut reader = File::open(path).ok()?;
    let mut header = [0; HEADER];
    reader.read_exact(&mut header).ok()?;
    if header[..8] != key.to_le_bytes() {
        return None;
    }
    let width = u32::from_le_bytes(header[8..12].try_into().ok()?);
    let height = u32::from_le_bytes(header[12..].try_into().ok()?);
    if !(1..=SIDE).contains(&width) || !(1..=SIDE).contains(&height) {
        return None;
    }
    let size = (width * height * 4) as usize;
    let mut bytes = Vec::with_capacity(size);
    reader.take(size as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() == size)
        .then(|| RgbaImage::from_raw(width, height, bytes))
        .flatten()
}

fn store(path: &Path, key: u64, pixels: &RgbaImage) -> std::io::Result<()> {
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&key.to_le_bytes())?;
    file.write_all(&pixels.width().to_le_bytes())?;
    file.write_all(&pixels.height().to_le_bytes())?;
    file.write_all(pixels.as_raw())?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regenerates_a_damaged_thumbnail_and_never_uses_another_sources_slot() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("media ñ.png");
        let dir = root.path().join("cache");
        let pixels = RgbaImage::from_pixel(100, 50, image::Rgba([100, 30, 40, 255]));
        pixels.save(&source).unwrap();
        let expected = load(&dir, &source).unwrap();
        assert_eq!(expected.dimensions(), (64, 32));
        let slot = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        fs::write(&slot, [0; 4]).unwrap();
        assert_eq!(load(&dir, &source).unwrap(), expected);
        let alternative = root.path().join("alternative.rgba");
        store(&alternative, 7, &expected).unwrap();
        assert!(read(&alternative, 9).is_none());
    }
}
