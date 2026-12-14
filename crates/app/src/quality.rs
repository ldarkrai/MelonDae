use eframe::egui::{self, Color32, Key};
use melondae_core::{Adjustments, Dimensions, Resampling};

use crate::{Document, i18n::Language};

#[derive(serde::Deserialize, serde::Serialize)]
pub struct NamedSize {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

impl NamedSize {
    fn dimensions(&self) -> Option<Dimensions> {
        Dimensions::custom(self.width, self.height)
    }

    pub fn valid(&self) -> bool {
        self.dimensions().is_some() && valid_name(&self.name)
    }
}

pub struct Controls {
    width: u32,
    height: u32,
    name: String,
    hex: String,
    last_color: [u8; 4],
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            width: 225,
            height: 350,
            name: String::new(),
            hex: "#FFFFFF".into(),
            last_color: [255; 4],
        }
    }
}

impl Controls {
    pub fn show_dimensions(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        doc: &mut Document,
        presets: &mut Vec<NamedSize>,
    ) -> bool {
        let mut saved = false;
        ui.collapsing(lang.text("custom"), |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut self.width).range(1..=Dimensions::MAX_OUTPUT_SIDE),
                );
                ui.label("×");
                ui.add(
                    egui::DragValue::new(&mut self.height).range(1..=Dimensions::MAX_OUTPUT_SIDE),
                );
            });
            let size = Dimensions::custom(self.width, self.height);
            if size.is_none() {
                ui.label(lang.text("size_limit"));
            }
            if ui
                .add_enabled(size.is_some(), egui::Button::new(lang.text("apply")))
                .clicked()
            {
                doc.edit.custom = size;
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .char_limit(48)
                    .hint_text(lang.text("preset_name")),
            );
            let name = self.name.trim();
            let unique = !presets.iter().any(|p| p.name.eq_ignore_ascii_case(name));
            if ui
                .add_enabled(
                    size.is_some() && unique && valid_name(name) && presets.len() < 64,
                    egui::Button::new(lang.text("save_preset")),
                )
                .clicked()
            {
                presets.push(NamedSize {
                    name: name.to_owned(),
                    width: self.width,
                    height: self.height,
                });
                self.name.clear();
                doc.edit.custom = size;
                saved = true;
            }
        });
        if !presets.is_empty() {
            egui::ComboBox::from_id_salt("named_dimensions")
                .selected_text(lang.text("named_presets"))
                .show_ui(ui, |ui| {
                    for preset in presets.iter() {
                        if ui
                            .selectable_label(
                                doc.edit.custom.is_some() && doc.edit.custom == preset.dimensions(),
                                format!("{} · {}×{}", preset.name, preset.width, preset.height),
                            )
                            .clicked()
                        {
                            doc.edit.custom = preset.dimensions();
                            self.width = preset.width;
                            self.height = preset.height;
                            ui.close();
                        }
                    }
                });
        }
        if let Some(custom) = doc.edit.custom {
            ui.label(format!(
                "{}  {} × {}",
                lang.text("custom"),
                custom.width(),
                custom.height()
            ));
        }
        saved
    }

    pub fn show_border_colors(&mut self, ui: &mut egui::Ui, lang: Language, doc: &mut Document) {
        ui.horizontal(|ui| {
            let rgba = doc.edit.border.rgba;
            if self.last_color != rgba {
                self.hex = hex(rgba);
                self.last_color = rgba;
            }
            let mut fractions = rgba.map(|channel| f32::from(channel) / 255.0);
            if ui
                .color_edit_button_rgba_unmultiplied(&mut fractions)
                .changed()
            {
                doc.edit.border.rgba = fractions.map(|channel| (channel * 255.0).round() as u8);
            }
            let edit = ui
                .add(
                    egui::TextEdit::singleline(&mut self.hex)
                        .desired_width(86.0)
                        .font(egui::TextStyle::Monospace)
                        .char_limit(9),
                )
                .on_hover_text(lang.text("hex_tip"));
            if edit.lost_focus() || (edit.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                if let Some(parsed) = from_hex(&self.hex) {
                    doc.edit.border.rgba = parsed;
                }
                self.hex = hex(doc.edit.border.rgba);
            }
        });
        if !doc.colors.is_empty() {
            ui.label(lang.text("dominant"));
            ui.horizontal_wrapped(|ui| {
                for [r, g, b] in &doc.colors {
                    let rgba = [*r, *g, *b, 255];
                    if swatch(ui, rgba) {
                        doc.edit.border.rgba = rgba;
                    }
                }
            });
        }
        if !doc.recent_colors.is_empty() {
            ui.label(lang.text("recent_colors"));
            ui.horizontal_wrapped(|ui| {
                for &rgba in &doc.recent_colors {
                    if swatch(ui, rgba) {
                        doc.edit.border.rgba = rgba;
                    }
                }
            });
        }
    }
}

pub fn show_adjustments(ui: &mut egui::Ui, lang: Language, document: &mut Document) {
    ui.separator();
    ui.heading(lang.text("adjustments"));
    let a = &mut document.edit.adjustments;
    for (key, value) in [
        ("brightness", &mut a.brightness),
        ("contrast", &mut a.contrast),
        ("saturation", &mut a.saturation),
    ] {
        ui.horizontal(|ui| {
            ui.label(lang.text(key));
            if ui
                .small_button("↺")
                .on_hover_text(lang.text("reset"))
                .clicked()
            {
                *value = 0;
            }
        });
        ui.add(egui::Slider::new(value, -100..=100));
    }
    ui.horizontal(|ui| {
        ui.label(lang.text("sharpness"));
        if ui
            .small_button("↺")
            .on_hover_text(lang.text("reset"))
            .clicked()
        {
            a.sharpness = 0;
        }
    });
    ui.add(egui::Slider::new(&mut a.sharpness, 0..=100));
    if ui.button(lang.text("reset_adjustments")).clicked() {
        *a = Adjustments::default();
    }
    ui.label(lang.text("resampling"));
    let label = |filter| match filter {
        Resampling::Lanczos3 => "Lanczos3",
        Resampling::CatmullRom => "Catmull–Rom",
        Resampling::Bilinear => lang.text("bilinear"),
    };
    egui::ComboBox::from_id_salt("resampling")
        .selected_text(label(document.edit.resampling))
        .show_ui(ui, |ui| {
            for filter in Resampling::ALL {
                ui.selectable_value(&mut document.edit.resampling, filter, label(filter));
            }
        });
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 48 && !name.chars().any(char::is_control)
}

fn swatch(ui: &mut egui::Ui, [r, g, b, a]: [u8; 4]) -> bool {
    ui.add(
        egui::Button::new(" ")
            .min_size(egui::vec2(22.0, 20.0))
            .fill(Color32::from_rgb(r, g, b)),
    )
    .on_hover_text(hex([r, g, b, a]))
    .clicked()
}

fn hex([r, g, b, a]: [u8; 4]) -> String {
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

fn from_hex(value: &str) -> Option<[u8; 4]> {
    let text = value.trim().trim_start_matches('#');
    if !matches!(text.len(), 6 | 8) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let raw = u32::from_str_radix(text, 16).ok()?;
    Some(if text.len() == 6 {
        (raw << 8 | 255).to_be_bytes()
    } else {
        raw.to_be_bytes()
    })
}
