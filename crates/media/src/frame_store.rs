use std::{
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
};

use image::RgbaImage;
use melondae_core::{CropTrack, Dimensions, Edit, OutputFrame};

use crate::{AnimationSource, Error, ExportControl, FrameReader, render_card};

pub struct FrameStore {
    file: File,
    indices: Vec<u32>,
    size: Dimensions,
    bytes_per_frame: u64,
}

impl FrameStore {
    pub fn build(
        source: Arc<AnimationSource>,
        frames: &[OutputFrame],
        edit: Edit,
        track: &CropTrack,
        directory: &Path,
        budget: u64,
        control: &ExportControl,
    ) -> Result<Self, Error> {
        let mut ordered = frames.iter().map(|frame| frame.source).collect::<Vec<_>>();
        ordered.sort_unstable_by_key(|frame| frame.index);
        ordered.dedup_by_key(|frame| frame.index);
        let size = edit.dimensions();
        let bytes_per_frame = size.pixels().checked_mul(4).ok_or(Error::SourceLimit)?;
        let required = bytes_per_frame
            .checked_mul(ordered.len() as u64)
            .ok_or(Error::SourceLimit)?;
        let available = fs4::available_space(directory)?
            .saturating_sub(32 * 1024 * 1024)
            .min(budget);
        if required > available {
            return Err(Error::SpoolLimit {
                required,
                available,
            });
        }
        let mut file = tempfile::tempfile_in(directory)?;
        let mut writer = BufWriter::new(&mut file);
        let mut reader = FrameReader::with_control(source, Some(control))?;
        control.reset(ordered.len() as u32);
        let mut indices = Vec::with_capacity(ordered.len());
        for reference in ordered {
            control.check()?;
            let render = Edit {
                pose: track.pose_at(reference.source_time_us, edit.pose),
                ..edit
            };
            let frame = reader.read(reference.index)?;
            let pixels = render_card(&frame, render)?;
            writer.write_all(pixels.as_raw())?;
            indices.push(reference.index);
            control.step();
        }
        writer.flush()?;
        drop(writer);
        control.check()?;
        Ok(Self {
            file,
            indices,
            size,
            bytes_per_frame,
        })
    }

    pub fn read(&mut self, index: u32) -> Result<RgbaImage, Error> {
        let location = self
            .indices
            .binary_search(&index)
            .map_err(|_| Error::AnimationTiming)?;
        self.file
            .seek(SeekFrom::Start(location as u64 * self.bytes_per_frame))?;
        let mut buffer = vec![0u8; self.bytes_per_frame as usize];
        self.file.read_exact(&mut buffer)?;
        RgbaImage::from_raw(self.size.width(), self.size.height(), buffer)
            .ok_or(Error::InvalidPixels)
    }
}
