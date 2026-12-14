use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

use eframe::egui;
use melondae_core::{CropPose, Dimensions, Edit};
use melondae_media::{GifBudget, GifLoop, GifOptions, StillOptions};
use serde::{Deserialize, Serialize};

use crate::{i18n::Language, playback::Playback};

pub const LIMIT: usize = 32;
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Geometry,
    Gif,
    Complete,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Self::Geometry => "custom",
            Self::Gif => "profiles",
            Self::Complete => "complete_preset",
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct GifProfile {
    pub options: GifOptions,
    pub budget: GifBudget,
    pub fps: Option<u8>,
}

impl GifProfile {
    pub fn capture(player: &Playback) -> Self {
        Self {
            options: player.settings.gif,
            budget: player.budget,
            fps: player.settings.fps,
        }
    }

    pub fn valid(self) -> bool {
        (32..=256).contains(&self.options.colors)
            && self.options.alpha_threshold > 0
            && self.options.loops != GifLoop::Plays(0)
            && self.fps.is_none_or(|fps| (5..=30).contains(&fps))
            && (32 * 1024 * 1024..=8192 * 1024 * 1024).contains(&self.budget.spool_bytes)
            && self.budget.target_bytes.is_none_or(|bytes| {
                (1000..=1_000_000_000).contains(&bytes) && bytes.is_multiple_of(1000)
            })
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum Profile {
    Geometry(Dimensions),
    Gif(GifProfile),
    Complete {
        edit: Edit,
        still: StillOptions,
        gif: Option<GifProfile>,
    },
}

impl Profile {
    fn kind(self) -> Kind {
        match self {
            Self::Geometry(_) => Kind::Geometry,
            Self::Gif(_) => Kind::Gif,
            Self::Complete { .. } => Kind::Complete,
        }
    }

    pub fn gif(self) -> Option<GifProfile> {
        match self {
            Self::Geometry(_) => None,
            Self::Gif(profile) => Some(profile),
            Self::Complete { gif, .. } => gif,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Preset {
    pub name: String,
    pub profile: Profile,
}

impl Preset {
    pub fn valid(&self) -> bool {
        valid_name(&self.name)
            && match self.profile {
                Profile::Geometry(size) => {
                    Dimensions::custom(size.width(), size.height()).is_some()
                }
                Profile::Gif(gif) => gif.valid(),
                Profile::Complete { edit, still, gif } => {
                    edit.is_valid()
                        && (1..=100).contains(&still.jpeg_quality)
                        && gif.is_none_or(GifProfile::valid)
                }
            }
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 48 && !name.chars().any(char::is_control)
}

#[derive(Deserialize, Serialize)]
struct Envelope {
    schema: u32,
    preset: Preset,
}

pub fn load(path: &Path) -> io::Result<Preset> {
    let mut data = Vec::new();
    File::open(path)?.take(8193).read_to_end(&mut data)?;
    if data.len() > 8192 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "preset exceeds 8 KiB",
        ));
    }
    let file: Envelope = serde_json::from_slice(&data)?;
    if file.schema != VERSION || !file.preset.valid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid preset or schema",
        ));
    }
    Ok(file.preset)
}

pub fn save(path: &Path, preset: Preset) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(
        temp.as_file_mut(),
        &Envelope {
            schema: VERSION,
            preset,
        },
    )?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

pub enum Action {
    Apply(Profile),
    Import,
    Export(Preset),
    Changed,
}

pub struct Capture {
    pub edit: Edit,
    pub still: StillOptions,
    pub gif: Option<GifProfile>,
}

impl Capture {
    fn profile(&self, kind: Kind) -> Option<Profile> {
        match kind {
            Kind::Geometry => Some(Profile::Geometry(self.edit.dimensions())),
            Kind::Gif => self.gif.map(Profile::Gif),
            Kind::Complete => Some(Profile::Complete {
                edit: Edit {
                    pose: CropPose::default(),
                    ..self.edit
                },
                still: self.still,
                gif: self.gif,
            }),
        }
    }
}

#[derive(Default)]
pub struct Manager {
    pub visible: bool,
    selected: Option<usize>,
    name: String,
    kind: Kind,
}

