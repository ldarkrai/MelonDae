use std::{fs::File, io::BufReader, path::Path};

use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage,
    codecs::{png::PngDecoder, webp::WebPDecoder},
};
use melondae_core::Dimensions;

use crate::Error;

const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 16_000_000;
const DECODER_BUDGET: u64 = 128 * 1024 * 1024;
const MAX_ENCODED_BYTES: u64 = 160 * 1024 * 1024;

pub struct StillImage {
    pub pixels: RgbaImage,
    pub dimensions: Dimensions,
    pub format: Option<ImageFormat>,
    pub has_icc: bool,
}

pub fn open_still(path: &Path) -> Result<StillImage, Error> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_ENCODED_BYTES {
        return Err(Error::SourceLimit);
    }
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let format = reader.format().ok_or(Error::Unsupported)?;
    let limits = limits();
    match format {
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(reader.into_inner(), limits)?;
            if decoder.is_apng()? {
                return Err(Error::Animated);
            }
            decode(decoder, format)
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(reader.into_inner())?;
            decoder.set_limits(limits)?;
            if decoder.has_animation() {
                return Err(Error::Animated);
            }
            decode(decoder, format)
        }
        ImageFormat::Gif => Err(Error::Animated),
        ImageFormat::Jpeg | ImageFormat::Bmp | ImageFormat::Tiff => {
            let mut reader = reader;
            reader.limits(limits);
            decode(reader.into_decoder()?, format)
        }
        _ => Err(Error::Unsupported),
    }
}

pub fn still_from_rgba(width: usize, height: usize, bytes: Vec<u8>) -> Result<StillImage, Error> {
    let width = u32::try_from(width).map_err(|_| Error::SourceLimit)?;
    let height = u32::try_from(height).map_err(|_| Error::SourceLimit)?;
    let dimensions = validate_dimensions(width, height)?;
    let pixels = RgbaImage::from_raw(width, height, bytes)
        .filter(|pixels| pixels.as_raw().len() as u64 == dimensions.pixels() * 4)
        .ok_or(Error::InvalidPixels)?;
    Ok(StillImage {
        pixels,
        dimensions,
        format: None,
        has_icc: false,
    })
}

fn decode(mut decoder: impl ImageDecoder, format: ImageFormat) -> Result<StillImage, Error> {
    let (width, height) = decoder.dimensions();
    validate_dimensions(width, height)?;
    if decoder.total_bytes() > DECODER_BUDGET {
        return Err(Error::SourceLimit);
    }
    let orientation = decoder.orientation()?;
    let has_icc = decoder.icc_profile()?.is_some();
    // Orient the 8-bit working image instead of rotating a higher-depth decode buffer.
    let mut image = DynamicImage::ImageRgba8(DynamicImage::from_decoder(decoder)?.into_rgba8());
    image.apply_orientation(orientation);
    let pixels = image.into_rgba8();
    let dimensions = validate_dimensions(pixels.width(), pixels.height())?;
    Ok(StillImage {
        pixels,
        dimensions,
        format: Some(format),
        has_icc,
    })
}

fn validate_dimensions(width: u32, height: u32) -> Result<Dimensions, Error> {
    Dimensions::new(width, height)
        .filter(|size| size.width().max(size.height()) <= MAX_SIDE && size.pixels() <= MAX_PIXELS)
        .ok_or(Error::SourceLimit)
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(DECODER_BUDGET);
    limits
}
