use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use eframe::egui;

use crate::{
    gallery_browser::{Action, Browser},
    i18n::Language,
    image_chest::{
        Error, Visibility,
        gallery::{self, Batch, Cursor, Outcome, Post, Request, Settings, Summary, Target},
    },
};

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Notes {
    character: String,
    tags: String,
}

#[derive(Default, PartialEq, Eq, Copy, Clone)]
enum Section {
    #[default]
    Pictures,
    Post,
    Mudae,
}

#[derive(Default)]
pub struct Panel {
    posts: Vec<Summary>,
    next: Option<Cursor>,
    listed: bool,
    query: String,
    local_tags: HashMap<String, String>,
    active: Option<String>,
    post: Option<Post>,
    settings: Settings,
    creating: bool,
    notes: Notes,
    files: Vec<PathBuf>,
    reconcile: bool,
    browser: Browser,
    section: Section,
    links_per_command: u16,
    commands: Option<Vec<String>>,
    remove: Option<(String, String)>,
    preview: Option<(String, egui::TextureHandle)>,
    report: Option<(usize, usize)>,
    status: Option<(&'static str, String)>,
    open_media: Option<String>,
}

impl Panel {
    pub fn pause_thumbnails(&self) {
        self.browser.pause();
    }

    pub fn take_open_media(&mut self) -> Option<String> {
        self.open_media.take()
    }

    pub fn started(&mut self) {
        self.status = None;
        self.report = None;
    }

    pub fn finish(&mut self, outcome: Outcome, data: Option<&Path>, ctx: &egui::Context) {
        match outcome {
            Outcome::Page(page) => {
                if page.first {
                    self.posts.clear();
                    self.local_tags.clear();
                }
                if let Some(dir) = data {
                    for post in &page.posts {
                        if let Ok(Some(notes)) =
                            melondae_storage::load_settings::<Notes>(&note_path(dir, &post.id))
                        {
                            self.local_tags.insert(post.id.clone(), notes.tags);
                        }
                    }
                }
                let mut existing: HashSet<_> =
                    self.posts.iter().map(|post| post.id.clone()).collect();
                self.posts.extend(
                    page.posts
                        .into_iter()
                        .filter(|post| existing.insert(post.id.clone())),
                );
                self.next = page.next;
                self.listed = true;
            }
            Outcome::Open(post) => self.set_post(post.id.clone(), Some(post), data),
            Outcome::Picked(files) => self.stage(files),
            Outcome::Preview { name, pixels } => {
                let size = [pixels.width() as usize, pixels.height() as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw());
                self.preview = Some((
                    name,
                    ctx.load_texture("image-chest-preview", image, egui::TextureOptions::LINEAR),
                ));
            }
            Outcome::Changed { id, post } => {
                self.set_post(id, post, data);
                self.status = Some((
                    if self.post.is_some() {
                        "gallery_saved"
                    } else {
                        "gallery_verify_change"
                    },
                    String::new(),
                ));
            }
            Outcome::Batch(batch) => self.finish_batch(batch, data),
        }
    }

    pub fn failed(&mut self, error: Error) {
        if matches!(error, Error::Uncertain) {
            self.status = Some(("gallery_uncertain", String::new()));
        } else {
            let detail = if let Error::Http(status) = error {
                status.to_string()
            } else {
                error.to_string()
            };
            self.status = Some((error.key(), detail));
        }
    }

    fn finish_batch(&mut self, batch: Batch, data: Option<&Path>) {
        self.report = Some((batch.confirmed, batch.total));
        self.files.drain(..batch.confirmed.min(self.files.len()));
        if let Some(id) = batch.id {
            let new_title = self.creating.then(|| self.settings.title.clone());
            self.set_post(id.clone(), batch.post, data);
            if let Some(title) = new_title
                && !self.posts.iter().any(|post| post.id == id)
            {
                self.posts.insert(0, Summary { id, title });
            }
        }
        if let Some(error) = batch.error {
            // The remaining files may contain an already-deposited batch. Keep the list visible.
            self.reconcile = matches!(error, Error::Uncertain);
            self.failed(error);
        } else if self.post.is_none() {
            self.status = Some(("gallery_verify_change", String::new()));
        }
    }

