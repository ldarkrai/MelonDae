use crate::playback::Playback;
use crate::presets;
use crate::project::{self, State as ProjectState};
use crate::quality;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError},
    },
    time::{Duration, Instant},
};

use crate::canvas::Canvas;
use crate::i18n::Language;
use crate::jobs::{
    self, AnimatedPreview, Failure, GifJob, Input, Job, Loaded, ProjectLink, ProjectOpen,
    ProjectSave, ProjectTarget, Reply,
};
use crate::theme::Theme;
use eframe::egui::{self, ColorImage, Key, TextureHandle, TextureOptions};
use melondae_core::{
    APP_NAME, Adjustments, Border, CropPose, Dimensions, Edit, History, Preset, Resampling,
};
use melondae_media::{
    CardPreview, Error, ExportControl, GifCandidate, GifDelivery, GifReport, StillFormat,
    StillImage, StillOptions,
};

#[derive(Default, serde::Deserialize, serde::Serialize)]
#[serde(default)]
struct Preferences {
    language: Language,
    theme: Theme,
    preset: Preset,
    custom: Option<(u32, u32)>,
    named_sizes: Vec<quality::NamedSize>,
    profiles: Vec<presets::Preset>,
    border: Border,
    adjustments: Adjustments,
    resampling: Resampling,
    export: StillOptions,
    directory: Option<PathBuf>,
    light: Option<bool>,
    scale_percent: Option<u16>,
}

pub(crate) struct Document {
    pub(crate) source: Arc<StillImage>,
    path: Option<PathBuf>,
    project_path: Option<PathBuf>,
    checkpoint_output: StillOptions,
    needs_save: bool,
    pub(crate) texture: TextureHandle,
    pub(crate) result: Option<TextureHandle>,
    pre_border: Option<image::RgbaImage>,
    pub(crate) colors: Vec<[u8; 3]>,
    pub(crate) recent_colors: VecDeque<[u8; 4]>,
    rendered: Option<Edit>,
    rendered_frame: usize,
    animation: Option<Playback>,
    pub(crate) edit: Edit,
    checkpoint: Edit,
    pub(crate) history: History,
}

impl Document {
    fn changed(&self) -> bool {
        self.needs_save
            || self.edit != self.checkpoint
            || self.animation.as_ref().is_some_and(|p| {
                p.settings != p.checkpoint
                    || p.crop != p.crop_checkpoint
                    || (p.budget, p.export_gif, p.raw_frame) != p.output_checkpoint
                    || p.advanced.frame_revision() != p.advanced.saved_frames
            })
    }

    pub(crate) fn current_pre_border(&self) -> Option<&image::RgbaImage> {
        let rendered = self.rendered?;
        let current = self.render_edit();
        (self.frame_number() == self.rendered_frame
            && Edit {
                border: current.border,
                ..rendered
            } == current)
            .then_some(self.pre_border.as_ref())
            .flatten()
    }

    pub(crate) fn select_color(&mut self, rgba: [u8; 4]) {
        let before = self.edit;
        self.edit.border.enabled = true;
        self.edit.border.thickness = self.edit.border.thickness.max(1);
        self.edit.border.rgba = rgba;
        self.history.record(before, self.edit);
        self.remember_color(rgba);
    }

    fn remember_color(&mut self, rgba: [u8; 4]) {
        self.recent_colors.retain(|color| *color != rgba);
        self.recent_colors.push_front(rgba);
        self.recent_colors.truncate(8);
    }

    fn frame_number(&self) -> usize {
        self.animation.as_ref().map_or(0, |p| p.frame)
    }

    fn render_edit(&self) -> Edit {
        let Some(player) = &self.animation else {
            return self.edit;
        };
        Edit {
            pose: player.crop.pose_at(player.timestamp(), self.edit.pose),
            ..self.edit
        }
    }

    pub(crate) fn track_active(&self) -> bool {
        self.animation
            .as_ref()
            .is_some_and(|player| player.crop.enabled)
    }

    fn has_undo(&self) -> bool {
        self.history.can_undo()
            || self
                .animation
                .as_ref()
                .is_some_and(|player| player.advanced.can_undo())
    }

    fn has_redo(&self) -> bool {
        self.history.can_redo()
            || self
                .animation
                .as_ref()
                .is_some_and(|player| player.advanced.can_redo())
    }

    fn undo(&mut self) {
        if let Some(player) = &mut self.animation
            && player.advanced.can_undo()
        {
            player.advanced.undo(&mut player.crop);
        } else {
            self.history.undo(&mut self.edit);
        }
    }

    fn redo(&mut self) {
        if let Some(player) = &mut self.animation
            && player.advanced.can_redo()
        {
            player.advanced.redo(&mut player.crop);
        } else {
            self.history.redo(&mut self.edit);
        }
    }

