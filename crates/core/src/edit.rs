use crate::{CropPose, Dimensions, Preset};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Border {
    pub enabled: bool,
    pub rgba: [u8; 4],
    pub thickness: u32,
}

impl Border {
    pub const MAX_THICKNESS: u32 = 5;

    pub fn effective(self, size: Dimensions) -> u32 {
        if self.enabled {
            self.thickness
                .min(Self::MAX_THICKNESS)
                .min((size.width().min(size.height()) - 1) / 2)
        } else {
            0
        }
    }
}

impl Default for Border {
    fn default() -> Self {
        Self {
            enabled: true,
            rgba: [255; 4],
            thickness: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Edit {
    pub pose: CropPose,
    pub preset: Preset,
    pub custom: Option<Dimensions>,
    pub border: Border,
    pub adjustments: Adjustments,
    pub resampling: Resampling,
}

impl Edit {
    pub fn dimensions(self) -> Dimensions {
        self.custom.unwrap_or_else(|| self.preset.dimensions())
    }

    pub fn is_valid(self) -> bool {
        self.pose.is_valid()
            && self.border.thickness <= Border::MAX_THICKNESS
            && self.adjustments == self.adjustments.bounded()
            && self
                .custom
                .is_none_or(|size| Dimensions::custom(size.width(), size.height()).is_some())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Adjustments {
    pub brightness: i16,
    pub contrast: i16,
    pub saturation: i16,
    pub sharpness: u16,
}

impl Adjustments {
    pub fn bounded(self) -> Self {
        Self {
            brightness: self.brightness.clamp(-100, 100),
            contrast: self.contrast.clamp(-100, 100),
            saturation: self.saturation.clamp(-100, 100),
            sharpness: self.sharpness.min(100),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum Resampling {
    #[default]
    Lanczos3,
    CatmullRom,
    Bilinear,
}

impl Resampling {
    pub const ALL: [Self; 3] = [Self::Lanczos3, Self::CatmullRom, Self::Bilinear];
}

#[derive(Default)]
pub struct History {
    undo: std::collections::VecDeque<Edit>,
    redo: Vec<Edit>,
}

impl History {
    const LIMIT: usize = 100;

    pub fn record(&mut self, before: Edit, after: Edit) {
        if before != after {
            self.push_undo(before);
            self.redo.clear();
        }
    }

    fn push_undo(&mut self, edit: Edit) {
        if self.undo.len() >= Self::LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(edit);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self, current: &mut Edit) {
        if let Some(previous) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(current, previous));
        }
    }

    pub fn redo(&mut self, current: &mut Edit) {
        if let Some(next) = self.redo.pop() {
            self.push_undo(std::mem::replace(current, next));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_edit_discards_redo_and_no_op_preserves_it() {
        let mut edit = Edit::default();
        let square = Edit {
            preset: Preset::Square,
            ..edit
        };
        let horizontal = Edit {
            preset: Preset::Horizontal,
            ..edit
        };
        let mut history = History::default();
        history.record(edit, square);
        edit = square;
        history.undo(&mut edit);
        assert_eq!(edit, Edit::default());
        history.record(edit, edit);
        history.redo(&mut edit);
        assert_eq!(edit, square);
        history.undo(&mut edit);
        history.record(edit, horizontal);
        edit = horizontal;
        history.redo(&mut edit);
        assert_eq!(edit, horizontal);
    }
}