    fn set_post(&mut self, id: String, post: Option<Post>, data: Option<&Path>) {
        let same_post = self.active.as_deref() == Some(&id);
        if !same_post {
            self.section = Section::Pictures;
            self.notes = data
                .and_then(|dir| {
                    melondae_storage::load_settings(&note_path(dir, &id))
                        .ok()
                        .flatten()
                })
                .unwrap_or_default();
        }
        self.browser.load(
            post.as_ref().map_or(&[], |post| post.pictures.as_slice()),
            same_post,
        );
        self.creating = false;
        if let Some(post) = &post {
            self.settings = post.settings.clone();
            if self.notes.character.trim().is_empty() {
                self.notes.character = post.settings.title.clone();
            }
            if let Some(summary) = self.posts.iter_mut().find(|summary| summary.id == id) {
                summary.title = post.settings.title.clone();
            }
        }
        self.active = Some(id);
        self.post = post;
        self.commands = None;
    }

    fn stage(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        let mut seen: HashSet<_> = self.files.iter().cloned().collect();
        self.files
            .extend(files.into_iter().filter(|path| seen.insert(path.clone())));
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        frame: &eframe::Frame,
        lang: Language,
        ready: bool,
        data: Option<&Path>,
        last_export: Option<&Path>,
    ) -> Option<Request> {
        if let Some((done, total)) = self.report {
            ui.label(format!(
                "{} {done}/{total}",
                lang.text("gallery_uploaded_count")
            ));
        }
        if let Some((key, detail)) = &self.status {
            ui.label(lang.status_text(key, detail).as_ref())
                .on_hover_text(detail);
        }
        let mut request = None;
        ui.add_enabled_ui(ready, |ui| {
            if ui.available_width() >= 690.0 {
                ui.horizontal_top(|ui| {
                    let height = ui.available_height().max(160.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(188.0, height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(188.0);
                            merge(&mut request, self.navigation(ui, lang, false));
                        },
                    );
                    ui.separator();
                    ui.vertical(|ui| {
                        merge(
                            &mut request,
                            self.workspace(ui, frame, lang, data, last_export),
                        )
                    });
                });
            } else {
                merge(&mut request, self.navigation(ui, lang, true));
                ui.separator();
                merge(
                    &mut request,
                    self.workspace(ui, frame, lang, data, last_export),
                );
            }
        });
        if ready
            && let Some((id, name)) = self.remove.clone()
            && let Some(post) = &self.post
        {
            let modal =
                egui::Modal::new(egui::Id::new("image-chest-remove-file")).show(ui.ctx(), |ui| {
                    ui.heading(lang.text("gallery_remove_title"));
                    ui.label(name);
                    ui.label(lang.text("gallery_remove_explain"));
                    if post.pictures.len() == 1 {
                        ui.label(lang.text("gallery_last_picture"));
                    }
                    ui.horizontal(|ui| {
                        if ui.button(lang.text("cancel")).clicked() {
                            ui.close();
                        }
                        if ui.button(lang.text("gallery_remove_accept")).clicked() {
                            request = Some(Request::Remove {
                                post: post.id.clone(),
                                file: id,
                            });
                            ui.close();
                        }
                    });
                });
            if modal.should_close() {
                self.remove = None;
            }
        }
        if let Some((name, texture)) = &self.preview {
            let modal =
                egui::Modal::new(egui::Id::new("image-chest-photo-preview")).show(ui.ctx(), |ui| {
                    ui.label(name);
                    let bound = ui.ctx().content_rect().size() * 0.65;
                    ui.add(egui::Image::new(texture).max_size(bound));
                    if ui.button(lang.text("close")).clicked() {
                        ui.close();
                    }
                });
            if modal.should_close() {
                self.preview = None;
            }
        }
        request
    }

