use std::{borrow::Cow, fs::File, io::BufReader, path::Path, sync::Arc};

use image::{AnimationDecoder, codecs::gif::GifDecoder};
use melondae_core::{Border, CropPose, CropTrack, Dimensions, Edit, Motion, Trim, build_frames};
use melondae_media::{
    Dither, Error, ExportControl, FrameReader, GifBudget, GifDelivery, GifLoop, GifOptions,
    GifRequest, LoopSpec, export_controlled, export_gif, export_gif_with_crop, open_animation,
};

const RED: [u8; 4] = [230, 10, 40, 255];
const GREEN: [u8; 4] = [0, 196, 34, 255];
const BLUE: [u8; 4] = [4, 72, 214, 255];

fn partial_fixture(path: &Path) {
    let palette = [0, 0, 0, 230, 10, 40, 0, 196, 34, 4, 72, 214];
    let mut encoder = gif::Encoder::new(File::create(path).unwrap(), 9, 14, &palette).unwrap();
    encoder.set_repeat(gif::Repeat::Finite(2)).unwrap();
    for (bounds, color, delay, dispose) in [
        ([0, 0, 8, 14], 1, 5, gif::DisposalMethod::Keep),
        ([2, 3, 2, 2], 2, 9, gif::DisposalMethod::Previous),
        ([5, 3, 2, 2], 3, 4, gif::DisposalMethod::Background),
        ([0, 8, 1, 2], 2, 8, gif::DisposalMethod::Keep),
    ] {
        let [left, top, width, height] = bounds;
        encoder
            .write_frame(&gif::Frame {
                left,
                top,
                width,
                height,
                delay,
                dispose,
                transparent: Some(0),
                buffer: Cow::Owned(vec![color; usize::from(width) * usize::from(height)]),
                ..gif::Frame::default()
            })
            .unwrap();
    }
    encoder.into_inner().unwrap();
}

#[test]
fn partial_frames_respect_keep_previous_background_and_transparency() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("parcial ñ.gif");
    partial_fixture(&path);
    let source = Arc::new(open_animation(&path).unwrap());
    assert_eq!(source.frames.len(), 4);
    assert_eq!(source.duration_us, 260_000);
    assert_eq!(source.loops, LoopSpec::Plays(3));
    let mut reader = FrameReader::new(source).unwrap();
    let first = reader.read(0).unwrap();
    assert_eq!(first.pixels.get_pixel(2, 3).0, RED);
    assert_eq!(first.pixels.get_pixel(8, 3)[3], 0);
    let second = reader.read(1).unwrap();
    assert_eq!(second.pixels.get_pixel(2, 3).0, GREEN);
    assert_eq!(second.pixels.get_pixel(5, 3).0, RED);
    let third = reader.read(2).unwrap();
    assert_eq!(third.pixels.get_pixel(2, 3).0, RED);
    assert_eq!(third.pixels.get_pixel(5, 3).0, BLUE);
    let last = reader.read(3).unwrap();
    assert_eq!(last.pixels.get_pixel(5, 3)[3], 0);
    assert_eq!(last.pixels.get_pixel(0, 8).0, GREEN);
    assert_eq!(reader.read(0).unwrap().pixels, first.pixels);
}

#[test]
fn exported_gif_reopens_with_exact_delays_transparency_and_border() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("parcial.gif");
    let output = directory.path().join("resultado á.gif");
    partial_fixture(&input);
    let original = std::fs::read(&input).unwrap();
    let source = Arc::new(open_animation(&input).unwrap());
    let frames = build_frames(
        &source.frames,
        Trim {
            start_us: 10_000,
            end_us: 260_000,
        },
        None,
    )
    .unwrap();
    let border = [211, 129, 89, 255];
    let edit = Edit {
        custom: Dimensions::custom(9, 14),
        border: Border {
            rgba: border,
            ..Default::default()
        },
        ..Edit::default()
    };
    let report = export_gif(
        source,
        &frames,
        edit,
        &output,
        GifOptions {
            loops: GifLoop::Source,
            dither: Dither::None,
            ..GifOptions::default()
        },
    )
    .unwrap();
    assert_eq!(report.frames, 4);
    assert_eq!(report.duration_us, 250_000);
    assert_eq!(report.bytes, std::fs::metadata(&output).unwrap().len());
    assert_eq!(original, std::fs::read(input).unwrap());
    let reopened = open_animation(&output).unwrap();
    assert_eq!(reopened.loops, LoopSpec::Plays(3));
    assert_eq!(
        reopened
            .frames
            .iter()
            .map(|r| r.duration_us)
            .collect::<Vec<_>>(),
        [40_000, 90_000, 40_000, 80_000]
    );
    let frames = GifDecoder::new(BufReader::new(File::open(output).unwrap()))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap();
    for frame in &frames {
        assert_eq!(frame.buffer().dimensions(), (9, 14));
        assert_eq!(frame.buffer().get_pixel(0, 0).0, border);
    }
    assert_eq!(frames[3].buffer().get_pixel(5, 3)[3], 0);
    assert_ne!(
        frames[1].buffer().get_pixel(2, 3),
        frames[2].buffer().get_pixel(2, 3)
    );
}

