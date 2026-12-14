use std::collections::VecDeque;

use eframe::egui::{self, Key};
use melondae_core::{CropPose, CropTrack, OutputFrame, frame_at};

use crate::{i18n::Language, playback::Playback};

#[derive(Default)]
pub struct Advanced {
    pub frames: Option<FrameList>,
    pub saved_frames: u64,
    revision: u64,
    selected_key: Option<u64>,
    pending_crop: Option<CropTrack>,
    undo: VecDeque<CropTrack>,
    redo: Vec<CropTrack>,
}

impl Advanced {
    pub fn restore_frames(&mut self, frames: Option<Vec<OutputFrame>>) {
        self.frames = frames.map(|frames| FrameList {
            frames,
            ..FrameList::default()
        });
        self.saved_frames = 0;
    }

    pub fn frame_revision(&self) -> u64 {
        self.frames.as_ref().map_or(0, |list| list.revision)
    }

    pub fn set_pose(&mut self, track: &mut CropTrack, time: u64, pose: CropPose) {
        if track.keys().len() >= 512 && track.position(time).is_err() {
            return;
        }
        if self.pending_crop.is_none() {
            self.pending_crop = Some(track.clone());
        }
        track.set(time, pose);
    }

    pub fn finish_pose(&mut self, track: &CropTrack) {
        if let Some(before) = self.pending_crop.take() {
            self.record_track(before, track);
        }
    }

    fn record_track(&mut self, before: CropTrack, track: &CropTrack) {
        if before == *track {
            return;
        }
        if self.undo.len() >= 100 {
            self.undo.pop_front();
        }
        self.undo.push_back(before);
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self, track: &mut CropTrack) {
        if let Some(previous) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(track, previous));
        }
    }

    pub fn redo(&mut self, track: &mut CropTrack) {
        if let Some(next) = self.redo.pop() {
            self.undo.push_back(std::mem::replace(track, next));
        }
    }
}

pub fn controls(
    ui: &mut egui::Ui,
    lang: Language,
    player: &mut Playback,
    fixed: CropPose,
    allow_index: bool,
) -> bool {
    ui.collapsing(lang.text("keyframes"), |ui| {
        keyframes(ui, lang, player, fixed)
    });
    ui.collapsing(lang.text("edit_frames"), |ui| {
        frame_list(ui, lang, player, allow_index)
    })
    .body_returned
    .unwrap_or(false)
}

fn keyframes(ui: &mut egui::Ui, lang: Language, player: &mut Playback, fixed: CropPose) {
    let time = player.timestamp();
    let before = player.crop.clone();
    let mut jump = None;
    ui.checkbox(&mut player.crop.enabled, lang.text("animated_crop"));
    ui.horizontal_wrapped(|ui| {
        if ui.button(lang.text("add_key")).clicked() && player.crop.keys().len() < 512 {
            player.crop.set(time, player.crop.pose_at(time, fixed));
            player.advanced.selected_key = Some(time);
        }
        if let Some(selected) = player.advanced.selected_key {
            if ui.button(lang.text("remove")).clicked() {
                player.crop.remove(selected);
                player.advanced.selected_key = None;
            }
            if ui.button(lang.text("move_key")).clicked() && player.crop.move_key(selected, time) {
                player.advanced.selected_key = Some(time);
            }
        }
        if ui
            .button("◀")
            .on_hover_text(lang.text("previous_key"))
            .clicked()
        {
            jump = player
                .crop
                .keys()
                .iter()
                .rev()
                .find(|key| key.source_time_us < time)
                .map(|key| key.source_time_us);
        }
        if ui
            .button("▶")
            .on_hover_text(lang.text("next_key"))
            .clicked()
        {
            jump = player
                .crop
                .keys()
                .iter()
                .find(|key| key.source_time_us > time)
                .map(|key| key.source_time_us);
        }
    });
    egui::ScrollArea::horizontal().show(ui, |ui| {
        ui.horizontal(|ui| {
            for key in player.crop.keys() {
                if ui
                    .selectable_label(
                        player.advanced.selected_key == Some(key.source_time_us),
                        format!("◆ {:.3}", key.source_time_us as f64 / 1e6),
                    )
                    .clicked()
                {
                    jump = Some(key.source_time_us);
                }
            }
        })
    });
    if let Some(timestamp) = jump {
        player.pause();
        player.advanced.selected_key = Some(timestamp);
        player.frame = frame_at(&player.source.frames, timestamp);
    }
    player.advanced.record_track(before, &player.crop);
}

