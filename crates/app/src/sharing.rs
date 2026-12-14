use std::path::{Path, PathBuf};

use eframe::egui;
use zeroize::{Zeroize, Zeroizing};

use crate::{
    credentials::{self, Token},
    i18n::Language,
    image_chest::{self as chest, Control, Outcome, Request, Upload, Visibility},
};

#[derive(Default)]
pub struct Panel {
    visible: bool,
    loaded_credentials: bool,
    token: Option<Token>,
    edit_token: Zeroizing<String>,
    remember: bool,
    export: Option<(PathBuf, u64)>,
    visibility: Visibility,
    nsfw: bool,
    character: String,
    direct: String,
    post: Option<String>,
    activity: Option<(Control, u64)>,
    status: Option<(&'static str, String)>,
    gallery: crate::gallery_panel::Panel,
    galleries: bool,
    gallery_work: bool,
}

impl Panel {
    pub fn open(&mut self, export: Option<(PathBuf, u64)>) {
        self.visible = true;
        self.galleries = false;
        if !self.loaded_credentials {
            self.loaded_credentials = true;
            match credentials::load() {
                Ok(token) => self.token = token,
                Err(_) => self.status = Some(("chest_vault_error", String::new())),
            }
        }
        if let Some(export) = export
            && self.export.as_ref() != Some(&export)
        {
            self.export = Some(export);
            self.direct.clear();
            self.post = None;
        }
    }

    pub fn open_gallery(&mut self) {
        self.open(None);
        self.galleries = true;
    }

    pub fn prepare(&mut self, request: Request) -> Option<Work> {
        let token = self.token.clone()?;
        self.gallery_work = matches!(request, Request::Gallery(_));
        if self.gallery_work {
            self.gallery.started();
        }
        let bytes = match &request {
            Request::Verify | Request::Gallery(_) => 0,
            Request::Upload(file) => file.bytes,
        };
        let control = Control::default();
        self.activity = Some((control.clone(), bytes));
        self.status = None;
        Some(Work {
            token,
            request,
            control,
        })
    }

    pub fn take_open_media(&mut self) -> Option<String> {
        let url = self.gallery.take_open_media()?;
        self.visible = false;
        Some(url)
    }

