#![forbid(unsafe_code)]

mod animation;
mod color;
mod export_control;
mod ffmpeg;
mod frame_store;
mod gif_export;
mod palette;
mod render;
mod static_export;
mod still;

pub use animation::{AnimationSource, FrameReader, LoopSpec, open_animation, open_video};
pub use color::dominant_colors;
pub use export_control::ExportControl;
pub use ffmpeg::{Ffmpeg, FfmpegVideo};
pub use gif_export::{
    Dither, GifBudget, GifCandidate, GifDelivery, GifLoop, GifOptions, GifReport, GifRequest,
    export_controlled, export_gif, export_gif_with_crop,
};
pub use render::{
    CardPreview, render_card, render_preview, render_preview_max, source_preview,
    source_preview_max,
};
pub use static_export::{StillFormat, StillOptions, export_still, export_still_controlled};
pub use still::{StillImage, open_still, still_from_rgba};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unsupported media format")]
    Unsupported,
    #[error("animated media requires the animation editor")]
    Animated,
    #[error("invalid or excessive animation timing")]
    AnimationTiming,
    #[error("source media changed after opening")]
    SourceChanged,
    #[error("operation cancelled")]
    Cancelled,
    #[error("frame spool needs {required} bytes, budget or available space is {available} bytes")]
    SpoolLimit { required: u64, available: u64 },
    #[error("best GIF candidate has {bytes} bytes, exceeding the target of {target} bytes")]
    TargetMissed { bytes: u64, target: u64 },
    #[error("FFmpeg and FFprobe were not found in the configured bin directory")]
    MissingFfmpeg,
    #[error("FFmpeg helper failed: {0}")]
    Ffmpeg(String),
    #[error("source exceeds the current decoding budget")]
    SourceLimit,
    #[error("invalid RGBA dimensions or byte count")]
    InvalidPixels,
    #[error("invalid destination filename")]
    InvalidDestination,
    #[error(transparent)]
    Image(#[from] image::ImageError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Resize(#[from] fast_image_resize::ResizeError),
    #[error(transparent)]
    GifDecode(#[from] gif::DecodingError),
    #[error(transparent)]
    GifEncode(#[from] gif::EncodingError),
}
