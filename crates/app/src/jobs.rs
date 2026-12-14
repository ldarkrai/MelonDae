use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
};

use crate::project::{self, State};
use eframe::egui;
use image::RgbaImage;
use melondae_core::{CropTrack, Edit, Motion, OutputFrame, Trim, build_frames};
use melondae_media::{
    AnimationSource, CardPreview, Error, ExportControl, Ffmpeg, FrameReader, GifBudget,
    GifDelivery, GifOptions, GifRequest, StillImage, StillOptions, export_controlled,
    export_still_controlled, open_animation, open_still, open_video, render_card, render_preview,
    render_preview_max, source_preview_max, still_from_rgba,
};
use melondae_storage::{LibraryItem, Project, ProjectError, load_project};

pub enum Input {
    File(PathBuf),
    Clipboard,
}

pub enum Job {
    Open(Input),
    PickFiles(rfd::FileDialog),
    Preview(Arc<StillImage>, Edit),
    AnimatedPreview(Arc<AnimationSource>, u32, Edit),
    Export(
        rfd::FileDialog,
        Arc<StillImage>,
        Edit,
        StillOptions,
        bool,
        ExportControl,
    ),
    ExportGif(Box<GifJob>),
    IndexVideo(Arc<AnimationSource>, Trim),
    SaveProject(Box<ProjectSave>),
    RelinkProject(rfd::FileDialog, Box<ProjectLink>),
    ChooseQueueDirectory(rfd::FileDialog),
    RunQueue(Box<crate::queue::Task>, ExportControl),
    PreviewQueue(Box<crate::queue::Task>),
    Download(String, PathBuf, ExportControl),
    ImportPreset(rfd::FileDialog),
    ExportPreset(rfd::FileDialog, crate::presets::Preset),
    InspectLibrary(PathBuf, Option<PathBuf>),
    PickLibrary(rfd::FileDialog, Option<Box<LibraryItem>>),
    ExportLibrary(rfd::FileDialog, Vec<LibraryItem>),
    BackupLibrary(rfd::FileDialog, PathBuf),
    CopyLibrary(Box<LibraryItem>, PathBuf),
    LibraryThumb(i64, PathBuf, PathBuf),
    Share(Box<crate::sharing::Work>),
}

pub struct ProjectSave {
    pub target: ProjectTarget,
    pub original: Option<PathBuf>,
    pub image: Arc<StillImage>,
    pub state: State,
    pub data: Option<PathBuf>,
}

pub enum ProjectTarget {
    New(rfd::FileDialog),
    Existing(PathBuf),
    Autosave(PathBuf),
}

#[derive(Clone)]
pub struct ProjectLink {
    pub path: PathBuf,
    pub file: Project<State>,
}

pub enum ProjectOpen {
    Opened {
        path: PathBuf,
        loaded: Loaded,
        state: Box<State>,
        dimensions_changed: bool,
    },
    Missing(Box<ProjectLink>),
}

pub struct GifJob {
    pub dialog: rfd::FileDialog,
    pub source: Arc<AnimationSource>,
    pub frames: Vec<OutputFrame>,
    pub edit: Edit,
    pub options: GifOptions,
    pub trim: Trim,
    pub fps: Option<u8>,
    pub motion: Motion,
    pub crop: CropTrack,
    pub budget: GifBudget,
    pub control: ExportControl,
}

pub enum Failure {
    Media(Error),
    Clipboard(arboard::Error),
}

pub struct Loaded {
    pub source: Arc<StillImage>,
    pub thumbnail: RgbaImage,
    pub path: Option<PathBuf>,
    pub animation: Option<Arc<AnimationSource>>,
}

pub struct AnimatedPreview {
    pub source: Arc<StillImage>,
    pub thumbnail: RgbaImage,
    pub card: CardPreview,
}

pub enum Reply {
    Cancelled,
    Open(Result<Loaded, Failure>),
    Files(Vec<PathBuf>),
    Preview(Edit, Result<CardPreview, Error>),
    AnimatedPreview(u32, Edit, Result<AnimatedPreview, Error>),
    Export(PathBuf, Result<u64, Error>),
    ExportGif(PathBuf, Result<GifDelivery, Error>),
    Indexed(Result<Arc<AnimationSource>, Error>),
    ProjectOpen(Result<ProjectOpen, ProjectError>),
    ProjectSaved {
        result: Result<(PathBuf, PathBuf), ProjectError>,
        state: State,
        autosave: bool,
    },
    QueueDirectory(Option<PathBuf>),
    QueueFinished(u64, Result<(PathBuf, u64), Error>),
    QueuePreview(u64, Result<RgbaImage, Error>),
    Downloaded(Result<Loaded, crate::download::DownloadError>),
    ClipboardUrl(String),
    ImportedPreset(io::Result<crate::presets::Preset>),
    ExportedPreset(io::Result<()>),
    LibraryItem(io::Result<Box<LibraryItem>>),
    LibraryExport(io::Result<()>),
    LibraryBackup(Result<(), melondae_storage::LibraryError>),
    LibraryCopied(Box<LibraryItem>, io::Result<PathBuf>),
    LibraryThumb(i64, Result<RgbaImage, Error>),
    Share(Result<crate::image_chest::Outcome, crate::image_chest::Error>),
}

