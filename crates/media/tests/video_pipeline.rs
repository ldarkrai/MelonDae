use std::{path::PathBuf, sync::Arc};

use melondae_core::{Edit, Trim, build_frames};
use melondae_media::{Ffmpeg, FrameReader, GifOptions, export_gif, open_animation, open_video};

#[test]
fn ffmpeg_probe_decode_and_export_on_development_fixtures() {
    let Some(bin) = std::env::var_os("MELONDAE_TEST_FFMPEG_BIN") else {
        eprintln!(
            "Set MELONDAE_TEST_FFMPEG_BIN and generate fixtures with scripts/video-fixtures.ps1 to run this case"
        );
        return;
    };
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/video-fixtures");
    let tools = Ffmpeg::in_directory(&PathBuf::from(bin)).unwrap();
    let output = tempfile::tempdir().unwrap();
    for suffix in ["mp4", "mov", "webm", "mkv", "avi"] {
        let input = fixtures.join(format!("CFR.{suffix}"));
        let source = open_video(&input, &tools).unwrap();
        assert_eq!(source.duration_us, 1_200_000, "{suffix}");
        let trim = Trim {
            start_us: 200_000,
            end_us: 800_000,
        };
        let clip = Arc::new(source.refine_video(trim).unwrap());
        let frames = build_frames(&clip.frames, trim, Some(10)).unwrap();
        assert_eq!(frames.len(), 6, "{suffix}");
        let path = output.path().join(format!("{suffix}.gif"));
        let report =
            export_gif(clip, &frames, Edit::default(), &path, GifOptions::default()).unwrap();
        assert_eq!(report.duration_us, 600_000);
        assert_eq!(open_animation(&path).unwrap().frames.len(), 6);
    }

    let vfr = open_video(&fixtures.join("VFR.mp4"), &tools).unwrap();
    let trim = Trim {
        start_us: 0,
        end_us: vfr.duration_us,
    };
    let exact = vfr.refine_video(trim).unwrap();
    let delays: std::collections::BTreeSet<_> =
        exact.frames.iter().map(|frame| frame.duration_us).collect();
    assert!(delays.contains(&100_000) && delays.contains(&200_000));

    for (name, dimensions) in [("SAR.mp4", (128, 64)), ("rotation.mov", (64, 96))] {
        let source = Arc::new(open_video(&fixtures.join(name), &tools).unwrap());
        let pixels = FrameReader::new(source).unwrap().read(0).unwrap();
        assert_eq!(pixels.pixels.dimensions(), dimensions);
    }
}