impl Manager {
    pub fn import(&mut self, presets: &mut Vec<Preset>, preset: Preset) -> bool {
        if presets.len() >= LIMIT
            || presets
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(&preset.name))
        {
            return false;
        }
        self.selected = Some(presets.len());
        self.name.clone_from(&preset.name);
        self.kind = preset.profile.kind();
        presets.push(preset);
        true
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        lang: Language,
        presets: &mut Vec<Preset>,
        capture: Option<&Capture>,
        available: bool,
    ) -> Option<Action> {
        if !self.visible {
            return None;
        }
        let mut action = None;
        let mut visible = self.visible;
        egui::Window::new(lang.text("manage_presets"))
            .id(egui::Id::new("manage-presets"))
            .open(&mut visible)
            .default_width(400.0)
            .show(ctx, |ui| {
                egui::ComboBox::from_id_salt("saved-profiles")
                    .selected_text(
                        self.selected
                            .and_then(|i| presets.get(i))
                            .map_or(lang.text("new_preset"), |p| &p.name),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.selected, None, lang.text("new_preset"));
                        for (i, preset) in presets.iter().enumerate() {
                            if ui
                                .selectable_value(&mut self.selected, Some(i), &preset.name)
                                .changed()
                            {
                                self.name.clone_from(&preset.name);
                                self.kind = preset.profile.kind();
                            }
                        }
                    });
                let selected = self.selected.and_then(|i| presets.get(i)).cloned();
                if let Some(preset) = &selected {
                    ui.label(lang.text(preset.profile.kind().key()));
                } else {
                    egui::ComboBox::from_id_salt("profile-kind")
                        .selected_text(lang.text(self.kind.key()))
                        .show_ui(ui, |ui| {
                            for kind in [Kind::Geometry, Kind::Gif, Kind::Complete] {
                                ui.selectable_value(&mut self.kind, kind, lang.text(kind.key()));
                            }
                        });
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .char_limit(48)
                        .hint_text(lang.text("preset_name")),
                );
                let name = self.name.trim();
                let fresh =
                    valid_name(name) && !presets.iter().any(|p| p.name.eq_ignore_ascii_case(name));
                let profile = capture.and_then(|source| source.profile(self.kind));
                ui.horizontal_wrapped(|ui| {
                    if let (Some(at), Some(preset)) = (self.selected, selected) {
                        if ui
                            .add_enabled(
                                available && capture.is_some(),
                                egui::Button::new(lang.text("apply")),
                            )
                            .clicked()
                        {
                            action = Some(Action::Apply(preset.profile));
                        }
                        if ui
                            .add_enabled(fresh, egui::Button::new(lang.text("rename_preset")))
                            .clicked()
                        {
                            presets[at].name = name.to_owned();
                            action = Some(Action::Changed);
                        }
                        if ui
                            .add_enabled(
                                fresh && presets.len() < LIMIT,
                                egui::Button::new(lang.text("clone_preset")),
                            )
                            .clicked()
                        {
                            presets.push(Preset {
                                name: name.to_owned(),
                                profile: preset.profile,
                            });
                            self.selected = Some(presets.len() - 1);
                            action = Some(Action::Changed);
                        }
                        if let Some(profile) = profile
                            && ui.button(lang.text("replace_preset")).clicked()
                        {
                            presets[at].profile = profile;
                            action = Some(Action::Changed);
                        }
                        if ui.button(lang.text("remove")).clicked() {
                            presets.remove(at);
                            self.selected = None;
                            action = Some(Action::Changed);
                        }
                        if ui
                            .add_enabled(available, egui::Button::new(lang.text("export")))
                            .clicked()
                        {
                            action = Some(Action::Export(preset));
                        }
                    } else if let Some(profile) = profile
                        && ui
                            .add_enabled(
                                fresh && presets.len() < LIMIT,
                                egui::Button::new(lang.text("save_preset")),
                            )
                            .clicked()
                    {
                        presets.push(Preset {
                            name: name.to_owned(),
                            profile,
                        });
                        self.selected = Some(presets.len() - 1);
                        action = Some(Action::Changed);
                    }
                    if ui
                        .add_enabled(
                            available && presets.len() < LIMIT,
                            egui::Button::new(lang.text("import_preset")),
                        )
                        .clicked()
                    {
                        action = Some(Action::Import);
                    }
                });
            });
        self.visible = visible;
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_preset_roundtrips_without_clobbering_and_rejects_invalid_size() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("perfil.json");
        let saved = Preset {
            name: "Arte".into(),
            profile: Profile::Geometry(Dimensions::custom(508, 342).unwrap()),
        };
        save(&path, saved.clone()).unwrap();
        assert!(save(&path, saved).is_err());
        assert!(
            matches!(load(&path).unwrap().profile, Profile::Geometry(size) if size.width() == 508)
        );
        std::fs::write(&path, br#"{"schema":1,"preset":{"name":"Arte","profile":{"Geometry":{"width":0,"height":342}}}}"#).unwrap();
        assert!(load(&path).is_err());
    }
}
