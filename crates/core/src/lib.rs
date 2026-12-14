#![forbid(unsafe_code)]

mod crop;
mod crop_track;
mod edit;
mod timeline;

pub use crop::{CropPose, CropRect, Dimensions, Preset};
pub use crop_track::{CropKeyframe, CropTrack};
pub use edit::{Adjustments, Border, Edit, History, Resampling};
pub use timeline::{
    FrameRef, GifTiming, Motion, OutputFrame, Trim, build_frames, frame_at, gif_timing,
};

pub const APP_NAME: &str = "Melon~dae";
