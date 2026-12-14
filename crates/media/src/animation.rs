use std::{
    fs::{File, Metadata},
    io::BufReader,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use image::{
    AnimationDecoder, DynamicImage, Frames, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::{LoopCount, Orientation},
};
use melondae_core::{Dimensions, FrameRef, Trim};

use crate::{Error, ExportControl, Ffmpeg, FfmpegVideo, StillImage, ffmpeg::RawVideo};

const MAX_CANVAS_PIXELS: u64 = 8_000_000;
const MAX_ANIMATION_FRAMES: usize = 250_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoopSpec {
    Infinite,
    Plays(u32),
}

pub struct AnimationSource {
    pub path: PathBuf,
    codec: SourceCodec,
    pub frames: Vec<FrameRef>,
    pub duration_us: u64,
    pub loops: LoopSpec,
    version: FileVersion,
}

enum SourceCodec {
    Image(ImageFormat),
    Video { video: FfmpegVideo, precise: bool },
}

#[derive(Clone, PartialEq)]
struct FileVersion {
    bytes: u64,
    modified: Option<SystemTime>,
}

impl FileVersion {
    fn read(metadata: &Metadata) -> Self {
        Self {
            bytes: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }
}

impl AnimationSource {
    pub fn video(&self) -> Option<&FfmpegVideo> {
        match &self.codec {
            SourceCodec::Video { video, .. } => Some(video),
            SourceCodec::Image(_) => None,
        }
    }

    pub fn video_is_precise(&self) -> bool {
        matches!(self.codec, SourceCodec::Video { precise: true, .. })
    }

    pub fn refine_video(&self, trim: Trim) -> Result<Self, Error> {
        self.refine_controlled(trim, None)
    }

    pub fn refine_controlled(
        &self,
        trim: Trim,
        control: Option<&ExportControl>,
    ) -> Result<Self, Error> {
        let video = self.video().ok_or(Error::Unsupported)?;
        self.validate_file()?;
        let frames = video.precise_controlled(trim, control)?;
        self.validate_file()?;
        Ok(Self {
            path: self.path.clone(),
            codec: SourceCodec::Video {
                video: video.clone(),
                precise: true,
            },
            frames,
            duration_us: self.duration_us,
            loops: self.loops,
            version: self.version.clone(),
        })
    }

    fn validate_file(&self) -> Result<(), Error> {
        if FileVersion::read(&std::fs::metadata(&self.path)?) != self.version {
            return Err(Error::SourceChanged);
        }
        Ok(())
    }
}

struct Decoder {
    frames: Frames<'static>,
    orientation: Orientation,
    has_icc: bool,
    loops: LoopSpec,
}

pub fn open_animation(path: &Path) -> Result<AnimationSource, Error> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    let version = FileVersion::read(&metadata);
    if !metadata.is_file() || version.bytes > 160 * 1024 * 1024 {
        return Err(Error::SourceLimit);
    }
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let format = reader.format().ok_or(Error::Unsupported)?;
    let reader = reader.into_inner();
    let mut frames = Vec::new();
    let mut duration_us = 0;
    let loops = match format {
        ImageFormat::Gif => {
            let mut options = gif::DecodeOptions::new();
            options.skip_frame_decoding(true);
            options.check_frame_consistency(true);
            let mut decoder = options.read_info(reader)?;
            validate_canvas(u32::from(decoder.width()), u32::from(decoder.height()))?;
            while let Some(frame) = decoder.read_next_frame()? {
                push_ref(
                    &mut frames,
                    &mut duration_us,
                    u64::from(frame.delay) * 10_000,
                )?;
            }
            match decoder.repeat() {
                gif::Repeat::Infinite => LoopSpec::Infinite,
                gif::Repeat::Finite(repeat) => LoopSpec::Plays(u32::from(repeat) + 1),
            }
        }
        ImageFormat::Png | ImageFormat::WebP => {
            let decoder = Decoder::from_reader(reader, format)?;
            for frame in decoder.frames {
                let (num, den) = frame?.delay().numer_denom_ms();
                let numerator = u64::from(num) * 1000;
                let denominator = u64::from(den).max(1);
                push_ref(
                    &mut frames,
                    &mut duration_us,
                    (numerator + denominator / 2) / denominator,
                )?;
            }
            decoder.loops
        }
        _ => return Err(Error::Unsupported),
    };
    if frames.is_empty() {
        return Err(Error::AnimationTiming);
    }
    Ok(AnimationSource {
        path: path.to_path_buf(),
        codec: SourceCodec::Image(format),
        frames,
        duration_us,
        loops,
        version,
    })
}

pub fn open_video(path: &Path, tools: &Ffmpeg) -> Result<AnimationSource, Error> {
    if !Ffmpeg::recognizes(path)? {
        return Err(Error::Unsupported);
    }
    let version = FileVersion::read(&std::fs::metadata(path)?);
    let video = tools.probe(path)?;
    let frames = video.preview_refs();
    Ok(AnimationSource {
        path: path.to_path_buf(),
        duration_us: video.duration_us,
        frames,
        loops: LoopSpec::Infinite,
        codec: SourceCodec::Video {
            video,
            precise: false,
        },
        version,
    })
}

fn push_ref(frames: &mut Vec<FrameRef>, duration: &mut u64, delay: u64) -> Result<(), Error> {
    if frames.len() >= MAX_ANIMATION_FRAMES {
        return Err(Error::SourceLimit);
    }
    let delay = delay.max(1_000);
    frames.push(FrameRef {
        index: frames.len() as u32,
        source_time_us: *duration,
        duration_us: delay,
    });
    *duration = duration.checked_add(delay).ok_or(Error::AnimationTiming)?;
    Ok(())
}

impl Decoder {
    fn from_source(source: &AnimationSource) -> Result<Self, Error> {
        let SourceCodec::Image(format) = source.codec else {
            return Err(Error::Unsupported);
        };
        let file = File::open(&source.path)?;
        if FileVersion::read(&file.metadata()?) != source.version {
            return Err(Error::SourceChanged);
        }
        Self::from_reader(BufReader::new(file), format)
    }

    fn from_reader(reader: BufReader<File>, format: ImageFormat) -> Result<Self, Error> {
        let mut limits = Limits::default();
        limits.max_alloc = Some(104 * 1024 * 1024);
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);

        fn info(
            decoder: &mut impl ImageDecoder,
            limits: &Limits,
        ) -> Result<(Orientation, bool), Error> {
            let (width, height) = decoder.dimensions();
            validate_canvas(width, height)?;
            decoder.set_limits(limits.clone())?;
            Ok((decoder.orientation()?, decoder.icc_profile()?.is_some()))
        }

        let loops = |count| match count {
            LoopCount::Infinite => LoopSpec::Infinite,
            LoopCount::Finite(plays) => LoopSpec::Plays(plays.get()),
        };
        match format {
            ImageFormat::Gif => {
                let mut decoder = GifDecoder::new(reader)?;
                let (orientation, has_icc) = info(&mut decoder, &limits)?;
                let loops = loops(decoder.loop_count());
                Ok(Self {
                    orientation,
                    has_icc,
                    loops,
                    frames: decoder.into_frames(),
                })
            }
            ImageFormat::Png => {
                let mut decoder = PngDecoder::with_limits(reader, limits.clone())?;
                if !decoder.is_apng()? {
                    return Err(Error::Unsupported);
                }
                let (orientation, has_icc) = info(&mut decoder, &limits)?;
                let apng = decoder.apng()?;
                let loops = loops(apng.loop_count());
                Ok(Self {
                    orientation,
                    has_icc,
                    loops,
                    frames: apng.into_frames(),
                })
            }
            ImageFormat::WebP => {
                let mut decoder = WebPDecoder::new(reader)?;
                if !decoder.has_animation() {
                    return Err(Error::Unsupported);
                }
                let (orientation, has_icc) = info(&mut decoder, &limits)?;
                let loops = loops(decoder.loop_count());
                Ok(Self {
                    orientation,
                    has_icc,
                    loops,
                    frames: decoder.into_frames(),
                })
            }
            _ => Err(Error::Unsupported),
        }
    }
}