    fn install_preview(&mut self, ctx: &egui::Context, preview: CardPreview) {
        let image = egui_image(&preview.result);
        self.pre_border = Some(preview.pre_border);
        self.colors = preview.colors;
        if let Some(texture) = &mut self.result {
            texture.set(image, TextureOptions::LINEAR);
        } else {
            self.result = Some(ctx.load_texture("Result", image, TextureOptions::LINEAR));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Open,
    Preview,
    Export,
    Save,
    Download,
    Share,
}

enum PendingOpen {
    Local(Input),
    Url(String),
}

#[derive(Debug, PartialEq, Eq)]
enum Shortcut {
    Open,
    Paste,
    Undo,
    Redo,
    Export,
    Save { as_new: bool },
}

fn editor_shortcut(events: &[egui::Event]) -> Option<Shortcut> {
    events.iter().find_map(|event| match event {
        egui::Event::Paste(_) => Some(Shortcut::Paste),
        egui::Event::Key {
            key,
            modifiers,
            pressed: true,
            repeat: false,
            ..
        } if modifiers.command && !modifiers.alt => match (key, modifiers.shift) {
            (Key::O, false) => Some(Shortcut::Open),
            (Key::V, false) => Some(Shortcut::Paste),
            (Key::Z, false) => Some(Shortcut::Undo),
            (Key::Y, false) | (Key::Z, true) => Some(Shortcut::Redo),
            (Key::E, false) => Some(Shortcut::Export),
            (Key::S, shift) => Some(Shortcut::Save { as_new: shift }),
            _ => None,
        },
        _ => None,
    })
}

struct Exported {
    path: PathBuf,
    bytes: u64,
    project: Option<PathBuf>,
}

pub(crate) struct Editor {
    worker: Option<(SyncSender<Job>, Receiver<Reply>)>,
    busy: Option<Busy>,
    preferences: Preferences,
    preferences_path: Option<PathBuf>,
    preferences_at: Option<Instant>,
    light_mode: Arc<AtomicBool>,
    data_dir: Option<PathBuf>,
    library: crate::library::LibraryWindow,
    sharing: crate::sharing::Panel,
    queue: crate::queue::Queue,
    recovery_path: Option<PathBuf>,
    offer_recovery: bool,
    relink: Option<Box<ProjectLink>>,
    last_autosave: Instant,
    autosaved: Option<ProjectState>,
    document: Option<Document>,
    canvas: Canvas,
    quality: quality::Controls,
    preset_manager: presets::Manager,
    pending: VecDeque<PathBuf>,
    replacement: Option<PendingOpen>,
    url_form: bool,
    url: String,
    status: Option<(&'static str, String)>,
    settings_error: bool,
    about: bool,
    exported: Option<Exported>,
    export_control: Option<ExportControl>,
    gif_details: Option<GifReport>,
    candidate: Option<(PathBuf, GifCandidate)>,
    closing: bool,
    preview_at: Instant,
    inspector_before: Option<Edit>,
}

impl Editor {
    pub(crate) fn new(ctx: &egui::Context) -> Self {
        let mut editor = Self::with_settings(ctx, melondae_storage::settings_file().ok());
        editor.add_files(std::env::args_os().skip(1).map(PathBuf::from).collect());
        editor
    }

    fn with_settings(ctx: &egui::Context, path: Option<PathBuf>) -> Self {
        let mut settings_error = path.is_none();
        let data_dir = path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let recovery_path = data_dir.as_ref().map(|dir| dir.join("recovery.melondae"));
        let queue = crate::queue::Queue::load(data_dir.as_deref());
        let offer_recovery = recovery_path.as_ref().is_some_and(|path| path.is_file());
        let mut preferences: Preferences = path
            .as_ref()
            .and_then(|path| match melondae_storage::load_settings(path) {
                Ok(settings) => settings,
                Err(_) => {
                    settings_error = true;
                    None
                }
            })
            .unwrap_or_default();
        preferences.named_sizes.retain(quality::NamedSize::valid);
        preferences.named_sizes.truncate(64);
        preferences.profiles.retain(presets::Preset::valid);
        preferences.profiles.truncate(presets::LIMIT);
        preferences.adjustments = preferences.adjustments.bounded();
        preferences.border.thickness = preferences.border.thickness.min(Border::MAX_THICKNESS);
        preferences.scale_percent = preferences
            .scale_percent
            .filter(|value| [100, 125, 150].contains(value));
        ctx.set_zoom_factor(f32::from(preferences.scale_percent.unwrap_or(100)) / 100.0);
        preferences.theme.apply(ctx);
        let light_mode = Arc::new(AtomicBool::new(
            preferences
                .light
                .unwrap_or_else(crate::resources::light_by_default),
        ));
        let worker = jobs::spawn(ctx.clone(), light_mode.clone()).ok();
        let status = worker.is_none().then(|| ("worker_error", String::new()));
        Self {
            worker,
            status,
            settings_error,
            about: false,
            preferences,
            preferences_path: path,
            preferences_at: None,
            light_mode,
            data_dir,
            library: crate::library::LibraryWindow::default(),
            sharing: crate::sharing::Panel::default(),
            queue,
            recovery_path,
            offer_recovery,
            relink: None,
            last_autosave: Instant::now(),
            autosaved: None,
            document: None,
            busy: None,
            canvas: Canvas::new(),
            quality: quality::Controls::default(),
            preset_manager: presets::Manager::default(),
            pending: VecDeque::new(),
            replacement: None,
            url_form: false,
            url: String::new(),
            exported: None,
            export_control: None,
            gif_details: None,
            candidate: None,
            closing: false,
            preview_at: Instant::now(),
            inspector_before: None,
        }
    }

    fn send(&mut self, job: Job, busy: Busy) {
        if self
            .worker
            .as_ref()
            .is_some_and(|(sender, _)| sender.try_send(job).is_ok())
        {
            self.busy = Some(busy);
            self.status = None;
        } else {
            self.status = Some(("worker_error", String::new()));
        }
    }

    fn change_image(&mut self, input: Input) {
        self.change_source(PendingOpen::Local(input));
    }

    fn change_source(&mut self, input: PendingOpen) {
        if self.document_dirty() {
            self.replacement = Some(input);
        } else {
            self.open_source(input);
        }
    }

    fn open_source(&mut self, input: PendingOpen) {
        match input {
            PendingOpen::Local(input) => self.send(Job::Open(input), Busy::Open),
            PendingOpen::Url(url) => {
                if let Some(data) = &self.data_dir {
                    let control = ExportControl::default();
                    let job = Job::Download(url, data.join("sources"), control.clone());
                    self.export_control = Some(control);
                    self.send(job, Busy::Download);
                } else {
                    self.status = Some(("settings_error", String::new()));
                }
            }
        }
    }

    fn add_files(&mut self, mut paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let single = paths.len() == 1;
        if self.busy.is_none() && self.replacement.is_none() && (single || self.document.is_none())
        {
            let first = paths.remove(0);
            self.change_image(Input::File(first));
        }
        self.pending.extend(paths);
    }

    fn import_dropped(&mut self, ctx: &egui::Context) {
        self.add_files(ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        }));
    }

    fn read_reply(&mut self, ctx: &egui::Context) {
        let Some((_, receiver)) = &self.worker else {
            return;
        };
        let reply = match receiver.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.busy = None;
                self.worker = None;
                self.status = Some(("worker_error", String::new()));
                return;
            }
        };
        if matches!(
            self.busy.take(),
            Some(Busy::Export | Busy::Download | Busy::Share)
        ) {
            self.export_control = None;
        }
        match reply {
            Reply::Cancelled => {}
            Reply::ImportedPreset(Ok(preset)) => {
                if self
                    .preset_manager
                    .import(&mut self.preferences.profiles, preset)
                {
                    self.mark_preferences();
                } else {
                    self.status = Some(("preset_duplicate", String::new()));
                }
            }
            Reply::ExportedPreset(Ok(())) => self.status = Some(("preset_written", String::new())),
            Reply::ImportedPreset(Err(error)) | Reply::ExportedPreset(Err(error)) => {
                self.status = Some(("preset_io", error.to_string()));
            }
            Reply::LibraryItem(item) => self
                .library
                .set_item(self.data_dir.as_deref(), item.map(|item| *item)),
            Reply::LibraryExport(Ok(())) => self.status = Some(("library_exported", String::new())),
            Reply::LibraryExport(Err(error)) => {
                self.status = Some(("library_error", error.to_string()))
            }
            Reply::LibraryBackup(result) => match result {
                Ok(()) => self.status = Some(("library_backed_up", String::new())),
                Err(error) => self.status = Some(("library_error", error.to_string())),
            },
            Reply::LibraryCopied(item, result) => self.library.copied(*item, result),
            Reply::LibraryThumb(id, result) => self.library.receive_thumbnail(ctx, id, result),
            Reply::Share(result) => {
                if let Err(error) = &result {
                    crate::diagnostics::record(self.data_dir.as_deref(), error.key());
                }
                self.sharing.finish(result, self.data_dir.as_deref(), ctx);
            }
            Reply::Open(Ok(loaded)) | Reply::Downloaded(Ok(loaded)) => {
                let edit = Edit {
                    preset: self.preferences.preset,
                    custom: self
                        .preferences
                        .custom
                        .and_then(|(w, h)| Dimensions::custom(w, h)),
                    border: self.preferences.border,
                    adjustments: self.preferences.adjustments,
                    resampling: self.preferences.resampling,
                    ..Edit::default()
                };
                self.install_loaded(ctx, loaded, edit);
            }
            Reply::Downloaded(Err(error)) => {
                use crate::download::DownloadError;
                let key = match error {
                    DownloadError::Media(error) => {
                        self.set_media_error(error);
                        return;
                    }
                    DownloadError::Cancelled => "cancelled",
                    DownloadError::Local => "url_local",
                    DownloadError::TooLarge => "url_size",
                    DownloadError::Url | DownloadError::Redirect => "url_invalid",
                    DownloadError::Page => "url_page",
                    DownloadError::Http(_) => "url_http",
                    DownloadError::Network => "url_network",
                    DownloadError::Io(_) => "io",
                };
                let detail = match error {
                    DownloadError::Http(status) => status.to_string(),
                    other => other.to_string(),
                };
                crate::diagnostics::record(self.data_dir.as_deref(), key);
                self.status = Some((key, detail));
            }
            Reply::ClipboardUrl(url) => self.open_source(PendingOpen::Url(url)),
            Reply::ProjectOpen(Ok(ProjectOpen::Missing(link))) => self.relink = Some(link),
            Reply::ProjectOpen(Ok(ProjectOpen::Opened {
                path,
                loaded,
                state,
                dimensions_changed,
            })) => {
                let relinked = self.relink.take().is_some();
                self.offer_recovery = false;
                self.preferences.export = state.output;
                self.install_loaded(ctx, loaded, state.edit);
                if let Some(doc) = &mut self.document {
                    let recovered = self.recovery_path.as_ref() == Some(&path);
                    doc.needs_save = relinked || recovered;
                    doc.project_path = (!recovered).then_some(path);
                    if let (Some(player), Some(saved)) = (&mut doc.animation, state.animation) {
                        player.settings = saved.settings;
                        player.checkpoint = saved.settings;
                        player.crop = saved.track.clone();
                        player.crop_checkpoint = saved.track;
                        player.restore_output(saved.budget, saved.gif, saved.raw_frame);
                        player.advanced.restore_frames(saved.frames);
                        player.frame = melondae_core::frame_at(
                            &player.source.frames,
                            saved.time_us.clamp(
                                player.settings.trim.start_us,
                                player.settings.trim.end_us - 1,
                            ),
                        );
                        player.summarize();
                    }
                }
                if dimensions_changed {
                    self.status = Some(("source_dimensions_changed", String::new()));
                }
            }
            Reply::ProjectOpen(Err(error)) => self.set_project_error(error),
            Reply::ProjectSaved {
                result,
                state,
                autosave,
            } => match result {
                Ok((path, source)) => {
                    if let Some(doc) = &mut self.document {
                        if doc.path.is_none() {
                            doc.path = Some(source);
                        }
                        if !autosave {
                            doc.needs_save = false;
                            doc.project_path = Some(path);
                            doc.checkpoint = state.edit;
                            doc.checkpoint_output = state.output;
                            if let (Some(player), Some(saved)) =
                                (&mut doc.animation, &state.animation)
                            {
                                player.checkpoint = saved.settings;
                                player.crop_checkpoint = saved.track.clone();
                                player.output_checkpoint =
                                    (saved.budget, saved.gif, saved.raw_frame);
                                if player.advanced.frames.as_ref().map(|list| &list.frames)
                                    == saved.frames.as_ref()
                                {
                                    player.advanced.saved_frames = player.advanced.frame_revision();
                                }
                            }
                        }
                    }
                    if autosave {
                        self.autosaved = Some(state);
                    } else {
                        self.status = Some(("project_saved", String::new()));
                        if !self.document_dirty()
                            && let Some(recovery) = &self.recovery_path
                        {
                            let _ = std::fs::remove_file(recovery);
                            self.offer_recovery = false;
                        }
                    }
                }
                Err(error) => self.set_project_error(error),
            },
            Reply::QueueDirectory(directory) => {
                if let Some(directory) = directory {
                    self.queue.directory = Some(directory);
                }
            }
            Reply::QueuePreview(id, result) => match result {
                Ok(pixels) => self.queue.complete_preview(ctx, id, &pixels),
                Err(error) => {
                    self.queue.preview_failed();
                    self.set_media_error(error);
                }
            },
            Reply::QueueFinished(id, result) => match result {
                Ok((path, bytes)) => {
                    self.queue.finish(id, crate::queue::Status::Complete);
                    self.exported = Some(Exported {
                        path,
                        bytes,
                        project: None,
                    });
                    self.gif_details = None;
                }
                Err(error) => {
                    let status = if matches!(error, Error::Cancelled) {
                        crate::queue::Status::Cancelled
                    } else {
                        crate::queue::Status::Failed
                    };
                    self.queue.finish(id, status);
                    self.set_media_error(error);
                }
            },
            Reply::Open(Err(Failure::Media(error))) => self.set_media_error(error),
            Reply::Open(Err(Failure::Clipboard(error))) => {
                self.status = Some(("clipboard_empty", error.to_string()))
            }
            Reply::Files(paths) => self.add_files(paths),
            Reply::Preview(edit, rendered) => {
                let Some(doc) = &mut self.document else {
                    return;
                };
                if doc.render_edit() != edit {
                    return;
                }
                doc.rendered = Some(edit);
                match rendered {
                    Ok(preview) => doc.install_preview(ctx, preview),
                    Err(error) => {
                        doc.result = None;
                        doc.pre_border = None;
                        doc.colors.clear();
                        self.set_media_error(error);
                    }
                }
            }
            Reply::AnimatedPreview(index, edit, result) => {
                let Some(doc) = &mut self.document else {
                    return;
                };
                if doc.frame_number() != index as usize || doc.render_edit() != edit {
                    return;
                }
                doc.rendered = Some(edit);
                doc.rendered_frame = index as usize;
                match result {
                    Ok(AnimatedPreview {
                        source,
                        thumbnail,
                        card,
                    }) => {
                        doc.source = source;
                        doc.texture
                            .set(egui_image(&thumbnail), TextureOptions::LINEAR);
                        doc.install_preview(ctx, card);
                    }
                    Err(error) => {
                        doc.pre_border = None;
                        if let Some(player) = &mut doc.animation {
                            player.pause();
                        }
                        self.set_media_error(error);
                    }
                }
            }
            Reply::Export(path, Ok(bytes)) => {
                self.preferences.directory = path.parent().map(Path::to_path_buf);
                self.mark_preferences();
                self.record_export(path, bytes);
                self.gif_details = None;
            }
            Reply::Export(_, Err(error)) => self.set_media_error(error),
            Reply::Indexed(result) => match result {
                Ok(source) => {
                    if let Some(doc) = &mut self.document
                        && let Some(player) = &mut doc.animation
                    {
                        player.set_source(source);
                        doc.rendered = None;
                        doc.rendered_frame = usize::MAX;
                    }
                }
                Err(error) => self.set_media_error(error),
            },
            Reply::ExportGif(path, result) => match result {
                Ok(GifDelivery::Written(report)) => {
                    self.preferences.directory = path.parent().map(Path::to_path_buf);
                    self.mark_preferences();
                    self.record_export(path, report.bytes);
                    self.gif_details = Some(report);
                }
                Ok(GifDelivery::TooLarge(candidate)) => self.candidate = Some((path, candidate)),
                Err(error) => self.set_media_error(error),
            },
        }
    }

    fn install_loaded(&mut self, ctx: &egui::Context, loaded: Loaded, edit: Edit) {
        let Loaded {
            source,
            thumbnail,
            path,
            animation,
        } = loaded;
        if let Some(parent) = path.as_deref().and_then(Path::parent) {
            self.preferences.directory = Some(parent.to_path_buf());
            self.mark_preferences();
        }
        let texture = ctx.load_texture("Source", egui_image(&thumbnail), TextureOptions::LINEAR);
        self.document = Some(Document {
            source,
            texture,
            path,
            project_path: None,
            checkpoint_output: self.preferences.export,
            needs_save: false,
            result: None,
            pre_border: None,
            colors: Vec::new(),
            recent_colors: VecDeque::new(),
            rendered: None,
            rendered_frame: 0,
            animation: animation.map(Playback::new),
            edit,
            checkpoint: edit,
            history: History::default(),
        });
        self.canvas = Canvas::new();
        self.exported = None;
        self.gif_details = None;
        self.candidate = None;
        self.inspector_before = None;
        self.autosaved = None;
        self.last_autosave = Instant::now();
    }

    fn record_export(&mut self, path: PathBuf, bytes: u64) {
        let project = self
            .document
            .as_ref()
            .and_then(|doc| doc.project_path.clone());
        self.exported = Some(Exported {
            path,
            bytes,
            project,
        });
    }

    fn set_project_error(&mut self, error: melondae_storage::ProjectError) {
        let key = match &error {
            melondae_storage::ProjectError::Version(_) => "project_version",
            melondae_storage::ProjectError::Invalid | melondae_storage::ProjectError::Json(_) => {
                "project_invalid"
            }
            _ => "project_io",
        };
        crate::diagnostics::record(self.data_dir.as_deref(), key);
        self.status = Some((key, error.to_string()));
    }

    fn document_dirty(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|doc| doc.changed() || self.preferences.export != doc.checkpoint_output)
    }

    fn project_state(&self) -> Option<ProjectState> {
        let doc = self.document.as_ref()?;
        let size = doc.source.dimensions;
        let animation = doc.animation.as_ref().map(|player| project::Animation {
            settings: player.settings,
            track: player.crop.clone(),
            frames: player
                .advanced
                .frames
                .as_ref()
                .map(|list| list.frames.clone()),
            budget: player.budget,
            gif: player.export_gif,
            raw_frame: player.raw_frame,
            time_us: player.timestamp(),
        });
        Some(ProjectState {
            edit: doc.edit,
            output: self.preferences.export,
            source_size: [size.width(), size.height()],
            animation,
        })
    }

    fn set_media_error(&mut self, error: Error) {
        let key = match &error {
            Error::Unsupported => "unsupported",
            Error::Animated => "animated",
            Error::AnimationTiming => "timeline_limit",
            Error::SourceChanged => "source_changed",
            Error::MissingFfmpeg => "ffmpeg_missing",
            Error::Ffmpeg(_) => "ffmpeg_error",
            Error::Cancelled => "cancelled",
            Error::SpoolLimit { .. } => "spool_full",
            Error::TargetMissed { .. } => "target_missed",
            Error::SourceLimit | Error::Image(image::ImageError::Limits(_)) => "too_large",
            Error::InvalidDestination => "destination",
            Error::Io(io) if io.kind() == std::io::ErrorKind::AlreadyExists => "exists",
            Error::Io(_) => "io",
            _ => "invalid",
        };
        crate::diagnostics::record(self.data_dir.as_deref(), key);
        self.status = Some((key, error.to_string()));
    }

    fn open_dialog(&mut self, frame: &eframe::Frame) {
        let mut dialog = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title(self.preferences.language.text("open"))
            .add_filter(
                self.preferences.language.text("media_filter"),
                &[
                    "melondae", "png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "gif", "apng",
                    "mp4", "webm", "mov", "mkv", "avi",
                ],
            );
        if let Some(dir) = &self.preferences.directory {
            dialog = dialog.set_directory(dir);
        }
        self.send(Job::PickFiles(dialog), Busy::Open);
    }

    fn export_dialog(&mut self, frame: &eframe::Frame) {
        let control = ExportControl::default();
        let Some(doc) = &mut self.document else {
            return;
        };
        let estimate = 96 * 1024 * 1024
            + 8 * doc.source.dimensions.pixels()
            + 12 * doc.edit.dimensions().pixels();
        if !crate::resources::exports_allowed(estimate) {
            self.status = Some(("memory_low", String::new()));
            return;
        }
        let options = self.preferences.export;
        let gif = doc.animation.as_ref().is_some_and(|p| p.export_gif);
        if !gif
            && doc.animation.is_some()
            && (doc.frame_number() != doc.rendered_frame || doc.pre_border.is_none())
        {
            self.status = Some(("await_frame", String::new()));
            return;
        }
        let extension = if gif {
            "gif"
        } else {
            options.format.extension()
        };
        let stem = doc
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .and_then(|stem| stem.to_str())
            .unwrap_or("melon");
        let mut dialog = rfd::FileDialog::new()
            .set_parent(frame)
            .set_title(self.preferences.language.text("export"))
            .add_filter(
                if gif { "GIF" } else { options.format.label() },
                &[extension],
            )
            .set_file_name(format!("{stem}-card.{extension}"));
        if let Some(dir) = &self.preferences.directory {
            dialog = dialog.set_directory(dir);
        }
        if let Some(player) = &mut doc.animation {
            player.pause();
            if player.export_gif {
                if doc
                    .edit
                    .dimensions()
                    .width()
                    .max(doc.edit.dimensions().height())
                    > 1024
                    && !player.allow_large
                {
                    self.status = Some(("allow_large_gif", String::new()));
                    return;
                }
                let Some(frames) = player.frame_plan() else {
                    self.status = Some(("timeline_limit", String::new()));
                    return;
                };
                let job = Job::ExportGif(Box::new(GifJob {
                    dialog,
                    source: player.source.clone(),
                    frames,
                    edit: doc.edit,
                    options: player.settings.gif,
                    trim: player.settings.trim,
                    fps: player.settings.fps,
                    motion: player.settings.motion,
                    crop: player.crop.clone(),
                    budget: player.budget,
                    control: control.clone(),
                }));
                self.candidate = None;
                self.export_control = Some(control);
                self.send(job, Busy::Export);
                return;
            }
        }
        let raw = doc.animation.as_ref().is_some_and(|p| p.raw_frame);
        let job = Job::Export(
            dialog,
            doc.source.clone(),
            doc.render_edit(),
            options,
            raw,
            control.clone(),
        );
        self.candidate = None;
        self.export_control = Some(control);
        self.send(job, Busy::Export);
    }

    fn mark_preferences(&mut self) {
        self.preferences_at = Some(Instant::now());
    }

    fn save_document(&mut self, frame: &eframe::Frame, save_as: bool) {
        if self.busy.is_some() || self.relink.is_some() {
            return;
        }
        let Some(doc) = self.document.as_ref() else {
            return;
        };
        if !save_as && let Some(path) = doc.project_path.clone() {
            self.dispatch_project(ProjectTarget::Existing(path));
        } else {
            let name = doc
                .path
                .as_deref()
                .and_then(Path::file_stem)
                .and_then(|name| name.to_str())
                .unwrap_or("melon");
            let mut dialog = rfd::FileDialog::new()
                .set_parent(frame)
                .set_title(self.preferences.language.text("save_as"))
                .set_file_name(format!("{name}.melondae"))
                .add_filter(APP_NAME, &["melondae"]);
            if let Some(dir) = &self.preferences.directory {
                dialog = dialog.set_directory(dir);
            }
            self.dispatch_project(ProjectTarget::New(dialog));
        }
    }

    fn dispatch_project(&mut self, target: ProjectTarget) {
        if let (Some(doc), Some(state)) = (&self.document, self.project_state()) {
            let request = ProjectSave {
                target,
                original: doc.path.clone(),
                image: doc.source.clone(),
                state,
                data: self.data_dir.clone(),
            };
            self.send(Job::SaveProject(Box::new(request)), Busy::Save);
        }
    }

    fn autosave(&mut self, ctx: &egui::Context) {
        if !self.document_dirty() {
            return;
        }
        let Some(path) = self.recovery_path.clone() else {
            return;
        };
        let interval = Duration::from_secs(30);
        let elapsed = self.last_autosave.elapsed();
        if elapsed < interval {
            ctx.request_repaint_after(interval - elapsed);
            return;
        }
        if self.busy.is_none() {
            self.last_autosave = Instant::now();
            if self.project_state() != self.autosaved {
                self.dispatch_project(ProjectTarget::Autosave(path));
            }
            ctx.request_repaint_after(interval);
        }
    }

    fn project_prompts(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.busy.is_some() {
            return;
        }
        if let Some(link) = self.relink.clone() {
            let lang = self.preferences.language;
            let modal = egui::Modal::new(egui::Id::new("source-relink")).show(ctx, |ui| {
                ui.heading(lang.text("relink"));
                ui.label(lang.text("source_missing"));
                ui.horizontal(|ui| {
                    if ui.button(lang.text("cancel")).clicked() {
                        ui.close();
                    }
                    if ui.button(lang.text("open")).clicked() {
                        let dialog = rfd::FileDialog::new()
                            .set_parent(frame)
                            .set_title(lang.text("relink"));
                        self.send(Job::RelinkProject(dialog, link), Busy::Open);
                    }
                });
            });
            if modal.should_close() {
                self.relink = None;
            }
        } else if self.offer_recovery && self.document.is_none() {
            let lang = self.preferences.language;
            let modal = egui::Modal::new(egui::Id::new("project-recovery")).show(ctx, |ui| {
                ui.heading(lang.text("recover_project"));
                ui.label(lang.text("recovery_found"));
                if let Some(date) = self
                    .recovery_path
                    .as_ref()
                    .and_then(|path| path.metadata().ok())
                    .and_then(|meta| meta.modified().ok())
                    .filter(|time| {
                        time.duration_since(std::time::UNIX_EPOCH)
                            .is_ok_and(|duration| duration.as_secs() <= 253_402_300_799)
                    })
                {
                    ui.label(httpdate::fmt_http_date(date));
                }
                ui.horizontal(|ui| {
                    if ui.button(lang.text("cancel")).clicked() {
                        ui.close();
                    }
                    if ui.button(lang.text("recover_project")).clicked()
                        && let Some(path) = self.recovery_path.clone()
                    {
                        self.offer_recovery = false;
                        self.send(Job::Open(Input::File(path)), Busy::Open);
                    }
                });
            });
            if modal.should_close() {
                self.offer_recovery = false;
            }
        }
    }

    fn save_preferences(&mut self) {
        if self.preferences_at.take().is_some()
            && let Some(path) = &self.preferences_path
        {
            self.settings_error = melondae_storage::save_settings(path, &self.preferences).is_err();
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.replacement.is_some() || self.busy.is_some() {
            return;
        }
        if ctx
            .memory(|memory| memory.focused())
            .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
        {
            return;
        }
        match ctx.input(|input| editor_shortcut(&input.events)) {
            Some(Shortcut::Open) => self.open_dialog(frame),
            Some(Shortcut::Paste) => self.change_image(Input::Clipboard),
            Some(Shortcut::Export) => self.export_dialog(frame),
            Some(Shortcut::Save { as_new }) => self.save_document(frame, as_new),
            Some(Shortcut::Undo) => {
                if let Some(doc) = &mut self.document {
                    doc.undo();
                }
            }
            Some(Shortcut::Redo) => {
                if let Some(doc) = &mut self.document {
                    doc.redo();
                }
            }
            None => {}
        }
    }

    fn toolbar(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let lang = self.preferences.language;
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(APP_NAME);
                ui.separator();
                let available = self.busy.is_none() && self.replacement.is_none();
                if ui
                    .add_enabled(available, egui::Button::new(lang.text("open")))
                    .on_hover_text("Ctrl+O")
                    .clicked()
                {
                    self.open_dialog(frame);
                }
                if ui
                    .add_enabled(available, egui::Button::new(lang.text("paste")))
                    .on_hover_text("Ctrl+V")
                    .clicked()
                {
                    self.change_image(Input::Clipboard);
                }
                if ui
                    .add_enabled(available, egui::Button::new(lang.text("url_import")))
                    .clicked()
                {
                    self.url_form = true;
                }
                if self.document.is_some() {
                    ui.add_enabled_ui(available, |ui| {
                        ui.menu_button(lang.text("project"), |ui| {
                            if ui
                                .button(lang.text("save"))
                                .on_hover_text("Ctrl+S")
                                .clicked()
                            {
                                self.save_document(frame, false);
                                ui.close();
                            }
                            if ui
                                .button(lang.text("save_as"))
                                .on_hover_text("Ctrl+Shift+S")
                                .clicked()
                            {
                                self.save_document(frame, true);
                                ui.close();
                            }
                        });
                    });
                }
                if ui.button(lang.text("library")).clicked() {
                    self.library.open(self.data_dir.as_deref());
                }
                if ui.button(lang.text("queue")).clicked() {
                    self.queue.open();
                }
                if ui.button(lang.text("manage_presets")).clicked() {
                    self.preset_manager.visible = true;
                }
                if ui.button("Mudae").clicked() {
                    self.sharing.open(None);
                }
                if ui.button(lang.text("gallery_tab")).clicked() {
                    self.sharing.open_gallery();
                }
                if let Some(doc) = &mut self.document {
                    if ui
                        .add_enabled(doc.has_undo(), egui::Button::new(lang.text("undo")))
                        .on_hover_text("Ctrl+Z")
                        .clicked()
                    {
                        doc.undo();
                    }
                    if ui
                        .add_enabled(doc.has_redo(), egui::Button::new(lang.text("redo")))
                        .on_hover_text("Ctrl+Y")
                        .clicked()
                    {
                        doc.redo();
                    }
                    if ui
                        .add_enabled(
                            available,
                            egui::Button::new(lang.text("export"))
                                .fill(ui.visuals().selection.bg_fill),
                        )
                        .on_hover_text("Ctrl+E")
                        .clicked()
                    {
                        self.export_dialog(frame);
                    }
                }
                ui.menu_button(lang.text("preferences"), |ui| {
                    let old_theme = self.preferences.theme;
                    let old_language = self.preferences.language;
                    let old_light = self.light_mode.load(Ordering::Relaxed);
                    let old_scale = self.preferences.scale_percent;
                    let mut light = old_light;
                    ui.label(lang.text("language"));
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut self.preferences.language,
                            Language::Spanish,
                            "Español",
                        );
                        ui.selectable_value(
                            &mut self.preferences.language,
                            Language::English,
                            "English",
                        );
                    });
                    ui.label(lang.text("theme"));
                    ui.horizontal(|ui| {
                        for theme in [Theme::Dark, Theme::Light, Theme::Melon] {
                            ui.selectable_value(
                                &mut self.preferences.theme,
                                theme,
                                lang.text(theme.key()),
                            );
                        }
                    });
                    if ui.checkbox(&mut light, lang.text("light_mode")).changed() {
                        self.preferences.light = Some(light);
                    }
                    ui.label(lang.text("interface_scale"));
                    ui.horizontal(|ui| {
                        for scale in [100, 125, 150] {
                            if ui
                                .selectable_label(
                                    self.preferences.scale_percent.unwrap_or(100) == scale,
                                    format!("{scale} %"),
                                )
                                .clicked()
                            {
                                self.preferences.scale_percent = Some(scale);
                            }
                        }
                    });
                    let restore = ui.button(lang.text("reset_settings")).clicked();
                    if ui.button(lang.text("about")).clicked() {
                        self.about = true;
                        ui.close();
                    }
                    if restore {
                        self.preferences = Preferences::default();
                        light = crate::resources::light_by_default();
                        ui.close();
                    }
                    if light != old_light {
                        self.light_mode.store(light, Ordering::Relaxed);
                        if let Some(doc) = &mut self.document
                            && doc.animation.is_some()
                        {
                            doc.rendered = None;
                        }
                    }
                    if self.preferences.theme != old_theme {
                        self.preferences.theme.apply(ctx);
                    }
                    if self.preferences.scale_percent != old_scale {
                        ctx.set_zoom_factor(
                            f32::from(self.preferences.scale_percent.unwrap_or(100)) / 100.0,
                        );
                    }
                    if restore
                        || self.preferences.theme != old_theme
                        || self.preferences.language != old_language
                        || self.preferences.scale_percent != old_scale
                        || light != old_light
                    {
                        self.mark_preferences();
                    }
                });
            });
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        let lang = self.preferences.language;
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            if let Some((candidate_bytes, target_bytes)) = self
                .candidate
                .as_ref()
                .map(|(_, best)| (best.report.bytes, best.target_bytes))
            {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "{} · {} B / {} B",
                        lang.text("target_missed"),
                        candidate_bytes,
                        target_bytes
                    ));
                    if ui.button(lang.text("keep_candidate")).clicked()
                        && let Some((path, best)) = self.candidate.take()
                    {
                        match best.save() {
                            Ok(report) => {
                                self.record_export(path, report.bytes);
                                self.gif_details = Some(report);
                            }
                            Err(error) => self.set_media_error(error),
                        }
                    }
                });
            }
            if let Some((key, detail)) = &self.status {
                let color = match *key {
                    "project_saved" | "preset_written" | "library_exported"
                    | "library_backed_up" | "cancelled" => ui.visuals().text_color(),
                    "source_dimensions_changed" => ui.visuals().warn_fg_color,
                    _ => ui.visuals().error_fg_color,
                };
                ui.colored_label(color, lang.status_text(key, detail).as_ref())
                    .on_hover_text(detail);
            }
            if self.settings_error {
                ui.label(lang.text("settings_error"));
            }
            ui.horizontal_wrapped(|ui| {
                if let Some(doc) = &self.document {
                    let size = doc.source.dimensions;
                    let codec = match doc.source.format {
                        Some(image::ImageFormat::Tiff) => lang.text("tiff"),
                        Some(image::ImageFormat::Png) if doc.animation.is_some() => "APNG",
                        Some(image::ImageFormat::Png) => "PNG",
                        Some(image::ImageFormat::Gif) => "GIF",
                        Some(image::ImageFormat::Jpeg) => "JPEG",
                        Some(image::ImageFormat::WebP) => "WebP",
                        Some(image::ImageFormat::Bmp) => "BMP",
                        _ if doc
                            .animation
                            .as_ref()
                            .is_some_and(|p| p.source.video().is_some()) =>
                        {
                            lang.text("video")
                        }
                        _ => lang.text("clipboard"),
                    };
                    ui.label(format!("{codec}  ·  {} × {}", size.width(), size.height()));
                    if doc.source.has_icc {
                        ui.label(lang.text("icc"));
                    }
                    if doc
                        .animation
                        .as_ref()
                        .and_then(|p| p.source.video())
                        .is_some_and(|video| video.hdr)
                    {
                        ui.label(lang.text("hdr"));
                    }
                    ui.separator();
                }
                match self.busy {
                    Some(Busy::Open | Busy::Export | Busy::Save | Busy::Download | Busy::Share) => {
                        ui.spinner();
                        ui.label(lang.text(match self.busy {
                            Some(Busy::Open) => "busy_open",
                            Some(Busy::Save) => "busy_save",
                            Some(Busy::Download) => "busy_download",
                            Some(Busy::Share) => "chest_busy",
                            _ => "busy_export",
                        }));
                        if let Some(control) = &self.export_control {
                            let (done, total) = control.progress();
                            if total > 0 {
                                ui.add(
                                    egui::ProgressBar::new(done as f32 / total as f32)
                                        .desired_width(72.0)
                                        .show_percentage(),
                                );
                            }
                            if ui
                                .add_enabled(
                                    !control.is_cancelled(),
                                    egui::Button::new(lang.text("cancel")),
                                )
                                .clicked()
                            {
                                control.cancel();
                            }
                            ctx.request_repaint_after(Duration::from_millis(120));
                        }
                    }
                    _ => {
                        if let Some(Exported {
                            path,
                            bytes,
                            project,
                        }) = &self.exported
                        {
                            let name = path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy();
                            ui.label(format!("{} · {name} · {bytes} B", lang.text("exported")))
                                .on_hover_text(path.display().to_string());
                            if let Some(report) = &self.gif_details {
                                let dither = match report.dither {
                                    melondae_media::Dither::None => "none",
                                    melondae_media::Dither::Ordered => "ordered",
                                    melondae_media::Dither::Diffusion => "diffusion",
                                };
                                ui.label(format!(
                                    "{} {} · {} · {:.3} s",
                                    report.colors,
                                    lang.text("palette"),
                                    lang.text(dither),
                                    report.duration_us as f64 / 1e6
                                ));
                                if let Some(rate) = report.reduced_fps {
                                    ui.label(format!("{rate} FPS"));
                                }
                            }
                            if ui.button(lang.text("copy_path")).clicked() {
                                ctx.copy_text(path.display().to_string());
                            }
                            let add = ui
                                .button(lang.text("add_to_library"))
                                .clicked()
                                .then(|| Job::InspectLibrary(path.clone(), project.clone()));
                            if ui.button(lang.text("chest_open")).clicked() {
                                self.sharing.open(Some((path.clone(), *bytes)));
                            }
                            if cfg!(windows)
                                && ui.button(lang.text("open_folder")).clicked()
                                && let Some(parent) = path.parent()
                                && let Err(error) = std::process::Command::new("explorer.exe")
                                    .arg(parent)
                                    .spawn()
                            {
                                self.status = Some(("io", error.to_string()));
                            }
                            if let Some(job) = add {
                                self.send(job, Busy::Open);
                            }
                        } else {
                            ui.label(lang.text("ready"));
                        }
                    }
                }
            });
        });
    }

    fn inspector(&mut self, ctx: &egui::Context) {
        if self.document.is_none() && self.pending.is_empty() {
            return;
        }
        let lang = self.preferences.language;
        let mut preferences_changed = false;
        egui::SidePanel::right("inspector")
            .width_range(215.0..=360.0)
            .default_width(238.0)
            .show(ctx, |ui| {
                let mut queued = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        if let Some(doc) = &mut self.document {
                            let before = doc.edit;
                            preferences_changed |= inspect_edit(
                                ui,
                                lang,
                                doc,
                                &mut self.quality,
                                &mut self.preferences.named_sizes,
                            );
                            if doc.edit != before && self.inspector_before.is_none() {
                                self.inspector_before = Some(before);
                            }
                            if !ctx.input(|i| i.pointer.primary_down())
                                && let Some(start) = self.inspector_before.take()
                            {
                                doc.history.record(start, doc.edit);
                                if start.border.rgba != doc.edit.border.rgba {
                                    doc.remember_color(doc.edit.border.rgba);
                                }
                            }
                            if let Some(player) = &mut doc.animation {
                                player.export_controls(ui, lang, doc.edit.dimensions());
                            }
                            if doc
                                .animation
                                .as_ref()
                                .is_none_or(|player| !player.export_gif)
                            {
                                preferences_changed |=
                                    inspect_export(ui, lang, &mut self.preferences.export);
                            }
                            let before = doc.edit;
                            quality::show_adjustments(ui, lang, doc);
                            if doc.edit != before && self.inspector_before.is_none() {
                                self.inspector_before = Some(before);
                            }
                        }
                        if !self.pending.is_empty() {
                            ui.separator();
                            ui.heading(lang.text("pending"));
                            for (index, path) in self.pending.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    let name = path
                                        .file_name()
                                        .unwrap_or(path.as_os_str())
                                        .to_string_lossy();
                                    if ui
                                        .add_enabled(
                                            self.busy.is_none(),
                                            egui::Button::new(name).truncate(),
                                        )
                                        .on_hover_text(path.display().to_string())
                                        .clicked()
                                    {
                                        queued = Some((index, true));
                                    }
                                    if ui
                                        .small_button("×")
                                        .on_hover_text(lang.text("remove"))
                                        .clicked()
                                    {
                                        queued = Some((index, false));
                                    }
                                });
                            }
                        }
                    });
                if let Some((index, open)) = queued
                    && let Some(path) = self.pending.remove(index)
                    && open
                {
                    self.change_image(Input::File(path));
                }
            });
        if preferences_changed {
            self.mark_preferences();
        }
    }

    fn confirmation(&mut self, ctx: &egui::Context) {
        if self.replacement.is_none() {
            return;
        }
        let lang = self.preferences.language;
        let modal = egui::Modal::new(egui::Id::new("confirm-replace")).show(ctx, |ui| {
            ui.heading(lang.text("replace"));
            ui.label(lang.text("confirm_replace"));
            ui.horizontal(|ui| {
                if ui.button(lang.text("cancel")).clicked() {
                    ui.close();
                }
                if ui.button(lang.text("discard")).clicked()
                    && let Some(input) = self.replacement.take()
                {
                    self.open_source(input);
                    ui.close();
                }
            });
        });
        if modal.should_close()
            && let Some(PendingOpen::Local(Input::File(path))) = self.replacement.take()
        {
            self.pending.push_front(path);
        }
    }
}

