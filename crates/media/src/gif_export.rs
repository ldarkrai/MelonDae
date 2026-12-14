use std::{
    borrow::Cow,
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use melondae_core::{CropTrack, Edit, OutputFrame, gif_timing};

use crate::{
    AnimationSource, Error, ExportControl, FrameReader, LoopSpec,
    frame_store::FrameStore,
    palette::{Histogram, visible_rgb},
    render_card,
    static_export::validate_destination,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum Dither {
    None,
    #[default]
    Ordered,
    Diffusion,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum GifLoop {
    #[default]
    Infinite,
    Source,
    Plays(u16),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct GifOptions {
    pub colors: u16,
    pub dither: Dither,
    pub loops: GifLoop,
    pub alpha_threshold: u8,
    pub background: Option<[u8; 3]>,
}

impl Default for GifOptions {
    fn default() -> Self {
        Self {
            colors: 256,
            dither: Dither::Ordered,
            loops: GifLoop::Infinite,
            alpha_threshold: 128,
            background: None,
        }
    }
}

pub struct GifReport {
    pub bytes: u64,
    pub frames: usize,
    pub duration_us: u64,
    pub colors: u16,
    pub dither: Dither,
    pub reduced_fps: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct GifBudget {
    pub target_bytes: Option<u64>,
    pub allow_fps_reduction: bool,
    pub spool_bytes: u64,
}

impl Default for GifBudget {
    fn default() -> Self {
        Self {
            target_bytes: None,
            allow_fps_reduction: false,
            spool_bytes: 512 * 1024 * 1024,
        }
    }
}

pub struct GifRequest<'a> {
    pub source: Arc<AnimationSource>,
    pub frames: &'a [OutputFrame],
    pub edit: Edit,
    pub crop: &'a CropTrack,
    pub path: &'a Path,
    pub options: GifOptions,
    pub budget: GifBudget,
}

pub enum GifDelivery {
    Written(GifReport),
    TooLarge(GifCandidate),
}

pub struct GifCandidate {
    temporary: tempfile::NamedTempFile,
    path: PathBuf,
    pub report: GifReport,
    pub target_bytes: u64,
}

impl GifCandidate {
    pub fn save(self) -> Result<GifReport, Error> {
        self.temporary
            .persist_noclobber(&self.path)
            .map_err(|failure| failure.error)?;
        Ok(self.report)
    }
}

pub fn export_gif(
    source: Arc<AnimationSource>,
    frames: &[OutputFrame],
    edit: Edit,
    path: &Path,
    options: GifOptions,
) -> Result<GifReport, Error> {
    export_gif_with_crop(source, frames, edit, &CropTrack::default(), path, options)
}

pub fn export_gif_with_crop(
    source: Arc<AnimationSource>,
    frames: &[OutputFrame],
    edit: Edit,
    crop: &CropTrack,
    path: &Path,
    options: GifOptions,
) -> Result<GifReport, Error> {
    let request = GifRequest {
        source,
        frames,
        edit,
        crop,
        path,
        options,
        budget: GifBudget::default(),
    };
    match export_controlled(request, &ExportControl::default())? {
        GifDelivery::Written(report) => Ok(report),
        GifDelivery::TooLarge(_) => Err(Error::AnimationTiming),
    }
}

pub fn export_controlled(
    request: GifRequest<'_>,
    control: &ExportControl,
) -> Result<GifDelivery, Error> {
    validate_destination(request.path)?;
    control.check()?;
    if request.frames.is_empty() || !(32..=256).contains(&request.options.colors) {
        return Err(Error::AnimationTiming);
    }
    if request.path.exists() {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
    }
    let nonlinear = request
        .frames
        .windows(2)
        .any(|pair| pair[0].source.index > pair[1].source.index);
    let target = request.budget.target_bytes.filter(|&bytes| bytes > 0);
    let parent = request
        .path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut spool = if nonlinear || target.is_some() {
        Some(FrameStore::build(
            request.source.clone(),
            request.frames,
            request.edit,
            request.crop,
            parent,
            request.budget.spool_bytes,
            control,
        )?)
    } else {
        None
    };
    let mut candidates = vec![(request.options, None)];
    if target.is_some() {
        let quieter = GifOptions {
            dither: Dither::None,
            ..request.options
        };
        let half = (request.options.colors / 2).max(32);
        let quarter = (half / 2).max(32);
        candidates.extend([
            (quieter, None),
            (
                GifOptions {
                    colors: half,
                    ..quieter
                },
                None,
            ),
            (
                GifOptions {
                    colors: quarter,
                    ..quieter
                },
                None,
            ),
        ]);
        if request.budget.allow_fps_reduction {
            candidates.extend([
                (
                    GifOptions {
                        colors: half,
                        ..quieter
                    },
                    Some(10),
                ),
                (
                    GifOptions {
                        colors: quarter,
                        ..quieter
                    },
                    Some(5),
                ),
            ]);
        } else {
            candidates.push((
                GifOptions {
                    colors: 32,
                    ..quieter
                },
                None,
            ));
        }
        candidates.dedup();
    }
    let duration = gif_timing(request.frames).duration_us;
    let mut best: Option<GifCandidate> = None;
    for (options, fps) in candidates {
        control.check()?;
        let reduced = fps.and_then(|fps| resample(request.frames, fps));
        if fps.is_some()
            && reduced
                .as_ref()
                .is_none_or(|frames| gif_timing(frames).duration_us != duration)
        {
            continue;
        }
        let frames = reduced.as_deref().unwrap_or(request.frames);
        let result = encode(
            &request,
            frames,
            parent,
            options,
            fps,
            spool.as_mut(),
            control,
        )?;
        if target.is_none_or(|limit| result.report.bytes <= limit) {
            return control.publish(|| result.save()).map(GifDelivery::Written);
        }
        if best
            .as_ref()
            .is_none_or(|current| result.report.bytes < current.report.bytes)
        {
            best = Some(result);
        }
    }
    control.check()?;
    Ok(GifDelivery::TooLarge(best.ok_or(Error::AnimationTiming)?))
}

fn resample(frames: &[OutputFrame], fps: u8) -> Option<Vec<OutputFrame>> {
    let span = frames.iter().try_fold(0u64, |duration, frame| {
        duration.checked_add(frame.duration_us)
    })?;
    let count = usize::try_from(span.checked_mul(u64::from(fps))?.div_ceil(1_000_000)).ok()?;
    if count >= frames.len() {
        return None;
    }
    let step = |index| index as u64 * 1_000_000 / u64::from(fps);
    let mut cursor = 0;
    let mut until = frames.first()?.duration_us;
    Some(
        (0..count)
            .map(|index| {
                let time = step(index);
                while time >= until && cursor + 1 < frames.len() {
                    cursor += 1;
                    until += frames[cursor].duration_us;
                }
                OutputFrame {
                    source: frames[cursor].source,
                    duration_us: step(index + 1).min(span) - time,
                }
            })
            .collect(),
    )
}

fn encode(
    request: &GifRequest<'_>,
    frames: &[OutputFrame],
    parent: &Path,
    options: GifOptions,
    fps: Option<u8>,
    mut spool: Option<&mut FrameStore>,
    control: &ExportControl,
) -> Result<GifCandidate, Error> {
    if frames.is_empty() {
        return Err(Error::AnimationTiming);
    }
    let edit = request.edit;
    let timing = gif_timing(frames);
    let encoded_count = timing
        .delays_cs
        .iter()
        .try_fold(0u64, |total, delay| {
            total.checked_add(delay.div_ceil(u64::from(u16::MAX)))
        })
        .filter(|&count| count <= 500_000)
        .ok_or(Error::AnimationTiming)?;
    let border = (edit.border.effective(edit.dimensions()) > 0)
        .then(|| visible_rgb(edit.border.rgba, options))
        .flatten();

    let mut reader = if spool.is_none() {
        Some(FrameReader::with_control(
            request.source.clone(),
            Some(control),
        )?)
    } else {
        None
    };
    let mut histogram = Histogram::new();
    let stride = frames.len().saturating_sub(1).div_ceil(127).max(1);
    let mut indices: Vec<_> = (0..frames.len()).step_by(stride).collect();
    if indices.last() != Some(&(frames.len() - 1)) {
        indices.push(frames.len() - 1);
    }
    control.reset((indices.len() + frames.len()) as u32);
    for at in indices {
        control.check()?;
        let pixels = card(request, frames[at], spool.as_deref_mut(), reader.as_mut())?;
        histogram.add(&pixels, options);
        control.step();
    }
    let palette = histogram.palette(options.colors, border, options.background.is_none());
    drop(reader);

    let mut temp = tempfile::Builder::new()
        .prefix(".melondae-")
        .tempfile_in(parent)?;
    let size = edit.dimensions();
    let width = u16::try_from(size.width()).map_err(|_| Error::AnimationTiming)?;
    let height = u16::try_from(size.height()).map_err(|_| Error::AnimationTiming)?;
    let mut encoder = gif::Encoder::new(
        BufWriter::new(temp.as_file_mut()),
        width,
        height,
        &palette.rgb(),
    )?;
    let loops = match options.loops {
        GifLoop::Infinite => LoopSpec::Infinite,
        GifLoop::Source => request.source.loops,
        GifLoop::Plays(n) => LoopSpec::Plays(u32::from(n.max(1))),
    };
    encoder.set_repeat(match loops {
        LoopSpec::Infinite => gif::Repeat::Infinite,
        LoopSpec::Plays(n) => gif::Repeat::Finite(
            u16::try_from(n.saturating_sub(1)).map_err(|_| Error::AnimationTiming)?,
        ),
    })?;
    let mut reader = if spool.is_none() {
        Some(FrameReader::with_control(
            request.source.clone(),
            Some(control),
        )?)
    } else {
        None
    };
    let mut expected = Vec::with_capacity(encoded_count as usize);
    for (reference, &delay) in frames.iter().zip(&timing.delays_cs) {
        control.check()?;
        let pixels = card(request, *reference, spool.as_deref_mut(), reader.as_mut())?;
        let data = palette.index_frame(&pixels, options);
        let mut remaining = delay;
        while remaining > 0 {
            control.check()?;
            let slice = remaining.min(u64::from(u16::MAX)) as u16;
            remaining -= u64::from(slice);
            let frame = gif::Frame {
                width,
                height,
                delay: slice,
                transparent: palette.transparent_index,
                dispose: gif::DisposalMethod::Background,
                buffer: Cow::Borrowed(&data),
                ..Default::default()
            };
            encoder.write_frame(&frame)?;
            expected.push(slice);
        }
        control.step();
    }
    encoder.into_inner()?.flush()?;
    temp.as_file().sync_all()?;
    verify(temp.path(), width, height, &expected, control)?;
    let bytes = temp.as_file().metadata()?.len();
    let report = GifReport {
        bytes,
        frames: expected.len(),
        duration_us: timing.duration_us,
        colors: palette.color_count(),
        dither: options.dither,
        reduced_fps: fps,
    };
    Ok(GifCandidate {
        temporary: temp,
        path: request.path.to_path_buf(),
        report,
        target_bytes: request.budget.target_bytes.unwrap_or_default(),
    })
}

fn card(
    request: &GifRequest<'_>,
    reference: OutputFrame,
    spool: Option<&mut FrameStore>,
    reader: Option<&mut FrameReader>,
) -> Result<image::RgbaImage, Error> {
    if let Some(spool) = spool {
        return spool.read(reference.source.index);
    }
    let frame = reader
        .ok_or(Error::AnimationTiming)?
        .read(reference.source.index)?;
    let edit = Edit {
        pose: request
            .crop
            .pose_at(reference.source.source_time_us, request.edit.pose),
        ..request.edit
    };
    render_card(&frame, edit)
}

fn verify(
    path: &Path,
    width: u16,
    height: u16,
    expected: &[u16],
    control: &ExportControl,
) -> Result<(), Error> {
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    options.check_frame_consistency(true);
    let mut decoder = options.read_info(BufReader::new(File::open(path)?))?;
    if decoder.width() != width || decoder.height() != height {
        return Err(Error::AnimationTiming);
    }
    for &delay in expected {
        control.check()?;
        if decoder.read_next_frame()?.map(|frame| frame.delay) != Some(delay) {
            return Err(Error::AnimationTiming);
        }
    }
    if decoder.read_next_frame()?.is_some() {
        return Err(Error::AnimationTiming);
    }
    Ok(())
}