fn frame_list(ui: &mut egui::Ui, lang: Language, player: &mut Playback, allow_index: bool) -> bool {
    if player.source.video().is_some() && !player.source.video_is_precise() {
        return ui
            .add_enabled(allow_index, egui::Button::new(lang.text("index_video")))
            .clicked();
    }
    if player.advanced.frames.is_none() {
        if ui.button(lang.text("create_frame_list")).clicked()
            && let Some(frames) = player.base_plan().filter(|frames| !frames.is_empty())
        {
            player.pause();
            player.advanced.frames = Some(FrameList {
                frames,
                ..FrameList::default()
            });
        }
        return false;
    }
    ui.label(lang.text("frames_locked"));
    if ui.button(lang.text("reset_frame_list")).clicked() {
        player.pause();
        player.advanced.frames = None;
        player.summarize();
        return false;
    }

    let Some(list) = &mut player.advanced.frames else {
        return false;
    };
    let mut select = false;
    let mut action = None;
    let mut undo = false;
    let mut redo = false;
    ui.horizontal_wrapped(|ui| {
        let selection = ui
            .add(egui::Slider::new(&mut list.cursor, 0..=list.frames.len() - 1).show_value(false))
            .on_hover_text(lang.text("frame_list_keys"));
        select = selection.changed();
        ui.label(format!("{} / {}", list.cursor + 1, list.frames.len()));
        let (alt_left, alt_right, delete) = ui.input(|i| {
            (
                selection.has_focus() && i.modifiers.alt && i.key_pressed(Key::ArrowLeft),
                selection.has_focus() && i.modifiers.alt && i.key_pressed(Key::ArrowRight),
                selection.has_focus() && i.key_pressed(Key::Delete),
            )
        });
        let left = ui
            .button("←")
            .on_hover_text(lang.text("move_previous"))
            .clicked()
            || alt_left;
        let right = ui
            .button("→")
            .on_hover_text(lang.text("move_next"))
            .clicked()
            || alt_right;
        let remove = ui
            .add_enabled(
                list.frames.len() > 1,
                egui::Button::new(lang.text("remove")),
            )
            .clicked()
            || delete;
        if left && list.cursor > 0 {
            action = Some(ListEdit::Swap(list.cursor, list.cursor - 1));
        }
        if right && list.cursor + 1 < list.frames.len() {
            action = Some(ListEdit::Swap(list.cursor, list.cursor + 1));
        }
        if remove && list.frames.len() > 1 {
            action = Some(ListEdit::Remove(list.cursor, list.frames[list.cursor]));
        }
        undo = ui
            .add_enabled(!list.undo.is_empty(), egui::Button::new(lang.text("undo")))
            .clicked();
        redo = ui
            .add_enabled(!list.redo.is_empty(), egui::Button::new(lang.text("redo")))
            .clicked();
    });
    if let Some(action) = action {
        player.advanced.revision += 1;
        list.apply(action, player.advanced.revision);
    }
    if undo {
        list.undo();
    }
    if redo {
        list.redo();
    }
    if select || action.is_some() || undo || redo {
        player.frame = list.frames[list.cursor].source.index as usize;
        player.pause();
        player.summarize();
    }
    false
}

#[derive(Default)]
pub struct FrameList {
    pub frames: Vec<OutputFrame>,
    cursor: usize,
    revision: u64,
    undo: VecDeque<(ListEdit, u64, u64)>,
    redo: Vec<(ListEdit, u64, u64)>,
}

#[derive(Clone, Copy)]
enum ListEdit {
    Swap(usize, usize),
    Remove(usize, OutputFrame),
}

impl FrameList {
    fn perform(&mut self, action: ListEdit, forward: bool) {
        match action {
            ListEdit::Swap(from, to) => {
                self.frames.swap(from, to);
                self.cursor = if forward { to } else { from };
            }
            ListEdit::Remove(at, frame) => {
                if forward {
                    self.frames.remove(at);
                } else {
                    self.frames.insert(at, frame);
                }
                self.cursor = at.min(self.frames.len() - 1);
            }
        }
    }

    fn apply(&mut self, action: ListEdit, revision: u64) {
        if self.undo.len() >= 100 {
            self.undo.pop_front();
        }
        self.undo.push_back((action, self.revision, revision));
        self.redo.clear();
        self.perform(action, true);
        self.revision = revision;
    }

    fn undo(&mut self) {
        if let Some((action, before, after)) = self.undo.pop_back() {
            self.perform(action, false);
            self.revision = before;
            self.redo.push((action, before, after));
        }
    }

    fn redo(&mut self) {
        if let Some((action, before, after)) = self.redo.pop() {
            self.perform(action, true);
            self.revision = after;
            self.undo.push_back((action, before, after));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melondae_core::{FrameRef, Motion};

    #[test]
    fn frame_removal_and_reordering_are_reversible_before_motion() {
        let mut list = FrameList {
            frames: (0..4)
                .map(|index| OutputFrame {
                    source: FrameRef {
                        index,
                        source_time_us: u64::from(index) * 50_000,
                        duration_us: 50_000,
                    },
                    duration_us: 50_000 + u64::from(index) * 10_000,
                })
                .collect(),
            ..FrameList::default()
        };
        let baseline = list.frames.clone();
        list.apply(ListEdit::Remove(1, baseline[1]), 1);
        list.apply(ListEdit::Swap(2, 0), 2);
        assert_eq!(list.frames, [baseline[3], baseline[2], baseline[0]]);
        let result = Motion {
            reverse: true,
            boomerang: false,
            speed_percent: 100,
        }
        .apply(list.frames.clone())
        .unwrap();
        assert_eq!(result, [baseline[0], baseline[2], baseline[3]]);
        list.undo();
        list.undo();
        assert_eq!(list.frames, baseline);
        assert_eq!(list.revision, 0);
        list.redo();
        assert_eq!(list.frames, [baseline[0], baseline[2], baseline[3]]);
    }
}