impl eframe::App for Editor {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.read_reply(ctx);
        if ctx.input(|input| input.viewport().close_requested())
            && (self.export_control.is_some() || self.busy == Some(Busy::Save))
        {
            if let Some(control) = &self.export_control {
                control.cancel();
            }
            self.closing = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if self.closing && self.busy.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.import_dropped(ctx);
        let before = self.document.as_ref().map(|doc| doc.edit);
        self.keyboard(ctx, frame);
        self.toolbar(ctx, frame);
        self.status_bar(ctx);
        let lang = self.preferences.language;
        let mut index = None;
        if let Some(doc) = &mut self.document
            && let Some(player) = doc.animation.as_mut()
        {
            if !ctx.input(|input| input.viewport().minimized == Some(true)) {
                egui::TopBottomPanel::bottom("timeline").show(ctx, |ui| {
                    player.timeline(ui, lang);
                    if crate::advanced::controls(
                        ui,
                        lang,
                        player,
                        doc.edit.pose,
                        self.busy.is_none(),
                    ) {
                        index = Some((player.source.clone(), player.settings.trim));
                    }
                });
            }
            player.advance(
                ctx,
                self.busy.is_none(),
                self.light_mode.load(Ordering::Relaxed),
            );
        }
        if let Some((source, trim)) = index {
            self.send(Job::IndexVideo(source, trim), Busy::Open);
        }
        self.inspector(ctx);
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(doc) = &mut self.document {
                let fixed = doc.edit.pose;
                let effective = doc.render_edit().pose;
                let animated = doc.track_active() && self.canvas.showing_source();
                if animated {
                    doc.edit.pose = effective;
                }
                self.canvas.show(ui, doc, lang);
                if animated {
                    let proposed = std::mem::replace(&mut doc.edit.pose, fixed);
                    if let Some(player) = &mut doc.animation {
                        if proposed != effective {
                            let time = player.timestamp();
                            player.advanced.set_pose(&mut player.crop, time, proposed);
                        }
                        if !ctx.input(|i| i.pointer.primary_down()) {
                            player.advanced.finish_pose(&player.crop);
                        }
                    }
                }
            } else {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() * 0.27).max(12.0));
                    ui.label(
                        egui::RichText::new(lang.text("welcome"))
                            .size(26.0)
                            .strong(),
                    );
                    ui.label(lang.text("drop"));
                    ui.weak(lang.text("formats"));
                    ui.add_space(8.0);
                    ui.add_enabled_ui(self.busy.is_none(), |ui| {
                        if ui.button(lang.text("open")).clicked() {
                            self.open_dialog(frame);
                        }
                        if ui.button(lang.text("paste")).clicked() {
                            self.change_image(Input::Clipboard);
                        }
                    });
                });
            }
        });
        self.confirmation(ctx);
        self.project_prompts(ctx, frame);
        self.url_prompt(ctx);
        self.library_window(ctx, frame);
        self.queue_window(ctx, frame);
        self.preset_window(ctx, frame);
        self.about_window(ctx, lang);
        if let Some(work) = self.sharing.show(
            ctx,
            frame,
            lang,
            self.busy.is_none(),
            self.data_dir.as_deref(),
        ) {
            self.export_control = Some(work.control.cancel.clone());
            self.send(Job::Share(Box::new(work)), Busy::Share);
            if self.busy != Some(Busy::Share) {
                self.export_control = None;
                self.sharing.finish(
                    Err(crate::image_chest::Error::Network),
                    self.data_dir.as_deref(),
                    ctx,
                );
            }
        }
        if let Some(url) = self.sharing.take_open_media() {
            self.change_source(PendingOpen::Url(url));
        }
        if let Some(doc) = &self.document
            && before != Some(doc.edit)
        {
            self.preview_at = Instant::now();
            let custom = doc.edit.custom.map(|size| (size.width(), size.height()));
            if self.preferences.preset != doc.edit.preset
                || self.preferences.custom != custom
                || self.preferences.border != doc.edit.border
                || self.preferences.adjustments != doc.edit.adjustments
                || self.preferences.resampling != doc.edit.resampling
            {
                self.preferences.preset = doc.edit.preset;
                self.preferences.custom = custom;
                self.preferences.border = doc.edit.border;
                self.preferences.adjustments = doc.edit.adjustments;
                self.preferences.resampling = doc.edit.resampling;
                self.mark_preferences();
            }
        }
        self.autosave(ctx);
        if self.busy.is_none()
            && self.replacement.is_none()
            && !self.closing
            && let Some(task) = self.queue.next()
        {
            let control = ExportControl::default();
            self.export_control = Some(control.clone());
            self.send(Job::RunQueue(Box::new(task), control), Busy::Export);
        }
        self.schedule_preview(ctx);
        if self.busy.is_none()
            && let Some(data) = &self.data_dir
            && let Some((id, path)) = self.library.take_thumbnail()
        {
            self.send(
                Job::LibraryThumb(id, path, data.join("cache/thumbnail-1")),
                Busy::Preview,
            );
        }
        if let Some(at) = self.preferences_at {
            let delay = Duration::from_millis(500);
            if at.elapsed() >= delay {
                self.save_preferences();
            } else {
                ctx.request_repaint_after(delay.saturating_sub(at.elapsed()));
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save_preferences();
        if self.document_dirty()
            && let (Some(doc), Some(path), Some(state)) =
                (&self.document, &self.recovery_path, self.project_state())
            && self.autosaved.as_ref() != Some(&state)
        {
            let _ = project::store(
                path,
                true,
                doc.path.as_deref(),
                &doc.source,
                state,
                self.data_dir.as_deref(),
            );
        }
    }
}