fn validate_canvas(width: u32, height: u32) -> Result<Dimensions, Error> {
    Dimensions::new(width, height)
        .filter(|size| width.max(height) <= 16_384 && size.pixels() <= MAX_CANVAS_PIXELS)
        .ok_or(Error::SourceLimit)
}

pub struct FrameReader {
    source: Arc<AnimationSource>,
    image_decoder: Option<Decoder>,
    video_decoder: Option<RawVideo>,
    next_index: u32,
    current: Option<Arc<StillImage>>,
    control: Option<ExportControl>,
}

impl FrameReader {
    pub fn new(source: Arc<AnimationSource>) -> Result<Self, Error> {
        Self::with_control(source, None)
    }

    pub fn with_control(
        source: Arc<AnimationSource>,
        control: Option<&ExportControl>,
    ) -> Result<Self, Error> {
        if let Some(control) = control {
            control.check()?;
        }
        source.validate_file()?;
        let image_decoder = if source.video().is_none() {
            Some(Decoder::from_source(&source)?)
        } else {
            None
        };
        Ok(Self {
            source,
            image_decoder,
            video_decoder: None,
            next_index: 0,
            current: None,
            control: control.cloned(),
        })
    }

    pub fn for_source(&self, source: &Arc<AnimationSource>) -> bool {
        Arc::ptr_eq(&self.source, source)
    }

