use std::fs;

use image::{ImageFormat, Rgba, RgbaImage};
use melondae_core::{Border, CropPose, Edit, Preset};
use melondae_media::{
    Error, StillFormat, StillOptions, export_still, open_still, render_card, still_from_rgba,
};

fn grid() -> RgbaImage {
    RgbaImage::from_fn(640, 370, |x, y| {
        if (x / 37 + y / 37) % 2 == 0 {
            Rgba([(x / 3) as u8, 15, 100, 255])
        } else {
            Rgba([20, (y / 2) as u8, 230, 255])
        }
    })
}

#[test]
fn reopens_three_export_formats_by_signature_and_preserves_input() {
    let scratch = tempfile::tempdir().unwrap();
    let pixels = grid();
    for (format, codec) in [
        (StillFormat::Png, ImageFormat::Png),
        (StillFormat::Jpeg, ImageFormat::Jpeg),
        (StillFormat::WebP, ImageFormat::WebP),
    ] {
        let path = scratch
            .path()
            .join(format!("imagen á {}.dat", format.extension()));
        let options = StillOptions {
            format,
            ..StillOptions::default()
        };
        let bytes = export_still(&pixels, &path, options).unwrap();
        let original = fs::read(&path).unwrap();
        assert_eq!(bytes, original.len() as u64);
        let source = open_still(&path).unwrap();
        assert_eq!(source.format, Some(codec));
        assert_eq!(source.pixels.dimensions(), pixels.dimensions());
        assert!(matches!(
            export_still(&pixels, &path, options),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists
        ));
        assert_eq!(original, fs::read(&path).unwrap());
    }
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 3);
}

#[test]
fn exact_dimensions_border_and_crop_motion() {
    let pixels = grid();
    let source = still_from_rgba(640, 370, pixels.into_raw()).unwrap();
    for preset in Preset::ALL {
        let base = Edit {
            preset,
            ..Edit::default()
        };
        let white = render_card(&source, base).unwrap();
        let custom = render_card(
            &source,
            Edit {
                border: Border {
                    rgba: [3, 24, 90, 255],
                    thickness: 3,
                    enabled: true,
                },
                ..base
            },
        )
        .unwrap();
        let disabled = render_card(
            &source,
            Edit {
                border: Border {
                    enabled: false,
                    ..base.border
                },
                ..base
            },
        )
        .unwrap();
        let (w, h) = white.dimensions();
        assert_eq!(
            (w, h),
            (preset.dimensions().width(), preset.dimensions().height())
        );
        for (x, y, p) in white.enumerate_pixels() {
            let edge = x == 0 || y == 0 || x == w - 1 || y == h - 1;
            let custom_edge = x < 3 || y < 3 || x >= w - 3 || y >= h - 3;
            assert_eq!(
                p,
                if edge {
                    &Rgba([255; 4])
                } else {
                    disabled.get_pixel(x, y)
                }
            );
            assert_eq!(
                custom.get_pixel(x, y),
                if custom_edge {
                    &Rgba([3, 24, 90, 255])
                } else {
                    disabled.get_pixel(x, y)
                }
            );
        }
        let moved = render_card(
            &source,
            Edit {
                pose: CropPose {
                    center_x: 0.1,
                    center_y: 0.9,
                    zoom: 2.0,
                },
                ..base
            },
        )
        .unwrap();
        assert_ne!(white.get_pixel(w / 2, h / 2), moved.get_pixel(w / 2, h / 2));
        let scratch = tempfile::tempdir().unwrap();
        let output = scratch.path().join("tarjeta.png");
        export_still(&custom, &output, StillOptions::default()).unwrap();
        assert_eq!(open_still(&output).unwrap().pixels, custom);
    }
}

#[test]
fn jpeg_exif_applies_visual_orientation() {
    let scratch = tempfile::tempdir().unwrap();
    let source = RgbaImage::from_fn(36, 16, |x, _| {
        if x < 18 {
            Rgba([220, 20, 10, 255])
        } else {
            Rgba([0, 35, 201, 255])
        }
    });
    let jpeg = scratch.path().join("original.jpg");
    export_still(
        &source,
        &jpeg,
        StillOptions {
            format: StillFormat::Jpeg,
            ..StillOptions::default()
        },
    )
    .unwrap();
    let bytes = fs::read(jpeg).unwrap();
    let exif = b"Exif\0\0II\x2A\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let mut rotated = vec![0xff, 0xd8, 0xff, 0xe1];
    rotated.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    rotated.extend_from_slice(exif);
    rotated.extend_from_slice(&bytes[2..]);
    let path = scratch.path().join("rotación.jpg");
    fs::write(&path, rotated).unwrap();
    let parsed = open_still(&path).unwrap();
    assert_eq!(parsed.pixels.dimensions(), (16, 36));
    assert!(parsed.pixels.get_pixel(8, 5)[0] > 190);
    assert!(parsed.pixels.get_pixel(8, 31)[2] > 170);
}

#[test]
fn rejects_corrupt_and_oversized_inputs_before_frame_decode() {
    let scratch = tempfile::tempdir().unwrap();
    let corrupt = scratch.path().join("broken.jpg");
    fs::write(&corrupt, [0xff, 0xd8, 0xff, 0, 0]).unwrap();
    assert!(open_still(&corrupt).is_err());

    let oversized = scratch.path().join("huge.bmp");
    let mut header = vec![0u8; 54];
    header[..2].copy_from_slice(b"BM");
    header[2..6].copy_from_slice(&54u32.to_le_bytes());
    header[10..14].copy_from_slice(&54u32.to_le_bytes());
    header[14..18].copy_from_slice(&40u32.to_le_bytes());
    header[18..22].copy_from_slice(&30_000i32.to_le_bytes());
    header[22..26].copy_from_slice(&30_000i32.to_le_bytes());
    header[26..28].copy_from_slice(&1u16.to_le_bytes());
    header[28..30].copy_from_slice(&24u16.to_le_bytes());
    fs::write(&oversized, header).unwrap();
    assert!(matches!(
        open_still(&oversized),
        Err(Error::SourceLimit | Error::Image(image::ImageError::Limits(_)))
    ));
}
