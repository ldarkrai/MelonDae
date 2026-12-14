use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use eframe::egui;
use melondae_storage::{Library, LibraryItem, LibraryQuery};

use crate::i18n::Language;

#[derive(Default)]
pub struct LibraryWindow {
    database: Option<Library>,
    show: bool,
    query: LibraryQuery,
    rows: Vec<(LibraryItem, bool)>,
    draft: Option<LibraryItem>,
    tags: String,
    error: Option<String>,
    copy: bool,
    thumbnails: VecDeque<(i64, Option<egui::TextureHandle>)>,
    requested_thumbnail: Option<(i64, PathBuf)>,
}

impl LibraryWindow {
    pub fn open(&mut self, data: Option<&Path>) {
        self.show = true;
        if self.database.is_some() {
            self.refresh();
            return;
        }
        let Some(data) = data else {
            self.error = Some("data directory unavailable".into());
            return;
        };
        match Library::open(&data.join("library.sqlite3")) {
            Ok(db) => {
                self.database = Some(db);
                self.refresh();
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn set_item(&mut self, data: Option<&Path>, item: Result<LibraryItem, io::Error>) {
        self.open(data);
        match item {
            Ok(item) => {
                self.tags = item.tags.join(", ");
                self.draft = Some(item);
                self.copy = false;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn save_item(&mut self, item: LibraryItem) -> bool {
        let Some(db) = &mut self.database else {
            return false;
        };
        match db.save(&item) {
            Ok(id) => {
                self.thumbnails.retain(|(key, _)| *key != id);
                self.refresh();
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    pub fn copied(&mut self, original: LibraryItem, copied: io::Result<PathBuf>) {
        match copied {
            Ok(path) => {
                let updated = LibraryItem {
                    path: path.clone(),
                    ..original.clone()
                };
                if !self.save_item(updated) {
                    let _ = fs::remove_file(path);
                    self.draft = Some(original);
                }
            }
            Err(error) => {
                self.error = Some(error.to_string());
                self.draft = Some(original);
            }
        }
    }

    pub fn take_thumbnail(&mut self) -> Option<(i64, PathBuf)> {
        self.requested_thumbnail.take()
    }

    pub fn receive_thumbnail(
        &mut self,
        ctx: &egui::Context,
        id: i64,
        pixels: Result<image::RgbaImage, melondae_media::Error>,
    ) {
        if !self.show
            || !self
                .rows
                .iter()
                .any(|(item, present)| item.id == id && *present)
        {
            return;
        }
        let texture = pixels.ok().map(|pixels| {
            ctx.load_texture(
                "library-thumbnail",
                crate::app::egui_image(&pixels),
                egui::TextureOptions::LINEAR,
            )
        });
        self.thumbnails.push_front((id, texture));
        self.thumbnails.truncate(24);
    }

    fn refresh(&mut self) {
        if let Some(db) = &self.database {
            match db.query(&self.query) {
                Ok(items) => {
                    self.rows = items
                        .into_iter()
                        .map(|item| {
                            let present = item.path.is_file();
                            (item, present)
                        })
                        .collect();
                    self.error = None;
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, lang: Language, can_open: bool) -> Option<Action> {
        self.requested_thumbnail = None;
        if !self.show {
            return None;
        }
        let mut visible = self.show;
        let mut action = None;
        egui::Window::new(lang.text("library"))
            .id(egui::Id::new("library"))
            .open(&mut visible)
            .default_width(520.0)
            .max_height((ctx.content_rect().height() - 50.0).max(150.0))
            .vscroll(true)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(can_open, egui::Button::new(lang.text("library_import")))
                        .clicked()
                    {
                        action = Some(Action::Pick(None));
                    }
                    if ui.button(lang.text("refresh")).clicked() {
                        self.thumbnails.clear();
                        self.refresh();
                    }
                    if ui
                        .add_enabled(
                            can_open && !self.rows.is_empty(),
                            egui::Button::new(lang.text("library_export")),
                        )
                        .clicked()
                    {
                        action = Some(Action::Export(
                            self.rows.iter().map(|(item, _)| item.clone()).collect(),
                        ));
                    }
                    if ui
                        .add_enabled(
                            can_open && self.database.is_some(),
                            egui::Button::new(lang.text("library_backup")),
                        )
                        .clicked()
                    {
                        action = Some(Action::Backup);
                    }
                });
                if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, lang.text("library_error"))
                        .on_hover_text(error);
                }
                if let Some(item) = &mut self.draft {
                    ui.label(
                        item.path
                            .file_name()
                            .unwrap_or(item.path.as_os_str())
                            .to_string_lossy(),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut item.character)
                            .hint_text(lang.text("character"))
                            .char_limit(128),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut item.series)
                            .hint_text(lang.text("series"))
                            .char_limit(128),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tags)
                            .hint_text(lang.text("tags"))
                            .char_limit(512),
                    );
                    if item.id == 0 {
                        ui.checkbox(&mut self.copy, lang.text("library_managed"));
                    }
                    ui.horizontal(|ui| {
                        if ui.button(lang.text("cancel")).clicked() {
                            self.draft = None;
                        }
                        if ui
                            .add_enabled(
                                can_open && self.database.is_some(),
                                egui::Button::new(lang.text("save")),
                            )
                            .clicked()
                            && let Some(mut item) = self.draft.take()
                        {
                            item.tags = self
                                .tags
                                .split(',')
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .map(str::to_owned)
                                .collect();
                            if self.copy && item.id == 0 {
                                action = Some(Action::Copy(Box::new(item)));
                            } else if !self.save_item(item.clone()) {
                                self.draft = Some(item);
                            }
                        }
                    });
                    ui.separator();
                }
                let mut changed = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.query.text)
                            .hint_text(lang.text("search")),
                    )
                    .changed();
                ui.horizontal_wrapped(|ui| {
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut self.query.character)
                                .desired_width(110.0)
                                .hint_text(lang.text("character")),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut self.query.series)
                                .desired_width(110.0)
                                .hint_text(lang.text("series")),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut self.query.tag)
                                .desired_width(105.0)
                                .hint_text(lang.text("tags")),
                        )
                        .changed();
                    egui::ComboBox::from_id_salt("library-format")
                        .selected_text(if self.query.format.is_empty() {
                            lang.text("all_formats")
                        } else {
                            &self.query.format
                        })
                        .show_ui(ui, |ui| {
                            changed |= ui
                                .selectable_value(
                                    &mut self.query.format,
                                    String::new(),
                                    lang.text("all_formats"),
                                )
                                .changed();
                            for format in ["PNG", "JPEG", "WebP", "GIF"] {
                                changed |= ui
                                    .selectable_value(
                                        &mut self.query.format,
                                        format.to_owned(),
                                        format,
                                    )
                                    .changed();
                            }
                        });
                });
                if changed {
                    self.refresh();
                }
                let mut edit = None;
                let mut remove = None;
                egui::ScrollArea::vertical().max_height(260.0).show_rows(
                    ui,
                    64.0,
                    self.rows.len(),
                    |ui, range| {
                        for (item, present) in &self.rows[range] {
                            ui.horizontal(|ui| {
                                let side = crate::thumbnails::SIDE as f32;
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(side, side),
                                    egui::Sense::hover(),
                                );
                                if *present {
                                    if let Some(at) =
                                        self.thumbnails.iter().position(|(id, _)| *id == item.id)
                                    {
                                        if let Some(entry) = self.thumbnails.remove(at) {
                                            if let Some(texture) = &entry.1 {
                                                let area = egui::Rect::from_center_size(
                                                    rect.center(),
                                                    texture.size_vec2(),
                                                );
                                                ui.painter().image(
                                                    texture.id(),
                                                    area,
                                                    egui::Rect::from_min_max(
                                                        egui::Pos2::ZERO,
                                                        egui::pos2(1.0, 1.0),
                                                    ),
                                                    egui::Color32::WHITE,
                                                );
                                            }
                                            self.thumbnails.push_front(entry);
                                        }
                                    } else if self.requested_thumbnail.is_none() {
                                        self.requested_thumbnail =
                                            Some((item.id, item.path.clone()));
                                    }
                                }
                                ui.vertical(|ui| {
                                    let name = item
                                        .path
                                        .file_name()
                                        .unwrap_or(item.path.as_os_str())
                                        .to_string_lossy();
                                    if ui
                                        .add_enabled(
                                            *present && can_open,
                                            egui::Button::new(name).truncate(),
                                        )
                                        .on_hover_text(item.path.display().to_string())
                                        .clicked()
                                    {
                                        action = Some(Action::Open(item.path.clone()));
                                    }
                                    if *present {
                                        let details = format!(
                                            "{} {}×{}  {}",
                                            item.format, item.width, item.height, item.character
                                        );
                                        ui.add(egui::Label::new(details).truncate());
                                    } else {
                                        ui.weak(lang.text("missing_export"));
                                    }
                                    ui.horizontal(|ui| {
                                        if !present
                                            && ui
                                                .add_enabled(
                                                    can_open,
                                                    egui::Button::new(lang.text("relink")),
                                                )
                                                .clicked()
                                        {
                                            action =
                                                Some(Action::Pick(Some(Box::new(item.clone()))));
                                        }
                                        if let Some(project) = &item.project
                                            && ui
                                                .add_enabled(
                                                    can_open,
                                                    egui::Button::new(lang.text("project")),
                                                )
                                                .clicked()
                                        {
                                            action = Some(Action::Open(project.clone()));
                                        }
                                        if ui.small_button(lang.text("edit_record")).clicked() {
                                            edit = Some(item.clone());
                                        }
                                        if ui.small_button(lang.text("remove_record")).clicked() {
                                            remove = Some(item.id);
                                        }
                                    });
                                });
                            });
                        }
                    },
                );
                if let Some(item) = edit {
                    self.tags = item.tags.join(", ");
                    self.draft = Some(item);
                    self.copy = false;
                }
                if let Some(id) = remove
                    && let Some(db) = &mut self.database
                {
                    match db.remove(id) {
                        Ok(()) => {
                            self.thumbnails.retain(|(key, _)| *key != id);
                            self.refresh();
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
            });
        self.show = visible;
        action
    }
}

