use image::{Rgba, RgbaImage};
use melondae_core::{Adjustments, Border, Dimensions, Edit, Preset, Resampling};
use melondae_media::{dominant_colors, render_card, render_preview, still_from_rgba};

#[test]
fn neutral_adjustments_preserve_rgba_at_native_resolution() {
    let fixture = RgbaImage::from_fn(350, 350, |x, y| {
        Rgba([x as u8, y as u8, 200, ((x + y) % 255) as u8])
    });
    let source = still_from_rgba(350, 350, fixture.clone().into_raw()).unwrap();
    let edit = Edit {
        preset: Preset::Square,
        border: Border {
            enabled: false,
            ..Border::default()
        },
        ..Edit::default()
    };
    let preview = render_preview(&source, edit).unwrap();
    assert_eq!(preview.pre_border, fixture);
    assert_eq!(preview.result, fixture);
    assert_eq!(render_card(&source, edit).unwrap(), fixture);
}

#[test]
fn preview_uses_identical_pixels_and_keeps_pre_border_samples() {
    let fixture = RgbaImage::from_fn(64, 32, |x, _| {
        if x < 32 {
            Rgba([220, 10, 40, 255])
        } else {
            Rgba([30, 120, 230, 96])
        }
    });
    let source = still_from_rgba(64, 32, fixture.into_raw()).unwrap();
    let edit = Edit {
        custom: Dimensions::custom(67, 43),
        adjustments: Adjustments {
            brightness: 16,
            contrast: 10,
            saturation: -100,
            sharpness: 50,
        },
        resampling: Resampling::CatmullRom,
        ..Edit::default()
    };
    let preview = render_preview(&source, edit).unwrap();
    let card = render_card(&source, edit).unwrap();
    assert_eq!(card, preview.result);
    assert_eq!(card.dimensions(), (67, 43));
    assert_eq!(card.get_pixel(0, 0).0, [255; 4]);
    let sample = preview.pre_border.get_pixel(0, 0).0;
    assert_ne!(sample, [255; 4]);
    assert_eq!(sample[0], sample[1]);
    assert_eq!(sample[1], sample[2]);
    assert_eq!(sample[3], 255);
    assert_eq!(card.get_pixel(60, 20)[3], 96);
    assert!(!preview.colors.contains(&[255; 3]));
}

#[test]
fn dominant_colors_exclude_transparency_and_are_deterministic() {
    let palette = [
        [12, 30, 48],
        [22, 66, 123],
        [99, 191, 155],
        [201, 117, 13],
        [241, 229, 91],
    ];
    let fixture = RgbaImage::from_fn(180, 50, |x, _| {
        let Some(&[r, g, b]) = palette.get((x / 30) as usize) else {
            return Rgba([255, 9, 255, 0]);
        };
        Rgba([r, g, b, 255])
    });
    assert_eq!(dominant_colors(&fixture), palette);
    assert_eq!(dominant_colors(&fixture), dominant_colors(&fixture));
    assert!(Dimensions::custom(2048, 2048).is_none());
    assert_eq!(Dimensions::custom(225, 350).unwrap().pixels(), 78_750);
}
