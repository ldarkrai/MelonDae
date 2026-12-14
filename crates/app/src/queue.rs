use std::{
    collections::HashSet,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use eframe::egui;

use crate::{
    i18n::Language,
    presets::{self, GifProfile, Profile},
    project::State,
};

const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Status {
    Pending,
    Running,
    Interrupted,
    Complete,
    Failed,
    Cancelled,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Self::Pending => "pending_job",
            Self::Running => "busy_export",
            Self::Interrupted => "interrupted",
            Self::Complete => "exported",
            Self::Failed => "failed_job",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct Task {
    pub id: u64,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub state: State,
    pub status: Status,
    pub suffix: bool,
    #[serde(default)]
    pub gif_profile: Option<GifProfile>,
}

impl Task {
    fn apply_profile(&mut self, profile: Profile) {
        match profile {
            Profile::Geometry(size) => self.state.edit.custom = Some(size),
            Profile::Gif(_) => {}
            Profile::Complete { edit, still, .. } => {
                let pose = self.state.edit.pose;
                self.state.edit = melondae_core::Edit { pose, ..edit };
                self.state.output = still;
            }
        }
        if let Some(gif) = profile.gif() {
            self.gif_profile = Some(gif);
        }
    }

    fn accepts(&self, profile: Profile) -> bool {
        profile.gif().is_none_or(|gif| {
            self.state.animation.as_ref().is_none_or(|animation| {
                !animation.gif || animation.frames.is_none() || animation.settings.fps == gif.fps
            })
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Choice {
    #[default]
    Current,
    BuiltIn(melondae_core::Preset),
    User(usize),
}

impl Choice {
    fn profile(self, library: &[presets::Preset]) -> Option<Profile> {
        match self {
            Self::Current => None,
            Self::BuiltIn(preset) => Some(Profile::Geometry(preset.dimensions())),
            Self::User(index) => library.get(index).map(|item| item.profile),
        }
    }

    fn label(self, lang: Language, library: &[presets::Preset]) -> &str {
        match self {
            Self::Current => lang.text("queue_current_settings"),
            Self::BuiltIn(preset) => lang.text(match preset {
                melondae_core::Preset::Vertical => "vertical",
                melondae_core::Preset::Horizontal => "horizontal",
                melondae_core::Preset::Square => "square",
            }),
            Self::User(index) => library
                .get(index)
                .map_or(lang.text("queue_current_settings"), |item| &item.name),
        }
    }
}

pub struct Queue {
    file: Option<PathBuf>,
    pub directory: Option<PathBuf>,
    entries: Vec<Task>,
    running: bool,
    visible: bool,
    suffix: bool,
    error: Option<String>,
    read_only: bool,
    selected: HashSet<u64>,
    choice: Choice,
    preview: Option<(u64, egui::TextureHandle)>,
    preview_pending: Option<u64>,
}

impl Queue {
    pub fn load(data: Option<&Path>) -> Self {
        let mut queue = Self {
            file: data.map(|path| path.join("queue.json")),
            directory: None,
            entries: Vec::new(),
            running: false,
            visible: false,
            suffix: true,
            error: None,
            read_only: false,
            selected: HashSet::new(),
            choice: Choice::Current,
            preview: None,
            preview_pending: None,
        };
        if let Some(path) = &queue.file
            && path.is_file()
        {
            let result = (|| -> Result<Vec<Task>, Box<dyn std::error::Error>> {
                let mut bytes = Vec::new();
                File::open(path)?
                    .take(MAX_FILE_BYTES + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_FILE_BYTES {
                    return Err("queue exceeds 32 MiB".into());
                }
                Ok(serde_json::from_slice(&bytes)?)
            })();
            match result {
                Ok(entries) => {
                    queue.entries = entries;
                    for item in &mut queue.entries {
                        if item.status == Status::Running {
                            item.status = Status::Interrupted;
                        }
                    }
                }
                Err(error) => {
                    queue.read_only = true;
                    queue.error = Some(error.to_string());
                }
            }
        }
        queue
    }

    pub fn open(&mut self) {
        self.visible = true;
    }

    pub fn add(&mut self, source: PathBuf, state: State) -> bool {
        let Some(dir) = self.directory.clone() else {
            return false;
        };
        if !dir.is_absolute() || self.entries.len() >= 128 || self.error.is_some() {
            return false;
        }
        let name = source
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("melon");
        let destination = dir.join(format!("{name}-card"));
        let next = self.entries.iter().map(|task| task.id).max().unwrap_or(0);
        let Some(id) = next.checked_add(1) else {
            return false;
        };
        self.entries.push(Task {
            id,
            source,
            destination,
            state,
            status: Status::Pending,
            suffix: self.suffix,
            gif_profile: None,
        });
        self.visible = true;
        self.persist();
        if self.error.is_some() {
            self.entries.pop();
            false
        } else {
            true
        }
    }

    pub fn next(&mut self) -> Option<Task> {
        if !self.running || self.error.is_some() {
            return None;
        }
        let Some(task) = self
            .entries
            .iter_mut()
            .find(|task| task.status == Status::Pending)
        else {
            self.running = false;
            return None;
        };
        task.status = Status::Running;
        let id = task.id;
        self.persist();
        let task = self.entries.iter_mut().find(|task| task.id == id)?;
        if self.error.is_some() {
            task.status = Status::Pending;
            self.running = false;
            return None;
        }
        Some(task.clone())
    }

    pub fn finish(&mut self, id: u64, status: Status) {
        if let Some(task) = self.entries.iter_mut().find(|task| task.id == id) {
            task.status = status;
        }
        self.persist();
    }

    fn apply_to_selection(&mut self, profile: Profile) {
        let applies =
            |task: &Task| task.status == Status::Pending && self.selected.contains(&task.id);
        if self
            .entries
            .iter()
            .filter(|task| applies(task))
            .any(|task| !task.accepts(profile))
        {
            return;
        }
        let mut previous = Vec::new();
        for task in self.entries.iter_mut().filter(|task| applies(task)) {
            previous.push((
                task.id,
                task.state.edit,
                task.state.output,
                task.gif_profile,
            ));
            task.apply_profile(profile);
        }
        self.persist();
        if self.error.is_some() {
            for (id, edit, output, gif) in previous {
                if let Some(task) = self.entries.iter_mut().find(|task| task.id == id) {
                    task.state.edit = edit;
                    task.state.output = output;
                    task.gif_profile = gif;
                }
            }
        } else {
            self.choice = Choice::Current;
        }
        self.preview = None;
        self.preview_pending = None;
    }

    pub fn complete_preview(&mut self, ctx: &egui::Context, id: u64, pixels: &image::RgbaImage) {
        if self.preview_pending.take() == Some(id) {
            self.preview = Some((
                id,
                ctx.load_texture(
                    "queue-preview",
                    crate::app::egui_image(pixels),
                    egui::TextureOptions::LINEAR,
                ),
            ));
        }
    }

    pub fn preview_failed(&mut self) {
        self.preview_pending = None;
    }

    fn persist(&mut self) {
        if self.read_only {
            return;
        }
        self.error = self.file.as_ref().and_then(|path| {
            melondae_storage::save_json(path, &self.entries, MAX_FILE_BYTES)
                .err()
                .map(|error| error.to_string())
        });
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        lang: Language,
        presets: &[presets::Preset],
        allowed: Controls,
    ) -> Command {
        if !self.visible {
            return Command::None;
        }
        let mut visible = self.visible;
        let mut command = Command::None;
        let height = ctx.content_rect().height();
        egui::Window::new(lang.text("queue"))
            .id(egui::Id::new("queue"))
            .open(&mut visible)
            .default_width(500.0)
            .max_height((height - 50.0).max(150.0))
            .vscroll(true)
            .show(ctx, |ui| {
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, lang.text("queue_error"))
                        .on_hover_text(error);
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button(lang.text("queue_folder")).clicked() {
                        command = Command::ChooseDirectory;
                    }
                    if let Some(dir) = &self.directory {
                        ui.label(dir.display().to_string());
                    }
                });
                ui.checkbox(&mut self.suffix, lang.text("queue_suffix"));
                ui.horizontal_wrapped(|ui| {
                    let ready = self.directory.is_some() && self.error.is_none();
                    if ui
                        .add_enabled(
                            ready && allowed.add,
                            egui::Button::new(lang.text("queue_current")),
                        )
                        .clicked()
                    {
                        command = Command::AddCurrent;
                    }
                    if ui
                        .add_enabled(
                            ready && allowed.batch,
                            egui::Button::new(lang.text("queue_batch")),
                        )
                        .clicked()
                    {
                        command = Command::AddPending;
                    }
                    if ui
                        .button(lang.text(if self.running { "pause" } else { "queue_start" }))
                        .clicked()
                    {
                        self.running = !self.running;
                    }
                });
                let old_choice = self.choice;
                egui::ComboBox::from_id_salt("queue-preset")
                    .selected_text(self.choice.label(lang, presets))
                    .show_ui(ui, |ui| {
                        let choices = std::iter::once(Choice::Current)
                            .chain(melondae_core::Preset::ALL.into_iter().map(Choice::BuiltIn))
                            .chain((0..presets.len()).map(Choice::User));
                        for choice in choices {
                            ui.selectable_value(
                                &mut self.choice,
                                choice,
                                choice.label(lang, presets),
                            );
                        }
                    });
                if old_choice != self.choice {
                    self.preview = None;
                    self.preview_pending = None;
                }
                let profile = self.choice.profile(presets);
                if let Some(profile) = profile {
                    let mut selected = self
                        .entries
                        .iter()
                        .filter(|task| {
                            task.status == Status::Pending && self.selected.contains(&task.id)
                        })
                        .peekable();
                    let has_selection = selected.peek().is_some();
                    let compatible = selected.all(|task| task.accepts(profile));
                    if ui
                        .add_enabled(
                            has_selection && compatible && self.error.is_none(),
                            egui::Button::new(lang.text("queue_apply_preset")),
                        )
                        .clicked()
                    {
                        self.apply_to_selection(profile);
                    }
                    if has_selection && !compatible {
                        ui.weak(lang.text("preset_frame_list"));
                    }
                }
                let mut change = None;
                egui::ScrollArea::vertical()
                    .max_height((height - 280.0).clamp(72.0, 265.0))
                    .show(ui, |ui| {
                        for (index, task) in self.entries.iter().enumerate() {
                            ui.horizontal_wrapped(|ui| {
                                let mut selected = self.selected.contains(&task.id);
                                if ui
                                    .add_enabled(
                                        task.status == Status::Pending,
                                        egui::Checkbox::without_text(&mut selected),
                                    )
                                    .on_hover_text(lang.text("queue_select"))
                                    .changed()
                                {
                                    if selected {
                                        self.selected.insert(task.id);
                                    } else {
                                        self.selected.remove(&task.id);
                                    }
                                }
                                ui.label(
                                    task.source
                                        .file_name()
                                        .unwrap_or(task.source.as_os_str())
                                        .to_string_lossy(),
                                );
                                ui.label(lang.text(task.status.key()));
                                let size = task.state.edit.dimensions();
                                ui.label(format!("{}×{}", size.width(), size.height()));
                                if ui
                                    .add_enabled(
                                        allowed.preview
                                            && profile.is_none_or(|preset| task.accepts(preset)),
                                        egui::Button::new(lang.text("queue_preview")),
                                    )
                                    .clicked()
                                {
                                    let mut snapshot = task.clone();
                                    if let Some(profile) = profile {
                                        snapshot.apply_profile(profile);
                                    }
                                    self.preview_pending = Some(snapshot.id);
                                    self.preview = None;
                                    command = Command::Preview(Box::new(snapshot));
                                }
                                if matches!(
                                    task.status,
                                    Status::Failed | Status::Cancelled | Status::Interrupted
                                ) && ui.small_button(lang.text("retry")).clicked()
                                {
                                    change = Some((index, Action::Retry));
                                }
                                if task.status == Status::Pending
                                    && index > 0
                                    && ui.small_button("↑").clicked()
                                {
                                    change = Some((index, Action::Move));
                                }
                                if task.status != Status::Running
                                    && ui.small_button(lang.text("remove")).clicked()
                                {
                                    change = Some((index, Action::Remove));
                                }
                            });
                        }
                    });
                if let Some((at, action)) = change {
                    match action {
                        Action::Retry => self.entries[at].status = Status::Pending,
                        Action::Move => self.entries.swap(at, at - 1),
                        Action::Remove => {
                            let task = self.entries.remove(at);
                            self.selected.remove(&task.id);
                            if self.preview.as_ref().is_some_and(|(id, _)| *id == task.id) {
                                self.preview = None;
                            }
                        }
                    }
                    self.persist();
                }
                if let Some((id, texture)) = &self.preview
                    && let Some(task) = self.entries.iter().find(|task| task.id == *id)
                {
                    ui.separator();
                    ui.label(
                        task.source
                            .file_name()
                            .unwrap_or(task.source.as_os_str())
                            .to_string_lossy(),
                    );
                    let cap = (height - 305.0).clamp(56.0, 160.0);
                    ui.add(
                        egui::Image::from_texture(egui::load::SizedTexture::from_handle(texture))
                            .max_size(egui::Vec2::splat(cap)),
                    );
                }
            });
        self.visible = visible;
        command
    }
}

enum Action {
    Retry,
    Move,
    Remove,
}

pub enum Command {
    None,
    ChooseDirectory,
    AddCurrent,
    AddPending,
    Preview(Box<Task>),
}

pub struct Controls {
    pub add: bool,
    pub batch: bool,
    pub preview: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use melondae_core::{Edit, Preset};
    use melondae_media::{ExportControl, StillOptions};

    #[test]
    fn queue_persists_interruption_and_exports_on_both_sides_of_corruption() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().canonicalize().unwrap();
        let first = directory.join("primera.ñ.png");
        let broken = directory.join("ilegible.png");
        let last = directory.join("tercera.png");
        let source = image::RgbaImage::from_pixel(7, 9, image::Rgba([28, 82, 121, 255]));
        source.save(&first).unwrap();
        source.save(&last).unwrap();
        std::fs::write(&broken, b"invalid image").unwrap();
        let original = std::fs::read(&first).unwrap();

        let mut shared = State {
            edit: Edit::default(),
            output: StillOptions::default(),
            source_size: [0, 0],
            animation: None,
        };
        let mut queue = Queue::load(Some(&directory));
        queue.directory = Some(directory.clone());
        assert!(queue.add(first.clone(), shared.clone()));
        assert!(queue.add(broken, shared.clone()));
        shared.edit.pose = melondae_core::CropPose {
            zoom: 2.0,
            ..shared.edit.pose
        };
        assert!(queue.add(last, shared.clone()));
        let square = Profile::Geometry(Preset::Square.dimensions());
        queue.selected.insert(3);
        let mut trial = queue.entries[2].clone();
        trial.apply_profile(square);
        let thumbnail = crate::jobs::preview_queued(&trial).unwrap();
        assert_eq!(thumbnail.dimensions(), (160, 160));
        assert_eq!(thumbnail.get_pixel(80, 80).0, [28, 82, 121, 255]);
        assert_ne!(
            queue.entries[2].state.edit.dimensions(),
            Preset::Square.dimensions()
        );
        queue.apply_to_selection(square);
        assert_eq!(queue.entries[2].state.edit.pose, shared.edit.pose);
        assert_eq!(
            queue.entries[2].state.edit.dimensions(),
            Preset::Square.dimensions()
        );
        assert_eq!(
            queue.entries[0].state.edit.dimensions(),
            Preset::Vertical.dimensions()
        );

        queue.running = true;
        assert_eq!(queue.next().unwrap().id, 1);
        drop(queue);
        let mut queue = Queue::load(Some(&directory));
        assert!(queue.entries[0].status == Status::Interrupted);
        assert!(queue.next().is_none());
        queue.entries[0].status = Status::Pending;
        queue.running = true;

        let control = ExportControl::default();
        let mut outputs = Vec::new();
        while let Some(task) = queue.next() {
            match crate::jobs::run_queued(&task, &control, 640) {
                Ok((path, bytes)) => {
                    assert_eq!(std::fs::metadata(&path).unwrap().len(), bytes);
                    let decoded = image::open(&path).unwrap();
                    let dimensions = task.state.edit.dimensions();
                    assert_eq!(
                        (decoded.width(), decoded.height()),
                        (dimensions.width(), dimensions.height())
                    );
                    outputs.push(path);
                    queue.finish(task.id, Status::Complete);
                }
                Err(_) => queue.finish(task.id, Status::Failed),
            }
        }
        let restored = Queue::load(Some(&directory));
        assert!(restored.entries[0].status == Status::Complete);
        assert!(restored.entries[1].status == Status::Failed);
        assert!(restored.entries[2].status == Status::Complete);
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].file_stem().unwrap(), "primera.ñ-card");
        assert_eq!(std::fs::read(&first).unwrap(), original);
    }
}