pub enum Action {
    Open(PathBuf),
    Pick(Option<Box<LibraryItem>>),
    Export(Vec<LibraryItem>),
    Backup,
    Copy(Box<LibraryItem>),
}

pub fn copy_to_library(item: &LibraryItem, directory: &Path) -> io::Result<PathBuf> {
    let extension = match item.format.as_str() {
        "PNG" => "png",
        "JPEG" => "jpg",
        "WebP" => "webp",
        "GIF" => "gif",
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let source = File::open(&item.path)?;
    let metadata = source.metadata()?;
    const LIMIT: u64 = 160 * 1024 * 1024;
    if !metadata.is_file() || metadata.len() > LIMIT || metadata.len() != item.bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "media changed or exceeds copy limit",
        ));
    }
    fs::create_dir_all(directory)?;
    let directory = directory.canonicalize()?;
    let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
    let bytes = io::copy(&mut source.take(item.bytes + 1), &mut temporary)?;
    if bytes != item.bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "media changed while copying",
        ));
    }
    temporary.as_file().sync_all()?;
    inspect(temporary.path(), Some(item.clone()), None)?;
    let filename = item
        .path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("card");
    for suffix in 1..=1000 {
        let name = if suffix == 1 {
            format!("{filename}.{extension}")
        } else {
            format!("{filename} ({suffix}).{extension}")
        };
        let destination = directory.join(name);
        match temporary.persist_noclobber(&destination) {
            Ok(_) => return Ok(destination),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                temporary = error.file
            }
            Err(error) => return Err(error.error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

pub fn inspect(
    path: &Path,
    previous: Option<LibraryItem>,
    project: Option<PathBuf>,
) -> io::Result<LibraryItem> {
    let path = std::fs::canonicalize(path)?;
    let source = image::ImageReader::open(&path)?.with_guessed_format()?;
    let format = match source.format() {
        Some(image::ImageFormat::Png) => "PNG",
        Some(image::ImageFormat::Jpeg) => "JPEG",
        Some(image::ImageFormat::WebP) => "WebP",
        Some(image::ImageFormat::Gif) => "GIF",
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported card format",
            ));
        }
    };
    let (width, height) = source.into_dimensions().map_err(io::Error::other)?;
    if previous
        .as_ref()
        .is_some_and(|item| item.width != width || item.height != height || item.format != format)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "card dimensions or format do not match",
        ));
    }
    let duration_us = if format == "GIF" {
        Some(
            melondae_media::open_animation(&path)
                .map_err(io::Error::other)?
                .duration_us,
        )
    } else {
        melondae_media::open_still(&path).map_err(io::Error::other)?;
        None
    };
    let bytes = std::fs::metadata(&path)?.len();
    Ok(LibraryItem {
        path,
        width,
        height,
        format: format.into(),
        duration_us,
        bytes,
        ..previous.unwrap_or(LibraryItem {
            project,
            ..LibraryItem::default()
        })
    })
}

pub fn export(path: &Path, items: Vec<LibraryItem>) -> io::Result<()> {
    let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    let mut items = items;
    for item in &mut items {
        item.remote_url = None;
    }
    serde_json::to_writer_pretty(file.as_file_mut(), &items)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_copy_preserves_the_original_and_an_existing_destination() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("Luna ñ.png");
        image::RgbaImage::from_pixel(31, 27, image::Rgba([40, 70, 120, 255]))
            .save(&path)
            .unwrap();
        let original = fs::read(&path).unwrap();
        let folder = root.path().join("biblioteca");
        let item = inspect(&path, None, None).unwrap();
        let first = copy_to_library(&item, &folder).unwrap();
        let second = copy_to_library(&item, &folder).unwrap();
        assert_eq!(second.file_name().unwrap(), "Luna ñ (2).png");
        for file in [path, first, second] {
            assert_eq!(fs::read(file).unwrap(), original);
        }
    }
}