impl Editor {
    fn about_window(&mut self, ctx: &egui::Context, lang: Language) {
        if !self.about {
            return;
        }
        egui::Window::new(lang.text("about"))
            .id(egui::Id::new("about"))
            .open(&mut self.about)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.heading(format!("{APP_NAME} {}", env!("CARGO_PKG_VERSION")));
                ui.label(lang.text("about_independent"));
                if let Some(path) = &self.data_dir {
                    ui.label(lang.text("about_data"));
                    let display = path.display().to_string();
                    ui.label(&display);
                    if ui.button(lang.text("copy_path")).clicked() {
                        ctx.copy_text(display);
                    }
                }
                ui.weak(lang.text("about_licenses"));
            });
    }

    fn library_window(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use crate::library::Action;
        let lang = self.preferences.language;
        match self.library.show(ctx, lang, self.busy.is_none()) {
            None => {}
            Some(Action::Open(path)) => self.change_image(Input::File(path)),
            Some(Action::Pick(previous)) => self.send(
                Job::PickLibrary(
                    rfd::FileDialog::new()
                        .set_parent(frame)
                        .add_filter(lang.text("library"), &["png", "jpg", "jpeg", "webp", "gif"]),
                    previous,
                ),
                Busy::Open,
            ),
            Some(Action::Export(items)) => self.send(
                Job::ExportLibrary(
                    rfd::FileDialog::new()
                        .set_parent(frame)
                        .set_file_name("library.json")
                        .add_filter("JSON", &["json"]),
                    items,
                ),
                Busy::Save,
            ),
            Some(Action::Backup) => {
                if let Some(data) = &self.data_dir {
                    let dialog = rfd::FileDialog::new()
                        .set_parent(frame)
                        .set_file_name("library-backup.sqlite3")
                        .add_filter("SQLite", &["sqlite3"]);
                    self.send(
                        Job::BackupLibrary(dialog, data.join("library.sqlite3")),
                        Busy::Save,
                    );
                }
            }
            Some(Action::Copy(item)) => {
                if let Some(data) = &self.data_dir {
                    self.send(Job::CopyLibrary(item, data.join("library")), Busy::Save);
                }
            }
        }
    }

    fn preset_window(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use presets::{Action, Capture, GifProfile, Profile};
        let capture = self.document.as_ref().map(|doc| Capture {
            edit: doc.edit,
            still: self.preferences.export,
            gif: doc.animation.as_ref().map(GifProfile::capture),
        });
        let lang = self.preferences.language;
        let action = self.preset_manager.show(
            ctx,
            lang,
            &mut self.preferences.profiles,
            capture.as_ref(),
            self.busy.is_none(),
        );
        match action {
            None => {}
            Some(Action::Changed) => self.mark_preferences(),
            Some(Action::Import) => self.send(
                Job::ImportPreset(
                    rfd::FileDialog::new()
                        .set_parent(frame)
                        .add_filter("JSON", &["json"]),
                ),
                Busy::Open,
            ),
            Some(Action::Export(preset)) => self.send(
                Job::ExportPreset(
                    rfd::FileDialog::new()
                        .set_parent(frame)
                        .set_file_name("preset.json")
                        .add_filter("JSON", &["json"]),
                    preset,
                ),
                Busy::Save,
            ),
            Some(Action::Apply(profile)) => {
                let Some(doc) = &mut self.document else {
                    return;
                };
                if let Some(gif) = profile.gif()
                    && let Some(player) = &mut doc.animation
                {
                    if player.advanced.frames.is_some() && player.settings.fps != gif.fps {
                        self.status = Some(("preset_frame_list", String::new()));
                        return;
                    }
                    player.pause();
                    player.settings.gif = gif.options;
                    player.settings.fps = gif.fps;
                    player.set_budget(gif.budget);
                    player.summarize();
                } else if matches!(profile, Profile::Gif(_)) {
                    self.status = Some(("preset_needs_animation", String::new()));
                    return;
                }
                let before = doc.edit;
                match profile {
                    Profile::Geometry(size) => doc.edit.custom = Some(size),
                    Profile::Gif(_) => {}
                    Profile::Complete { edit, still, .. } => {
                        doc.edit = Edit {
                            pose: before.pose,
                            ..edit
                        };
                        self.preferences.export = still;
                    }
                }
                doc.history.record(before, doc.edit);
                self.mark_preferences();
            }
        }
    }

    fn url_prompt(&mut self, ctx: &egui::Context) {
        if !self.url_form {
            return;
        }
        let lang = self.preferences.language;
        let modal = egui::Modal::new(egui::Id::new("import-url")).show(ctx, |ui| {
            ui.heading(lang.text("url_import"));
            ui.label(lang.text("url_hint"));
            let input = ui.add(
                egui::TextEdit::singleline(&mut self.url)
                    .desired_width(330.0)
                    .hint_text("https://")
                    .char_limit(4096),
            );
            ui.horizontal(|ui| {
                if ui.button(lang.text("cancel")).clicked() {
                    ui.close();
                }
                let submit = ui
                    .add_enabled(
                        !self.url.trim().is_empty(),
                        egui::Button::new(lang.text("url_download")),
                    )
                    .clicked()
                    || input.lost_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter))
                        && !self.url.trim().is_empty();
                if submit {
                    let url = std::mem::take(&mut self.url);
                    self.url_form = false;
                    self.change_source(PendingOpen::Url(url));
                    ui.close();
                }
            });
        });
        if modal.should_close() {
            self.url_form = false;
        }
    }

    fn queue_window(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let can_add = self.document.as_ref().is_some_and(|doc| doc.path.is_some());
        let lang = self.preferences.language;
        match self.queue.show(
            ctx,
            lang,
            &self.preferences.profiles,
            crate::queue::Controls {
                add: can_add,
                batch: !self.pending.is_empty(),
                preview: self.busy.is_none(),
            },
        ) {
            crate::queue::Command::None => {}
            crate::queue::Command::ChooseDirectory if self.busy.is_none() => {
                let dialog = rfd::FileDialog::new()
                    .set_parent(frame)
                    .set_title(lang.text("queue_folder"));
                self.send(Job::ChooseQueueDirectory(dialog), Busy::Open);
            }
            crate::queue::Command::ChooseDirectory => {}
            crate::queue::Command::Preview(task) => {
                self.send(Job::PreviewQueue(task), Busy::Preview)
            }
            crate::queue::Command::AddCurrent => {
                if let Some(path) = self.document.as_ref().and_then(|doc| doc.path.clone())
                    && let Some(state) = self.project_state()
                {
                    self.queue.add(path, state);
                }
            }
            crate::queue::Command::AddPending => {
                let mut state = self.project_state().unwrap_or(ProjectState {
                    edit: Edit {
                        preset: self.preferences.preset,
                        border: self.preferences.border,
                        adjustments: self.preferences.adjustments,
                        resampling: self.preferences.resampling,
                        ..Edit::default()
                    },
                    output: self.preferences.export,
                    source_size: [0, 0],
                    animation: None,
                });
                state.edit.pose = CropPose::default();
                state.animation = None;
                self.pending
                    .retain(|path| !self.queue.add(path.clone(), state.clone()));
            }
        }
    }

    fn schedule_preview(&mut self, ctx: &egui::Context) {
        if self.busy.is_none()
            && let Some(doc) = &self.document
            && (doc.rendered != Some(doc.render_edit()) || doc.frame_number() != doc.rendered_frame)
        {
            if let Some(player) = &doc.animation
                && (doc.frame_number() != doc.rendered_frame || doc.rendered.is_none())
            {
                let job = Job::AnimatedPreview(
                    player.source.clone(),
                    player.source.frames[player.frame].index,
                    doc.render_edit(),
                );
                self.send(job, Busy::Preview);
                return;
            }
            let debounce = Duration::from_millis(85);
            let elapsed = self.preview_at.elapsed();
            if elapsed >= debounce {
                self.send(
                    Job::Preview(doc.source.clone(), doc.render_edit()),
                    Busy::Preview,
                );
            } else {
                ctx.request_repaint_after(debounce - elapsed);
            }
        }
    }
}