pub fn spawn(
    ctx: egui::Context,
    light: Arc<AtomicBool>,
) -> io::Result<(SyncSender<Job>, Receiver<Reply>)> {
    let (jobs, work) = mpsc::sync_channel(1);
    let (results, replies) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("melondae-media".into())
        .spawn(move || {
            let mut decoder: Option<FrameReader> = None;
            while let Ok(job) = work.recv() {
                let preview_limit = if light.load(Ordering::Relaxed) {
                    640
                } else {
                    1024
                };
                let reply = match job {
                    Job::Open(Input::File(path)) => {
                        decoder = None;
                        if path
                            .extension()
                            .is_some_and(|suffix| suffix.eq_ignore_ascii_case("melondae"))
                        {
                            Reply::ProjectOpen(open_project(path, &mut decoder, preview_limit))
                        } else {
                            let result = open_path(path, &mut decoder, preview_limit);
                            Reply::Open(result.map_err(Failure::Media))
                        }
                    }
                    Job::Open(Input::Clipboard) => {
                        decoder = None;
                        open_clipboard(preview_limit)
                    }
                    Job::PickFiles(dialog) => match dialog.pick_files() {
                        Some(paths) => Reply::Files(paths),
                        None => Reply::Cancelled,
                    },
                    Job::Preview(source, edit) => {
                        Reply::Preview(edit, render_preview(&source, edit))
                    }
                    Job::AnimatedPreview(source, index, edit) => {
                        let result =
                            animated_frame(source, &mut decoder, index).and_then(|source| {
                                let thumbnail = source_preview_max(&source, preview_limit)?;
                                let card = render_preview_max(
                                    &source,
                                    edit,
                                    (preview_limit == 640).then_some(640),
                                )?;
                                Ok(AnimatedPreview {
                                    source,
                                    thumbnail,
                                    card,
                                })
                            });
                        Reply::AnimatedPreview(index, edit, result)
                    }
                    Job::Export(dialog, source, edit, options, raw, control) => match dialog
                        .save_file()
                    {
                        Some(path) => {
                            let path = path.with_extension(options.format.extension());
                            let result = if raw {
                                export_still_controlled(&source.pixels, &path, options, &control)
                            } else {
                                control
                                    .check()
                                    .and_then(|()| render_card(&source, edit))
                                    .and_then(|pixels| {
                                        export_still_controlled(&pixels, &path, options, &control)
                                    })
                            };
                            Reply::Export(path, result)
                        }
                        None => Reply::Cancelled,
                    },
                    Job::ExportGif(job) => {
                        decoder = None;
                        job.execute()
                    }
                    Job::IndexVideo(source, trim) => {
                        decoder = None;
                        Reply::Indexed(source.refine_video(trim).map(Arc::new))
                    }
                    Job::SaveProject(save) => save.execute(),
                    Job::RelinkProject(dialog, link) => match dialog.pick_file() {
                        Some(source) => {
                            decoder = None;
                            Reply::ProjectOpen(reopen_project(
                                *link,
                                source,
                                &mut decoder,
                                preview_limit,
                            ))
                        }
                        None => Reply::ProjectOpen(Ok(ProjectOpen::Missing(link))),
                    },
                    Job::ChooseQueueDirectory(dialog) => {
                        Reply::QueueDirectory(dialog.pick_folder())
                    }
                    Job::RunQueue(task, control) => {
                        decoder = None;
                        Reply::QueueFinished(task.id, run_queued(&task, &control, preview_limit))
                    }
                    Job::PreviewQueue(task) => Reply::QueuePreview(task.id, preview_queued(&task)),
                    Job::ImportPreset(dialog) => match dialog.pick_file() {
                        Some(path) => Reply::ImportedPreset(crate::presets::load(&path)),
                        None => Reply::Cancelled,
                    },
                    Job::ExportPreset(dialog, preset) => match dialog.save_file() {
                        Some(path) => Reply::ExportedPreset(crate::presets::save(
                            &path.with_extension("json"),
                            preset,
                        )),
                        None => Reply::Cancelled,
                    },
                    Job::InspectLibrary(path, project) => Reply::LibraryItem(
                        crate::library::inspect(&path, None, project).map(Box::new),
                    ),
                    Job::PickLibrary(dialog, previous) => match dialog.pick_file() {
                        Some(path) => Reply::LibraryItem(
                            crate::library::inspect(&path, previous.map(|item| *item), None)
                                .map(Box::new),
                        ),
                        None => Reply::Cancelled,
                    },
                    Job::ExportLibrary(dialog, items) => match dialog.save_file() {
                        Some(path) => Reply::LibraryExport(crate::library::export(
                            &path.with_extension("json"),
                            items,
                        )),
                        None => Reply::Cancelled,
                    },
                    Job::BackupLibrary(dialog, source) => match dialog.save_file() {
                        Some(path) => Reply::LibraryBackup(melondae_storage::Library::backup(
                            &source,
                            &path.with_extension("sqlite3"),
                        )),
                        None => Reply::Cancelled,
                    },
                    Job::CopyLibrary(item, directory) => {
                        let result = crate::library::copy_to_library(&item, &directory);
                        Reply::LibraryCopied(item, result)
                    }
                    Job::LibraryThumb(id, source, cache) => {
                        Reply::LibraryThumb(id, crate::thumbnails::load(&cache, &source))
                    }
                    Job::Share(work) => Reply::Share(crate::image_chest::execute(
                        work.token,
                        work.request,
                        &work.control,
                    )),
                    Job::Download(url, directory, control) => {
                        decoder = None;
                        let result = (|| {
                            let temp = crate::download::fetch(&url, &directory, &control)?;
                            let loaded =
                                open_path(temp.path().to_path_buf(), &mut decoder, preview_limit)?;
                            control
                                .check()
                                .map_err(|_| crate::download::DownloadError::Cancelled)?;
                            temp.keep().map_err(|error| error.error)?;
                            Ok(loaded)
                        })();
                        Reply::Downloaded(result)
                    }
                };
                if results.send(reply).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        })?;
    Ok((jobs, replies))
}

pub(crate) fn run_queued(
    task: &crate::queue::Task,
    control: &ExportControl,
    limit: u32,
) -> Result<(PathBuf, u64), Error> {
    control.check()?;
    let mut reader = None;
    let loaded = open_path(task.source.clone(), &mut reader, limit)?;
    if !task.state.edit.is_valid() {
        return Err(Error::InvalidPixels);
    }
    let settings = task.state.animation.as_ref();
    if let Some(source) = loaded.animation.as_ref()
        && settings.is_none_or(|saved| saved.gif)
    {
        let (source, frames) = queued_animation(source, task, control)?;
        let default = CropTrack::default();
        let profile = task.gif_profile;
        let path = queue_path(&task.destination, "gif", task.suffix)?;
        let request = GifRequest {
            source,
            frames: &frames,
            edit: task.state.edit,
            crop: settings.map_or(&default, |saved| &saved.track),
            path: &path,
            options: profile
                .map(|p| p.options)
                .or_else(|| settings.map(|saved| saved.settings.gif))
                .unwrap_or_default(),
            budget: profile
                .map(|p| p.budget)
                .or_else(|| settings.map(|saved| saved.budget))
                .unwrap_or_default(),
        };
        return match export_controlled(request, control)? {
            GifDelivery::Written(report) => Ok((path, report.bytes)),
            GifDelivery::TooLarge(candidate) => Err(Error::TargetMissed {
                bytes: candidate.report.bytes,
                target: candidate.target_bytes,
            }),
        };
    }
    let path = queue_path(
        &task.destination,
        task.state.output.format.extension(),
        task.suffix,
    )?;
    let (source, edit) = queued_still(&task.state, loaded, &mut reader)?;
    let result = if settings.is_some_and(|saved| saved.raw_frame) {
        export_still_controlled(&source.pixels, &path, task.state.output, control)?
    } else {
        let card = render_card(&source, edit)?;
        export_still_controlled(&card, &path, task.state.output, control)?
    };
    Ok((path, result))
}

fn queued_animation(
    source: &Arc<AnimationSource>,
    task: &crate::queue::Task,
    control: &ExportControl,
) -> Result<(Arc<AnimationSource>, Vec<OutputFrame>), Error> {
    let settings = task.state.animation.as_ref();
    let trim = settings.map_or(
        Trim {
            start_us: 0,
            end_us: source.duration_us,
        },
        |saved| saved.settings.trim,
    );
    let source = if source.video().is_some() {
        Arc::new(source.refine_controlled(trim, Some(control))?)
    } else {
        source.clone()
    };
    let frames = if let Some(ordered) = settings.and_then(|saved| saved.frames.as_ref()) {
        if ordered
            .iter()
            .any(|frame| source.frames.get(frame.source.index as usize) != Some(&frame.source))
        {
            return Err(Error::SourceChanged);
        }
        ordered.clone()
    } else {
        let fps = task.gif_profile.map_or_else(
            || settings.and_then(|saved| saved.settings.fps),
            |profile| profile.fps,
        );
        build_frames(&source.frames, trim, fps).ok_or(Error::AnimationTiming)?
    };
    let frames = settings
        .map_or(Motion::default(), |saved| saved.settings.motion)
        .apply(frames)
        .ok_or(Error::AnimationTiming)?;
    Ok((source, frames))
}

fn queued_still(
    state: &State,
    loaded: Loaded,
    reader: &mut Option<FrameReader>,
) -> Result<(Arc<StillImage>, Edit), Error> {
    let mut edit = state.edit;
    let source = if let (Some(animation), Some(saved)) = (loaded.animation, &state.animation) {
        let at = melondae_core::frame_at(&animation.frames, saved.time_us);
        let frame = animation.frames[at];
        edit.pose = saved.track.pose_at(frame.source_time_us, edit.pose);
        animated_frame(animation, reader, frame.index)?
    } else {
        loaded.source
    };
    Ok((source, edit))
}

pub(crate) fn preview_queued(task: &crate::queue::Task) -> Result<RgbaImage, Error> {
    if !task.state.edit.is_valid() {
        return Err(Error::InvalidPixels);
    }
    let mut reader = None;
    let loaded = open_path(task.source.clone(), &mut reader, 160)?;
    let settings = task.state.animation.as_ref();
    let pixels = if let Some(source) = &loaded.animation
        && settings.is_none_or(|saved| saved.gif)
    {
        let (source, frames) = queued_animation(source, task, &ExportControl::default())?;
        let frame = frames.first().ok_or(Error::AnimationTiming)?.source;
        let mut edit = task.state.edit;
        if let Some(saved) = settings {
            edit.pose = saved.track.pose_at(frame.source_time_us, edit.pose);
        }
        let image = animated_frame(source, &mut reader, frame.index)?;
        render_card(&image, edit)?
    } else {
        let (source, edit) = queued_still(&task.state, loaded, &mut reader)?;
        if settings.is_some_and(|saved| saved.raw_frame) {
            return source_preview_max(&source, 160);
        }
        render_card(&source, edit)?
    };
    let size = pixels.width().max(pixels.height());
    Ok(if size <= 160 {
        pixels
    } else {
        let scale = |side: u32| (side * 160 / size).max(1);
        image::imageops::thumbnail(&pixels, scale(pixels.width()), scale(pixels.height()))
    })
}

fn queue_path(base: &std::path::Path, extension: &str, suffix: bool) -> Result<PathBuf, Error> {
    if !base.is_absolute() {
        return Err(Error::InvalidDestination);
    }
    let name = base
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or(Error::InvalidDestination)?;
    let original = base.with_file_name(format!("{name}.{extension}"));
    if !suffix || !original.exists() {
        return Ok(original);
    }
    for number in 2..=1000 {
        let next = base.with_file_name(format!("{name} ({number}).{extension}"));
        if !next.exists() {
            return Ok(next);
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into())
}

impl ProjectSave {
    fn execute(self) -> Reply {
        let Self {
            target,
            original,
            image,
            state,
            data,
        } = self;
        let (destination, replace, autosave) = match target {
            ProjectTarget::New(dialog) => {
                let Some(path) = dialog.save_file() else {
                    return Reply::Cancelled;
                };
                (path.with_extension("melondae"), false, false)
            }
            ProjectTarget::Existing(path) => (path, true, false),
            ProjectTarget::Autosave(path) => (path, true, true),
        };
        let result = project::store(
            &destination,
            replace,
            original.as_deref(),
            &image,
            state.clone(),
            data.as_deref(),
        )
        .map(|source| (destination, source));
        Reply::ProjectSaved {
            result,
            state,
            autosave,
        }
    }
}

fn open_project(
    path: PathBuf,
    reader: &mut Option<FrameReader>,
    preview_limit: u32,
) -> Result<ProjectOpen, ProjectError> {
    let file = load_project::<State>(&path)?;
    match file.origin.locate(&path) {
        Ok(source) => reopen_project(ProjectLink { path, file }, source, reader, preview_limit),
        Err(ProjectError::Missing | ProjectError::Changed) => {
            Ok(ProjectOpen::Missing(Box::new(ProjectLink { path, file })))
        }
        Err(error) => Err(error),
    }
}

fn reopen_project(
    link: ProjectLink,
    source: PathBuf,
    reader: &mut Option<FrameReader>,
    preview_limit: u32,
) -> Result<ProjectOpen, ProjectError> {
    let ProjectLink { path, file } = link;
    let state = file.edit;
    let mut loaded = open_path(source, reader, preview_limit).map_err(project::media_failure)?;
    if let (Some(saved), Some(animation)) = (&state.animation, &loaded.animation)
        && saved.frames.is_some()
        && animation.video().is_some()
    {
        loaded.animation = Some(Arc::new(
            animation
                .refine_video(saved.settings.trim)
                .map_err(project::media_failure)?,
        ));
    }
    state.validate(loaded.animation.as_deref())?;
    let dimensions = loaded.source.dimensions;
    let dimensions_changed = state.source_size != [dimensions.width(), dimensions.height()];
    Ok(ProjectOpen::Opened {
        path,
        loaded,
        state: Box::new(state),
        dimensions_changed,
    })
}

fn loaded(
    source: Arc<StillImage>,
    path: Option<PathBuf>,
    animation: Option<Arc<AnimationSource>>,
    preview_limit: u32,
) -> Result<Loaded, Error> {
    let thumbnail = source_preview_max(&source, preview_limit)?;
    Ok(Loaded {
        source,
        thumbnail,
        path,
        animation,
    })
}

fn open_path(
    path: PathBuf,
    reader: &mut Option<FrameReader>,
    preview_limit: u32,
) -> Result<Loaded, Error> {
    let animation = Arc::new(if Ffmpeg::recognizes(&path)? {
        open_video(&path, &Ffmpeg::discover()?)?
    } else {
        match open_still(&path) {
            Ok(source) => return loaded(Arc::new(source), Some(path), None, preview_limit),
            Err(Error::Animated) => open_animation(&path)?,
            Err(error) => return Err(error),
        }
    });
    let source = animated_frame(animation.clone(), reader, 0)?;
    loaded(source, Some(path), Some(animation), preview_limit)
}

impl GifJob {
    fn execute(self) -> Reply {
        let Self {
            dialog,
            source,
            frames,
            edit,
            options,
            trim,
            fps,
            motion,
            crop,
            budget,
            control,
        } = self;
        let Some(path) = dialog.save_file() else {
            return Reply::Cancelled;
        };
        let path = path.with_extension("gif");
        let result = (|| {
            let (source, frames) = if source.video().is_some() && !source.video_is_precise() {
                let exact = Arc::new(source.refine_controlled(trim, Some(&control))?);
                let frames = build_frames(&exact.frames, trim, fps)
                    .and_then(|plan| motion.apply(plan))
                    .ok_or(Error::AnimationTiming)?;
                (exact, frames)
            } else {
                (source, frames)
            };
            export_controlled(
                GifRequest {
                    source,
                    frames: &frames,
                    edit,
                    crop: &crop,
                    path: &path,
                    options,
                    budget,
                },
                &control,
            )
        })();
        Reply::ExportGif(path, result)
    }
}

fn animated_frame(
    source: Arc<AnimationSource>,
    reader: &mut Option<FrameReader>,
    index: u32,
) -> Result<Arc<StillImage>, Error> {
    if !reader
        .as_ref()
        .is_some_and(|reader| reader.for_source(&source))
    {
        *reader = Some(FrameReader::new(source)?);
    }
    reader.as_mut().ok_or(Error::AnimationTiming)?.read(index)
}

fn open_clipboard(preview_limit: u32) -> Reply {
    let result = match arboard::Clipboard::new() {
        Ok(mut clipboard) => {
            if let Ok(files) = clipboard.get().file_list()
                && !files.is_empty()
            {
                return Reply::Files(files);
            }
            match clipboard.get_image() {
                Ok(image) => still_from_rgba(image.width, image.height, image.bytes.into_owned())
                    .and_then(|source| loaded(Arc::new(source), None, None, preview_limit))
                    .map_err(Failure::Media),
                Err(error) => {
                    if let Ok(text) = clipboard.get_text()
                        && reqwest::Url::parse(text.trim())
                            .is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
                    {
                        return Reply::ClipboardUrl(text);
                    }
                    Err(Failure::Clipboard(error))
                }
            }
        }
        Err(error) => Err(Failure::Clipboard(error)),
    };
    Reply::Open(result)
}
