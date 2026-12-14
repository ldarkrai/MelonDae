use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{Rgba, RgbaImage};
use melondae_core::{Border, CropPose, CropRect, Dimensions, Edit, Resampling};

use crate::{
    Error, StillImage,
    color::{apply_adjustments, dominant_colors},
};

pub struct CardPreview {
    pub result: RgbaImage,
    pub pre_border: RgbaImage,
    pub colors: Vec<[u8; 3]>,
}

pub fn render_preview(source: &StillImage, edit: Edit) -> Result<CardPreview, Error> {
    render_preview_max(source, edit, None)
}

pub fn render_preview_max(
    source: &StillImage,
    edit: Edit,
    cap: Option<u32>,
) -> Result<CardPreview, Error> {
    let pre_border = render_pre_border(source, edit)?;
    let colors = dominant_colors(&pre_border);
    let mut result = pre_border.clone();
    apply_border(&mut result, edit.border, edit.dimensions());
    if let Some(limit) = cap {
        let size = edit.dimensions();
        let longest = size.width().max(size.height());
        if limit > 0 && longest > limit {
            let scaled =
                |side| ((u64::from(side) * u64::from(limit)) / u64::from(longest)).max(1) as u32;
            let output = Dimensions::new(scaled(size.width()), scaled(size.height()))
                .ok_or(Error::InvalidPixels)?;
            result = resize_crop(
                &result,
                CropPose::default().rect(size, size),
                output,
                FilterType::Bilinear,
            )?;
        }
    }
    Ok(CardPreview {
        result,
        pre_border,
        colors,
    })
}

pub fn render_card(source: &StillImage, edit: Edit) -> Result<RgbaImage, Error> {
    let mut pixels = render_pre_border(source, edit)?;
    apply_border(&mut pixels, edit.border, edit.dimensions());
    Ok(pixels)
}

fn render_pre_border(source: &StillImage, edit: Edit) -> Result<RgbaImage, Error> {
    let size = edit.dimensions();
    let filter = match edit.resampling {
        Resampling::Lanczos3 => FilterType::Lanczos3,
        Resampling::CatmullRom => FilterType::CatmullRom,
        Resampling::Bilinear => FilterType::Bilinear,
    };
    let mut pixels = resize_crop(
        &source.pixels,
        edit.pose.rect(source.dimensions, size),
        size,
        filter,
    )?;
    apply_adjustments(&mut pixels, edit.adjustments.bounded());
    Ok(pixels)
}

pub fn source_preview(source: &StillImage) -> Result<RgbaImage, Error> {
    source_preview_max(source, 1024)
}

pub fn source_preview_max(source: &StillImage, longest_side: u32) -> Result<RgbaImage, Error> {
    let limit = longest_side.clamp(1, 1024);
    let size = source.dimensions;
    let longest = size.width().max(size.height());
    if longest <= limit {
        return Ok(source.pixels.clone());
    }
    let scaled = |side| ((u64::from(side) * u64::from(limit)) / u64::from(longest)).max(1) as u32;
    let target =
        Dimensions::new(scaled(size.width()), scaled(size.height())).ok_or(Error::InvalidPixels)?;
    resize_crop(
        &source.pixels,
        CropPose::default().rect(size, size),
        target,
        FilterType::Bilinear,
    )
}

fn resize_crop(
    source: &RgbaImage,
    rect: CropRect,
    size: Dimensions,
    filter: FilterType,
) -> Result<RgbaImage, Error> {
    let mut destination = RgbaImage::new(size.width(), size.height());
    let options = ResizeOptions::new()
        .crop(rect.left, rect.top, rect.width, rect.height)
        .resize_alg(ResizeAlg::Convolution(filter))
        .use_alpha(true);
    Resizer::new().resize(source, &mut destination, Some(&options))?;
    Ok(destination)
}

fn apply_border(pixels: &mut RgbaImage, border: Border, size: Dimensions) {
    let t = border.effective(size);
    if t == 0 {
        return;
    }
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        if x < t || x >= size.width() - t || y < t || y >= size.height() - t {
            *pixel = Rgba(border.rgba);
        }
    }
}