pub(crate) fn egui_image(pixels: &image::RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        pixels.as_raw(),
    )
}

fn inspect_edit(
    ui: &mut egui::Ui,
    lang: Language,
    doc: &mut Document,
    quality: &mut quality::Controls,
    presets: &mut Vec<quality::NamedSize>,
) -> bool {
    ui.heading(lang.text("crop"));
    let previous_size = doc.edit.dimensions();
    for (preset, key) in Preset::ALL
        .into_iter()
        .zip(["vertical", "horizontal", "square"])
    {
        let size = preset.dimensions();
        let label = format!("{} · {} × {}", lang.text(key), size.width(), size.height());
        if ui
            .selectable_label(
                doc.edit.custom.is_none() && doc.edit.preset == preset,
                label,
            )
            .clicked()
        {
            doc.edit.custom = None;
            doc.edit.preset = preset;
        }
    }
    let presets_changed = quality.show_dimensions(ui, lang, doc, presets);
    let output = doc.edit.dimensions();
    let source = doc.source.dimensions;
    let fixed = doc.edit.pose;
    let effective = doc.render_edit().pose;
    if doc.track_active() {
        doc.edit.pose = effective;
    }
    if output != previous_size {
        doc.edit.pose = doc.edit.pose.bounded(source, output);
    }
    if ui
        .add(
            egui::Slider::new(&mut doc.edit.pose.zoom, 1.0..=CropPose::MAX_ZOOM)
                .logarithmic(true)
                .show_value(true),
        )
        .changed()
    {
        doc.edit.pose = doc.edit.pose.bounded(source, output);
    }
    ui.label(lang.text("crop_zoom"));
    ui.horizontal(|ui| {
        if ui.button(lang.text("center")).clicked() {
            doc.edit.pose.center_x = 0.5;
            doc.edit.pose.center_y = 0.5;
        }
        if ui.button(lang.text("reset")).clicked() {
            doc.edit.pose = CropPose::default();
        }
    });
    let crop = doc.edit.pose.rect(source, output);
    if crop.width < f64::from(output.width()) || crop.height < f64::from(output.height()) {
        ui.weak(lang.text("upscale"));
    }
    if doc.track_active() {
        let proposed = std::mem::replace(&mut doc.edit.pose, fixed);
        if let Some(player) = &mut doc.animation {
            if proposed != effective {
                let time = player.timestamp();
                player.advanced.set_pose(&mut player.crop, time, proposed);
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                player.advanced.finish_pose(&player.crop);
            }
        }
    }
    ui.separator();
    ui.heading(lang.text("border"));
    ui.checkbox(&mut doc.edit.border.enabled, lang.text("enable"));
    ui.add_enabled_ui(doc.edit.border.enabled, |ui| {
        ui.label(lang.text("thickness"));
        ui.add(egui::Slider::new(
            &mut doc.edit.border.thickness,
            0..=Border::MAX_THICKNESS,
        ));
        quality.show_border_colors(ui, lang, doc);
    });
    presets_changed
}