    pub fn finish(
        &mut self,
        result: Result<Outcome, chest::Error>,
        data: Option<&Path>,
        ctx: &egui::Context,
    ) {
        self.activity = None;
        let gallery_work = std::mem::take(&mut self.gallery_work);
        self.status = Some(match result {
            Ok(Outcome::Gallery(outcome)) => {
                self.gallery.finish(outcome, data, ctx);
                return;
            }
            Err(error) if gallery_work => {
                self.gallery.failed(error);
                return;
            }
            Ok(Outcome::Verified) => ("chest_verified", String::new()),
            Ok(Outcome::Uploaded { direct, post }) => {
                self.direct = direct.unwrap_or_default();
                self.post = Some(post);
                ("chest_uploaded", String::new())
            }
            Err(error) => {
                let detail = match error {
                    chest::Error::RateLimited(Some(delay)) => {
                        format!("Retry-After {} s", delay.as_secs())
                    }
                    chest::Error::Http(status) => status.to_string(),
                    _ => error.to_string(),
                };
                (error.key(), detail)
            }
        });
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        lang: Language,
        available: bool,
        data: Option<&Path>,
    ) -> Option<Work> {
        if !self.visible {
            self.gallery.pause_thumbnails();
            return None;
        }
        let galleries = self.galleries;
        let available_size = ctx.content_rect().size() - egui::vec2(24.0, 64.0);
        let size = if galleries {
            available_size.max(egui::vec2(320.0, 210.0))
        } else {
            egui::vec2(460.0, 430.0).min(available_size)
        };
        let mut visible = self.visible;
        let mut request = None;
        egui::Window::new(lang.text(if galleries {
            "gallery_workspace"
        } else {
            "chest_mudae"
        }))
        .id(egui::Id::new(if galleries {
            "gallery-workspace"
        } else {
            "sharing"
        }))
        .open(&mut visible)
        .default_size(size)
        .max_size(available_size.max(egui::vec2(320.0, 210.0)))
        .vscroll(!galleries)
        .show(ctx, |ui| {
            if galleries {
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(available, |ui| {
                        ui.menu_button(lang.text("chest_credential"), |ui| {
                            self.credentials_ui(ui, lang);
                            if ui
                                .add_enabled(
                                    self.token.is_some(),
                                    egui::Button::new(lang.text("chest_test")),
                                )
                                .clicked()
                            {
                                request = Some(Request::Verify);
                                ui.close();
                            }
                        });
                    });
                    if ui.button(lang.text("gallery_share_tab")).clicked() {
                        self.galleries = false;
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.galleries, false, lang.text("gallery_share_tab"));
                    ui.selectable_value(&mut self.galleries, true, lang.text("gallery_tab"));
                });
                ui.heading(lang.text("mudae_command"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.character)
                        .hint_text(lang.text("character"))
                        .char_limit(128)
                        .desired_width(350.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.direct)
                        .hint_text(lang.text("chest_direct_link"))
                        .char_limit(2048)
                        .desired_width(350.0),
                );
                let command = chest::command(&self.character, &self.direct);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            command.is_some(),
                            egui::Button::new(lang.text("mudae_copy")),
                        )
                        .clicked()
                        && let Some(command) = &command
                    {
                        ctx.copy_text(command.clone());
                    }
                    if let Some(post) = &self.post
                        && ui.button(lang.text("chest_copy_post")).clicked()
                    {
                        ctx.copy_text(post.clone());
                    }
                });
                if let Some(command) = &command {
                    ui.add(egui::Label::new(egui::RichText::new(command).monospace()).truncate())
                        .on_hover_text(command);
                } else if !self.character.is_empty() && !self.direct.is_empty() {
                    ui.weak(lang.text("mudae_invalid"));
                }
                ui.weak(lang.text("mudae_beta"));
                ui.separator();
            }
            if !galleries {
                ui.heading("Image Chest");
                ui.add_enabled_ui(available, |ui| {
                    ui.collapsing(lang.text("chest_credential"), |ui| {
                        self.credentials_ui(ui, lang)
                    });
                    if ui
                        .add_enabled(
                            self.token.is_some(),
                            egui::Button::new(lang.text("chest_test")),
                        )
                        .clicked()
                    {
                        request = Some(Request::Verify);
                    }
                    if let Some((path, bytes)) = &self.export {
                        let name = path
                            .file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy();
                        ui.label(format!("{name} · {bytes} B"))
                            .on_hover_text(path.display().to_string());
                        egui::ComboBox::from_id_salt("site-visibility")
                            .selected_text(lang.text(self.visibility.key()))
                            .show_ui(ui, |ui| {
                                for mode in
                                    [Visibility::Hidden, Visibility::Public, Visibility::Secret]
                                {
                                    ui.selectable_value(
                                        &mut self.visibility,
                                        mode,
                                        lang.text(mode.key()),
                                    );
                                }
                            });
                        ui.checkbox(&mut self.nsfw, lang.text("chest_nsfw"));
                        ui.weak(lang.text("chest_consent"));
                        let permitted = *bytes <= chest::MAX_FILE_BYTES;
                        if !permitted {
                            ui.label(lang.text("chest_local_limit"));
                        }
                        if ui
                            .add_enabled(
                                permitted && self.token.is_some(),
                                egui::Button::new(lang.text("chest_upload")),
                            )
                            .clicked()
                        {
                            request = Some(Request::Upload(Upload {
                                path: path.clone(),
                                bytes: *bytes,
                                visibility: self.visibility,
                                nsfw: self.nsfw,
                            }));
                        }
                    } else {
                        ui.weak(lang.text("chest_export_required"));
                    }
                });
            }
            if let Some((control, bytes)) = &self.activity {
                let bytes = (*bytes).max(control.total());
                if bytes > 0 {
                    let sent = control.sent().min(bytes);
                    let progress = sent as f32 / bytes as f32;
                    ui.add(egui::ProgressBar::new(progress).text(format!("{sent} / {bytes} B")));
                } else {
                    ui.spinner();
                }
                if ui.button(lang.text("cancel")).clicked() {
                    control.cancel.cancel();
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
            }
            if let Some((key, detail)) = &self.status {
                ui.label(lang.status_text(key, detail).as_ref())
                    .on_hover_text(detail);
            }
            if galleries {
                ui.separator();
                if self.token.is_some() {
                    if let Some(action) = self.gallery.show(
                        ui,
                        frame,
                        lang,
                        available,
                        data,
                        self.export.as_ref().map(|(path, _)| path.as_path()),
                    ) {
                        request = Some(Request::Gallery(action));
                    }
                } else {
                    ui.label(lang.text("gallery_token_required"));
                }
            }
        });
        self.visible = visible;
        if !visible {
            self.edit_token.zeroize();
        }
        if !visible || !self.galleries {
            self.gallery.pause_thumbnails();
        }
        request.and_then(|request| self.prepare(request))
    }

    fn credentials_ui(&mut self, ui: &mut egui::Ui, lang: Language) {
        ui.add(
            egui::TextEdit::singleline(&mut *self.edit_token)
                .password(true)
                .hint_text(lang.text("chest_token"))
                .char_limit(2048)
                .desired_width(320.0),
        );
        #[cfg(windows)]
        ui.checkbox(&mut self.remember, lang.text("chest_remember"));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.edit_token.is_empty(),
                    egui::Button::new(lang.text("chest_use_token")),
                )
                .clicked()
            {
                let token = Token::parse(&self.edit_token);
                self.edit_token.zeroize();
                if let Some(token) = token {
                    self.status = if self.remember && credentials::store(&token).is_err() {
                        Some(("chest_vault_error", String::new()))
                    } else {
                        Some(("chest_token_ready", String::new()))
                    };
                    self.token = Some(token);
                    self.gallery = Default::default();
                } else {
                    self.status = Some(("chest_auth_error", String::new()));
                }
            }
            if ui.button(lang.text("chest_forget")).clicked() {
                self.token = None;
                self.gallery = Default::default();
                self.edit_token.zeroize();
                self.status = credentials::forget()
                    .err()
                    .map(|_| ("chest_vault_error", String::new()));
            }
        });
    }
}

pub struct Work {
    pub token: Token,
    pub request: Request,
    pub control: Control,
}