#[test]
fn apng_and_animated_webp_keep_composed_frames_and_timing() {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        (
            "grid.apng",
            include_bytes!("../../../tests/fixtures/animation/grid.apng").as_slice(),
        ),
        (
            "grid.webp",
            include_bytes!("../../../tests/fixtures/animation/grid.webp").as_slice(),
        ),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        assert!(matches!(
            melondae_media::open_still(&path),
            Err(melondae_media::Error::Animated)
        ));
        let source = Arc::new(open_animation(&path).unwrap());
        assert_eq!(source.frames.len(), 4, "{name}");
        assert_eq!(source.duration_us, 800_000, "{name}");
        let mut reader = FrameReader::new(source).unwrap();
        let first = reader.read(0).unwrap();
        let last = reader.read(3).unwrap();
        assert_eq!(first.pixels.dimensions(), (64, 40));
        assert_eq!(last.pixels.dimensions(), (64, 40));
        assert_ne!(first.pixels, last.pixels, "{name}");
    }
}

#[test]
fn animated_crop_renders_at_source_times_after_reversing() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("bands.gif");
    let colors = [230, 10, 40, 0, 196, 34, 4, 72, 214];
    let mut encoder = gif::Encoder::new(File::create(&input).unwrap(), 24, 8, &colors).unwrap();
    let bands = (0..8)
        .flat_map(|_| (0..24).map(|x| x / 8))
        .collect::<Vec<u8>>();
    for _ in 0..3 {
        encoder
            .write_frame(&gif::Frame {
                width: 24,
                height: 8,
                delay: 5,
                buffer: Cow::Borrowed(&bands),
                ..gif::Frame::default()
            })
            .unwrap();
    }
    encoder.into_inner().unwrap();
    let source = Arc::new(open_animation(&input).unwrap());
    let trim = Trim {
        start_us: 0,
        end_us: 150_000,
    };
    let edit = Edit {
        custom: Dimensions::custom(8, 8),
        border: Border {
            enabled: false,
            ..Default::default()
        },
        ..Edit::default()
    };
    let plan = Motion {
        reverse: true,
        ..Motion::default()
    }
    .apply(build_frames(&source.frames, trim, None).unwrap())
    .unwrap();
    let mut track = CropTrack::animated();
    track.set(
        0,
        CropPose {
            center_x: 0.0,
            ..CropPose::default()
        },
    );
    track.set(
        100_000,
        CropPose {
            center_x: 1.0,
            ..CropPose::default()
        },
    );
    let destination = dir.path().join("reverse.gif");
    export_gif_with_crop(
        source,
        &plan,
        edit,
        &track,
        &destination,
        GifOptions {
            dither: Dither::None,
            ..GifOptions::default()
        },
    )
    .unwrap();
    let frames = GifDecoder::new(BufReader::new(File::open(destination).unwrap()))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap();
    assert_eq!(
        frames
            .iter()
            .map(|frame| frame.buffer().get_pixel(4, 4).0)
            .collect::<Vec<_>>(),
        [BLUE, GREEN, RED]
    );
}

#[test]
fn size_target_reports_bytes_and_requires_explicit_save_if_missed() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("fixture.gif");
    let output = dir.path().join("target.gif");
    partial_fixture(&input);
    let source = Arc::new(open_animation(&input).unwrap());
    let frames = build_frames(
        &source.frames,
        Trim {
            start_us: 0,
            end_us: 260_000,
        },
        None,
    )
    .unwrap();
    let crop = CropTrack::default();
    let gif = |target| {
        export_controlled(
            GifRequest {
                source: source.clone(),
                frames: &frames,
                edit: Edit::default(),
                crop: &crop,
                path: &output,
                options: GifOptions::default(),
                budget: GifBudget {
                    target_bytes: Some(target),
                    ..GifBudget::default()
                },
            },
            &ExportControl::default(),
        )
        .unwrap()
    };
    let GifDelivery::TooLarge(best) = gif(1) else {
        panic!("1 byte cannot hold a GIF")
    };
    assert!(!output.exists());
    assert_eq!(best.target_bytes, 1);
    let bytes = best.report.bytes;
    best.save().unwrap();
    assert_eq!(std::fs::metadata(&output).unwrap().len(), bytes);
    assert_eq!(open_animation(&output).unwrap().duration_us, 260_000);
    let other = dir.path().join("within-budget.gif");
    let request = GifRequest {
        source,
        frames: &frames,
        edit: Edit::default(),
        crop: &crop,
        path: &other,
        options: GifOptions::default(),
        budget: GifBudget {
            target_bytes: Some(250_000),
            ..GifBudget::default()
        },
    };
    let GifDelivery::Written(hits) = export_controlled(request, &ExportControl::default()).unwrap()
    else {
        panic!("the fixture should fit the 250 kB target");
    };
    assert_eq!(hits.bytes, std::fs::metadata(&other).unwrap().len());
    assert_eq!(hits.duration_us, 260_000);
}

#[test]
fn cancellation_cleans_up_temporary_frames_and_preserves_files() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("fixture.gif");
    let output = dir.path().join("cancelled.gif");
    partial_fixture(&input);
    let original = std::fs::read(&input).unwrap();
    let source = Arc::new(open_animation(&input).unwrap());
    let mut frames = build_frames(
        &source.frames,
        Trim {
            start_us: 0,
            end_us: 260_000,
        },
        None,
    )
    .unwrap();
    frames = frames.repeat(36);
    let control = ExportControl::default();
    let worker_control = control.clone();
    let destination = output.clone();
    let worker = std::thread::spawn(move || {
        export_controlled(
            GifRequest {
                source,
                frames: &frames,
                edit: Edit::default(),
                crop: &CropTrack::default(),
                path: &destination,
                options: GifOptions::default(),
                budget: GifBudget::default(),
            },
            &worker_control,
        )
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while control.progress().0 == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(control.progress().0 > 0);
    control.cancel();
    assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
    assert!(!output.exists());
    assert_eq!(std::fs::read(&input).unwrap(), original);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
