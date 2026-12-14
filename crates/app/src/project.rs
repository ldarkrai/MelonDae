use std::{
    fs,
    path::{Path, PathBuf},
};

use melondae_core::{CropTrack, Edit, OutputFrame};
use melondae_media::{AnimationSource, Error, GifBudget, StillImage, StillOptions};
use melondae_storage::{Origin, Project, ProjectError, save_project};

use crate::{playback::AnimationSettings, presets::GifProfile};

#[derive(Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct State {
    pub edit: Edit,
    pub output: StillOptions,
    pub source_size: [u32; 2],
    pub animation: Option<Animation>,
}

#[derive(Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Animation {
    pub settings: AnimationSettings,
    pub track: CropTrack,
    pub frames: Option<Vec<OutputFrame>>,
    pub budget: GifBudget,
    pub gif: bool,
    pub raw_frame: bool,
    #[serde(default)]
    pub time_us: u64,
}

impl State {
    pub fn validate(&self, source: Option<&AnimationSource>) -> Result<(), ProjectError> {
        if !self.edit.is_valid()
            || !(1..=100).contains(&self.output.jpeg_quality)
            || self.source_size.contains(&0)
        {
            return Err(ProjectError::Invalid);
        }
        match (&self.animation, source) {
            (None, None) => Ok(()),
            (Some(animation), Some(source)) => {
                let settings = animation.settings;
                if !animation.track.is_valid()
                    || settings.trim.start_us >= settings.trim.end_us
                    || settings.trim.end_us > source.duration_us
                    || !(25..=400).contains(&settings.motion.speed_percent)
                    || !(GifProfile {
                        options: settings.gif,
                        budget: animation.budget,
                        fps: settings.fps,
                    })
                    .valid()
                    || animation.frames.as_ref().is_some_and(|frames| {
                        frames.is_empty()
                            || frames.len() > 250_000
                            || frames.iter().any(|entry| {
                                entry.duration_us == 0
                                    || source.frames.get(entry.source.index as usize)
                                        != Some(&entry.source)
                            })
                    })
                {
                    Err(ProjectError::Invalid)
                } else {
                    Ok(())
                }
            }
            _ => Err(ProjectError::Invalid),
        }
    }
}

pub fn store(
    destination: &Path,
    replace: bool,
    original: Option<&Path>,
    pixels: &StillImage,
    state: State,
    data: Option<&Path>,
) -> Result<PathBuf, ProjectError> {
    let save = |source: &Path| {
        let origin = Origin::capture(source, destination)?;
        save_project(destination, &Project::new(origin, state), replace)
    };
    if let Some(source) = original {
        save(source)?;
        return Ok(source.to_path_buf());
    }
    let directory = data
        .or_else(|| destination.parent())
        .ok_or(ProjectError::Invalid)?
        .join("sources");
    fs::create_dir_all(&directory)?;
    let mut temporary = tempfile::Builder::new()
        .prefix("clipboard-")
        .suffix(".png")
        .tempfile_in(directory)?;
    use image::ImageEncoder;
    image::codecs::png::PngEncoder::new(temporary.as_file_mut())
        .write_image(
            &pixels.pixels,
            pixels.pixels.width(),
            pixels.pixels.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(map_image)?;
    temporary.as_file().sync_all()?;
    let (_, source) = temporary.keep().map_err(|error| error.error)?;
    if let Err(error) = save(&source) {
        let _ = fs::remove_file(&source);
        return Err(error);
    }
    Ok(source)
}

fn map_image(error: image::ImageError) -> ProjectError {
    ProjectError::Io(std::io::Error::other(error))
}

pub fn media_failure(error: Error) -> ProjectError {
    ProjectError::Io(std::io::Error::other(error))
}
