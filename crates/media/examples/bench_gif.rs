use std::{env, path::PathBuf, sync::Arc, time::Instant};

use melondae_core::{Edit, Preset, Trim, build_frames};
use melondae_media::{Ffmpeg, GifOptions, export_gif, open_video};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let source = PathBuf::from(args.next().ok_or("missing video path")?);
    let output = PathBuf::from(args.next().ok_or("missing GIF path")?);
    let preset = match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("square") => Preset::Square,
        Some("vertical") => Preset::Vertical,
        _ => return Err("expected vertical or square".into()),
    };
    let begin = Instant::now();
    let video = open_video(&source, &Ffmpeg::discover()?)?;
    let trim = Trim {
        start_us: 0,
        end_us: video.duration_us.min(10_000_000),
    };
    let indexed = Arc::new(video.refine_video(trim)?);
    let refs = build_frames(&indexed.frames, trim, Some(20)).ok_or("invalid benchmark timeline")?;
    let report = export_gif(
        indexed,
        &refs,
        Edit {
            preset,
            ..Edit::default()
        },
        &output,
        GifOptions::default(),
    )?;
    println!(
        "{} frames, {} us, {} bytes, {:.3} s",
        report.frames,
        report.duration_us,
        report.bytes,
        begin.elapsed().as_secs_f64()
    );
    Ok(())
}