    pub fn read(&mut self, index: u32) -> Result<Arc<StillImage>, Error> {
        if let Some(control) = &self.control {
            control.check()?;
        }
        if index as usize >= self.source.frames.len() {
            return Err(Error::AnimationTiming);
        }
        if self.next_index == index + 1
            && let Some(existing) = &self.current
        {
            return Ok(existing.clone());
        }
        if self.source.video().is_some() {
            self.current = None;
            let decoded = match self.read_video(index) {
                Ok(decoded) => Arc::new(decoded),
                Err(error) => {
                    self.video_decoder = None;
                    return Err(error);
                }
            };
            self.current = Some(decoded.clone());
            return Ok(decoded);
        }
        if index < self.next_index {
            self.image_decoder = Some(Decoder::from_source(&self.source)?);
            self.next_index = 0;
        }
        self.current = None;
        let decoder = self.image_decoder.as_mut().ok_or(Error::AnimationTiming)?;
        while self.next_index <= index {
            if let Some(control) = &self.control {
                control.check()?;
            }
            let frame = decoder.frames.next().ok_or(Error::AnimationTiming)??;
            self.next_index += 1;
            if self.next_index == index + 1 {
                let mut image = DynamicImage::ImageRgba8(frame.into_buffer());
                image.apply_orientation(decoder.orientation);
                let pixels = image.into_rgba8();
                let dimensions = validate_canvas(pixels.width(), pixels.height())?;
                let image = Arc::new(StillImage {
                    pixels,
                    dimensions,
                    format: match self.source.codec {
                        SourceCodec::Image(format) => Some(format),
                        _ => None,
                    },
                    has_icc: decoder.has_icc,
                });
                self.current = Some(image.clone());
                return Ok(image);
            }
        }
        Err(Error::AnimationTiming)
    }

    fn read_video(&mut self, index: u32) -> Result<StillImage, Error> {
        let SourceCodec::Video { video, precise } = &self.source.codec else {
            return Err(Error::Unsupported);
        };
        let reference = self.source.frames[index as usize];
        if !precise {
            let result = video
                .preview_frame(reference.source_time_us)
                .or_else(|error| {
                    let prior = reference
                        .source_time_us
                        .saturating_sub(reference.duration_us);
                    if prior == reference.source_time_us {
                        Err(error)
                    } else {
                        video.preview_frame(prior)
                    }
                });
            if result.is_ok() {
                self.next_index = index + 1;
            }
            return result;
        }
        if self.video_decoder.is_none() || index < self.next_index || index - self.next_index > 100
        {
            self.source.validate_file()?;
            self.video_decoder = None;
            self.video_decoder =
                Some(video.stream(reference.source_time_us, false, self.control.as_ref())?);
            self.next_index = index;
        }
        let pipe = self.video_decoder.as_mut().ok_or(Error::AnimationTiming)?;
        while self.next_index < index {
            let _ = pipe.frame(video.dimensions)?;
            self.next_index += 1;
        }
        let frame = pipe.frame(video.dimensions)?;
        self.next_index += 1;
        Ok(video.still(frame))
    }
}
