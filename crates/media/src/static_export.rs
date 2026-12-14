use std::{
    io::{BufWriter, Write},
    path::Path,
};

use image::{
    ExtendedColorType, ImageEncoder, RgbaImage,
    codecs::{jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder},
};

use crate::{Error, ExportControl};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum StillFormat {
    #[default]
    Png,
    Jpeg,
    WebP,
}

impl StillFormat {
    pub const ALL: [Self; 3] = [Self::Png, Self::Jpeg, Self::WebP];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::WebP => "WebP",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct StillOptions {
    pub format: StillFormat,
    pub jpeg_quality: u8,
    pub jpeg_background: [u8; 3],
}

impl Default for StillOptions {
    fn default() -> Self {
        Self {
            format: StillFormat::Png,
            jpeg_quality: 90,
            jpeg_background: [255; 3],
        }
    }
}

pub fn export_still(pixels: &RgbaImage, path: &Path, options: StillOptions) -> Result<u64, Error> {
    export_still_controlled(pixels, path, options, &ExportControl::default())
}

pub fn export_still_controlled(
    pixels: &RgbaImage,
    path: &Path,
    options: StillOptions,
    control: &ExportControl,
) -> Result<u64, Error> {
    validate_destination(path)?;
    control.check()?;
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::Builder::new()
        .prefix(".melondae-")
        .tempfile_in(parent)?;
    let width = pixels.width();
    let height = pixels.height();
    let mut buffer = BufWriter::new(temporary.as_file_mut());
    match options.format {
        StillFormat::Png => PngEncoder::new(&mut buffer).write_image(
            pixels,
            width,
            height,
            ExtendedColorType::Rgba8,
        )?,
        StillFormat::WebP => WebPEncoder::new_lossless(&mut buffer).write_image(
            pixels,
            width,
            height,
            ExtendedColorType::Rgba8,
        )?,
        StillFormat::Jpeg => {
            let rgb = composite_rgb(pixels, options.jpeg_background);
            JpegEncoder::new_with_quality(&mut buffer, options.jpeg_quality.clamp(1, 100))
                .write_image(&rgb, width, height, ExtendedColorType::Rgb8)?;
        }
    }
    buffer.flush()?;
    drop(buffer);
    temporary.as_file().sync_all()?;
    let bytes = temporary.as_file().metadata()?.len();
    control.publish(|| {
        temporary
            .persist_noclobber(path)
            .map_err(|failure| failure.error)?;
        Ok(())
    })?;
    Ok(bytes)
}

pub(crate) fn validate_destination(path: &Path) -> Result<(), Error> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(Error::InvalidDestination)?;
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if device
        || name.ends_with(['.', ' '])
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.chars().any(char::is_control)
    {
        return Err(Error::InvalidDestination);
    }
    Ok(())
}

fn composite_rgb(pixels: &RgbaImage, background: [u8; 3]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(pixels.as_raw().len() / 4 * 3);
    for pixel in pixels.pixels() {
        let alpha = u16::from(pixel[3]);
        for (channel, &under) in pixel.0[..3].iter().zip(&background) {
            let blended = u16::from(*channel) * alpha + u16::from(under) * (255 - alpha);
            rgb.push(((blended + 127) / 255) as u8);
        }
    }
    rgb
}