fn inspect_export(ui: &mut egui::Ui, lang: Language, options: &mut StillOptions) -> bool {
    let old = (
        options.format,
        options.jpeg_quality,
        options.jpeg_background,
    );
    ui.separator();
    ui.heading(lang.text("export_options"));
    ui.horizontal_wrapped(|ui| {
        for format in StillFormat::ALL {
            ui.selectable_value(&mut options.format, format, format.label());
        }
    });
    match options.format {
        StillFormat::Jpeg => {
            ui.label(lang.text("quality"));
            ui.add(egui::Slider::new(&mut options.jpeg_quality, 1..=100));
            ui.horizontal(|ui| {
                ui.color_edit_button_srgb(&mut options.jpeg_background);
                ui.label(lang.text("background"));
            });
            ui.weak(lang.text("jpeg_warning"));
        }
        StillFormat::WebP => {
            ui.weak(lang.text("lossless"));
        }
        StillFormat::Png => {}
    }
    old != (
        options.format,
        options.jpeg_quality,
        options.jpeg_background,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_shortcut_uses_modifiers_from_the_press_event() {
        let event = |pressed, modifiers| egui::Event::Key {
            key: Key::S,
            physical_key: Some(Key::S),
            pressed,
            repeat: false,
            modifiers,
        };
        let released = egui::Modifiers::NONE;
        let save = egui::Modifiers::COMMAND;
        let save_as = save | egui::Modifiers::SHIFT;
        assert_eq!(
            editor_shortcut(&[event(true, save), event(false, released)]),
            Some(Shortcut::Save { as_new: false })
        );
        assert_eq!(
            editor_shortcut(&[event(true, save_as), event(false, released)]),
            Some(Shortcut::Save { as_new: true })
        );
        assert_eq!(editor_shortcut(&[event(true, released)]), None);
    }

    #[test]
    fn drop_events_open_real_media_and_protect_changed_document() {
        let scratch = tempfile::tempdir().unwrap();
        let first = scratch.path().join("fuente ñ.png");
        let second = scratch.path().join("siguiente.png");
        let fixture = image::RgbaImage::from_pixel(36, 48, image::Rgba([36, 70, 135, 255]));
        fixture.save(&first).unwrap();
        fixture.save(&second).unwrap();
        let ctx = egui::Context::default();
        let mut app = Editor::with_settings(&ctx, Some(scratch.path().join("settings.json")));
        let drop_paths = |app: &mut Editor, paths: Vec<PathBuf>| {
            let input = egui::RawInput {
                dropped_files: paths
                    .into_iter()
                    .map(|path| egui::DroppedFile {
                        path: Some(path),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| app.import_dropped(ctx));
        };
        drop_paths(&mut app, vec![first.clone()]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.busy.is_some() && Instant::now() < deadline {
            app.read_reply(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let doc = app.document.as_mut().unwrap();
        assert_eq!(doc.path.as_ref(), Some(&first));
        assert_eq!(doc.source.pixels, fixture);
        doc.edit.pose.zoom = 2.0;
        drop_paths(&mut app, vec![second.clone()]);
        assert!(
            matches!(app.replacement, Some(PendingOpen::Local(Input::File(path))) if path == second)
        );
        assert_eq!(app.document.as_ref().unwrap().edit.pose.zoom, 2.0);
    }
}