    fn navigation(&mut self, ui: &mut egui::Ui, lang: Language, compact: bool) -> Option<Request> {
        let mut request = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(lang.text(if self.listed {
                    "gallery_reload_posts"
                } else {
                    "gallery_list"
                }))
                .clicked()
            {
                request = Some(Request::List(None));
            }
            if ui.button(lang.text("gallery_new")).clicked() {
                self.active = None;
                self.post = None;
                self.creating = true;
                self.section = Section::Post;
                self.settings = Settings::default();
                self.commands = None;
                self.browser.load(&[], false);
            }
            if compact && self.listed && !self.posts.is_empty() {
                egui::ComboBox::from_id_salt("gallery-directory-picker")
                    .selected_text(lang.text("gallery_choose_post"))
                    .show_ui(ui, |ui| {
                        merge(&mut request, self.post_index(ui, lang, true))
                    });
            }
        });
        if self.listed {
            if self.posts.is_empty() {
                ui.weak(lang.text("gallery_empty"));
            } else if !compact {
                ui.add_space(4.0);
                merge(&mut request, self.post_index(ui, lang, false));
            }
        }
        request
    }

    fn post_index(&mut self, ui: &mut egui::Ui, lang: Language, compact: bool) -> Option<Request> {
        let mut request = None;
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text(lang.text("gallery_filter"))
                .char_limit(160)
                .desired_width(172.0),
        );
        let query = self.query.trim().to_lowercase();
        let posts: Vec<_> = self
            .posts
            .iter()
            .filter(|post| {
                query.is_empty()
                    || post.title.to_lowercase().contains(&query)
                    || self
                        .local_tags
                        .get(&post.id)
                        .is_some_and(|tags| tags.to_lowercase().contains(&query))
            })
            .collect();
        let rows = egui::ScrollArea::vertical().id_salt("gallery-directories");
        let height = if compact {
            190.0
        } else {
            (ui.available_height() - 42.0).max(50.0)
        };
        rows.max_height(height)
            .show_rows(ui, 25.0, posts.len(), |ui, rows| {
                for i in rows {
                    let post = posts[i];
                    let label = egui::Button::selectable(
                        self.active.as_deref() == Some(&post.id),
                        &post.title,
                    )
                    .truncate();
                    let response = ui
                        .add_sized([ui.available_width(), 25.0], label)
                        .on_hover_text(&post.title);
                    if response.clicked() {
                        request = Some(Request::Open(post.id.clone()));
                        if compact {
                            ui.close();
                        }
                    }
                }
            });
        if posts.is_empty() {
            ui.weak(lang.text("gallery_no_matches"));
        }
        if let Some(next) = &self.next
            && ui.button(lang.text("gallery_more")).clicked()
        {
            request = Some(Request::List(Some(next.clone())));
            if compact {
                ui.close();
            }
        }
        request
    }

    fn workspace(
        &mut self,
        ui: &mut egui::Ui,
        frame: &eframe::Frame,
        lang: Language,
        data: Option<&Path>,
        last_export: Option<&Path>,
    ) -> Option<Request> {
        if !self.creating && self.active.is_none() {
            self.browser.pause();
            ui.heading(lang.text("gallery_tab"));
            ui.label(lang.text(if self.listed {
                "gallery_choose_hint"
            } else {
                "gallery_load_hint"
            }));
            return None;
        }
        let heading = if self.creating {
            lang.text("gallery_new")
        } else if self.settings.title.trim().is_empty() {
            self.active.as_deref().unwrap_or_default()
        } else {
            self.settings.title.as_str()
        };
        ui.add(egui::Label::new(egui::RichText::new(heading).heading()).truncate())
            .on_hover_text(heading);

        let mut request = None;
        if let Some(id) = &self.active {
            let before = self.section;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(
                    &mut self.section,
                    Section::Pictures,
                    lang.text("gallery_pictures"),
                );
                ui.selectable_value(
                    &mut self.section,
                    Section::Post,
                    lang.text("gallery_post_tab"),
                );
                ui.selectable_value(&mut self.section, Section::Mudae, "Mudae");
                ui.menu_button(lang.text("gallery_post_actions"), |ui| {
                    if ui.button(lang.text("gallery_refresh")).clicked() {
                        request = Some(Request::Open(id.clone()));
                        ui.close();
                    }
                    ui.hyperlink_to(lang.text("gallery_site"), gallery::post_url(id));
                });
            });
            if before != self.section {
                self.commands = None;
            }
        }
        ui.add_space(4.0);
        if !self.creating && self.section == Section::Pictures {
            merge(&mut request, self.pictures_ui(ui, lang));
        } else {
            self.browser.pause();
            egui::ScrollArea::vertical()
                .id_salt("gallery-workspace-settings")
                .auto_shrink([false, false])
                .max_height(ui.available_height().max(55.0))
                .show(ui, |ui| match self.section {
                    Section::Pictures | Section::Post => {
                        if self.creating || self.post.is_some() {
                            self.edit_settings(ui, lang);
                        }
                        if let Some(post) = &self.post
                            && ui
                                .add_enabled(
                                    self.settings != post.settings,
                                    egui::Button::new(lang.text("gallery_save_remote")),
                                )
                                .clicked()
                        {
                            request = Some(Request::Update(post.id.clone(), self.settings.clone()));
                        }
                        ui.separator();
                        merge(&mut request, self.upload_ui(ui, frame, lang, last_export));
                        if self.post.is_some() {
                            self.tags_ui(ui, lang, data);
                        }
                    }
                    Section::Mudae => self.commands_ui(ui, lang, data),
                });
        }
        request
    }

    fn edit_settings(&mut self, ui: &mut egui::Ui, lang: Language) {
        ui.label(lang.text("gallery_title"));
        ui.add(egui::TextEdit::singleline(&mut self.settings.title).char_limit(160));
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("gallery-privacy")
                .selected_text(lang.text(self.settings.visibility.key()))
                .show_ui(ui, |ui| {
                    for mode in [Visibility::Hidden, Visibility::Public, Visibility::Secret] {
                        ui.selectable_value(
                            &mut self.settings.visibility,
                            mode,
                            lang.text(mode.key()),
                        );
                    }
                });
            ui.checkbox(&mut self.settings.nsfw, lang.text("chest_nsfw"));
        });
    }

    fn upload_ui(
        &mut self,
        ui: &mut egui::Ui,
        frame: &eframe::Frame,
        lang: Language,
        last_export: Option<&Path>,
    ) -> Option<Request> {
        let mut request = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.reconcile,
                    egui::Button::new(lang.text("gallery_pick")),
                )
                .clicked()
            {
                request = Some(Request::Pick(
                    rfd::FileDialog::new()
                        .set_parent(frame)
                        .set_title(lang.text("gallery_pick"))
                        .add_filter(
                            lang.text("gallery_image_files"),
                            &["jpg", "jpeg", "png", "gif", "webp"],
                        ),
                ));
            }
            if let Some(last) = last_export
                && ui
                    .add_enabled(
                        !self.reconcile,
                        egui::Button::new(lang.text("gallery_last_export")),
                    )
                    .clicked()
            {
                self.stage([last.to_owned()]);
            }
            if (!self.files.is_empty() || self.reconcile)
                && ui.button(lang.text("gallery_clear_files")).clicked()
            {
                self.files.clear();
                self.reconcile = false;
            }
        });
        if self.reconcile {
            ui.label(lang.text("gallery_upload_review"));
        }
        if self.files.is_empty() {
            return request;
        }
        egui::CollapsingHeader::new(format!(
            "{} ({})",
            lang.text("gallery_staged"),
            self.files.len()
        ))
        .show(ui, |ui| {
            let mut discard = None;
            egui::ScrollArea::vertical()
                .id_salt("gallery-staging")
                .max_height(115.0)
                .show(ui, |ui| {
                    for (i, file) in self.files.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !self.reconcile,
                                    egui::Button::new(lang.text("gallery_unstage")),
                                )
                                .clicked()
                            {
                                discard = Some(i);
                            }
                            ui.label(
                                file.file_name()
                                    .unwrap_or(file.as_os_str())
                                    .to_string_lossy(),
                            );
                        });
                    }
                });
            if let Some(i) = discard {
                self.files.remove(i);
            }
        });
        let target = if self.creating && !self.settings.title.trim().is_empty() {
            Some(Target::New(self.settings.clone()))
        } else {
            self.active.clone().map(Target::Existing)
        };
        ui.weak(lang.text("gallery_upload_explain"));
        if ui
            .add_enabled(
                !self.reconcile && !self.files.is_empty() && target.is_some(),
                egui::Button::new(lang.text(if self.creating {
                    "gallery_create_upload"
                } else {
                    "gallery_add_upload"
                })),
            )
            .clicked()
            && let Some(target) = target
        {
            request = Some(Request::Upload {
                target,
                files: self.files.clone(),
            });
        }
        request
    }

    fn tags_ui(&mut self, ui: &mut egui::Ui, lang: Language, data: Option<&Path>) {
        ui.separator();
        ui.label(lang.text("gallery_local_tags"));
        ui.add(egui::TextEdit::singleline(&mut self.notes.tags).char_limit(1024));
        ui.weak(lang.text("gallery_tags_note"));
        self.save_notes_ui(ui, lang, data);
    }

    fn save_notes_ui(&mut self, ui: &mut egui::Ui, lang: Language, data: Option<&Path>) {
        if let (Some(data), Some(id)) = (data, &self.active)
            && ui.button(lang.text("gallery_save_notes")).clicked()
        {
            let path = note_path(data, id);
            let saved = melondae_storage::load_settings::<Notes>(&path).is_ok()
                && melondae_storage::save_settings(&path, &self.notes).is_ok();
            if saved {
                self.local_tags.insert(id.clone(), self.notes.tags.clone());
            }
            self.status = Some((
                if saved { "gallery_notes_saved" } else { "io" },
                String::new(),
            ));
        }
    }

    fn pictures_ui(&mut self, ui: &mut egui::Ui, lang: Language) -> Option<Request> {
        let Some(post) = &self.post else {
            self.browser.pause();
            ui.label(lang.text("gallery_verify_change"));
            return None;
        };
        match self.browser.show(ui, lang, &post.pictures)? {
            Action::Preview(i) => {
                let picture = &post.pictures[i];
                Some(Request::Preview {
                    name: picture.name.clone(),
                    url: picture.url.clone()?,
                })
            }
            Action::Edit(i) => {
                self.open_media = post.pictures[i].url.clone();
                None
            }
            Action::Copy(i) => {
                if let Some(url) = &post.pictures[i].url {
                    ui.ctx().copy_text(url.clone());
                    self.status = Some(("gallery_link_copied", String::new()));
                }
                None
            }
            Action::Remove(i) => {
                let picture = &post.pictures[i];
                self.remove = Some((picture.id.clone(), picture.name.clone()));
                None
            }
        }
    }

    fn commands_ui(&mut self, ui: &mut egui::Ui, lang: Language, data: Option<&Path>) {
        ui.label(lang.text("gallery_mudae_name"));
        if ui
            .add(egui::TextEdit::singleline(&mut self.notes.character).char_limit(128))
            .changed()
        {
            self.commands = None;
        }
        self.save_notes_ui(ui, lang, data);
        let Some(post) = self.post.as_ref() else {
            return;
        };
        ui.weak(lang.text(if self.browser.has_selection() {
            "gallery_mudae_selection"
        } else {
            "gallery_mudae_all"
        }));
        if self.links_per_command == 0 {
            self.links_per_command = 10;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.text("gallery_links_per_command"));
            if ui
                .add(egui::DragValue::new(&mut self.links_per_command).range(1..=50))
                .changed()
            {
                self.commands = None;
            }
            if ui.button(lang.text("gallery_make_commands")).clicked() {
                let links = post
                    .pictures
                    .iter()
                    .filter(|picture| self.browser.includes(picture))
                    .filter_map(|picture| picture.url.as_deref());
                self.commands = gallery::commands(
                    &self.notes.character,
                    links,
                    self.links_per_command as usize,
                );
                if self.commands.is_none() {
                    self.status = Some(("gallery_invalid_name", String::new()));
                } else {
                    self.status = None;
                }
            }
        });
        if let Some(commands) = &self.commands {
            if commands.is_empty() {
                ui.label(lang.text("gallery_no_links"));
            }
            for (i, command) in commands.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .button(format!("{} {}", lang.text("gallery_copy_command"), i + 1))
                            .clicked()
                        {
                            ui.ctx().copy_text(command.clone());
                        }
                        ui.label(format!(
                            "{}/{}",
                            command.encode_utf16().count(),
                            gallery::DISCORD_LIMIT
                        ));
                        ui.add(
                            egui::Label::new(egui::RichText::new(command).monospace()).truncate(),
                        )
                        .on_hover_text(command);
                    })
                });
            }
        }
    }
}

fn merge(request: &mut Option<Request>, new: Option<Request>) {
    if new.is_some() {
        *request = new;
    }
}

fn note_path(root: &Path, id: &str) -> PathBuf {
    root.join("image-chest").join(format!("{id}.json"))
}
