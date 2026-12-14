use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{self, Key};
use melondae_core::{
    CropTrack, Dimensions, Motion, OutputFrame, Trim, build_frames, frame_at, gif_timing,
};
use melondae_media::{AnimationSource, Dither, GifBudget, GifLoop, GifOptions};

use crate::{advanced::Advanced, i18n::Language};

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct AnimationSettings {
    pub trim: Trim,
    pub fps: Option<u8>,
    pub gif: GifOptions,
    pub motion: Motion,
}

pub struct Playback {
    pub source: Arc<AnimationSource>,
    pub frame: usize,
    pub settings: AnimationSettings,
    pub checkpoint: AnimationSettings,
    pub export_gif: bool,
    pub raw_frame: bool,
    pub allow_large: bool,
    pub budget: GifBudget,
    pub output_checkpoint: (GifBudget, bool, bool),
    target_kb: u32,
    pub crop: CropTrack,
    pub crop_checkpoint: CropTrack,
    pub advanced: Advanced,
    original: Arc<AnimationSource>,
    next: Option<Instant>,
    last_preview: Option<Instant>,
    play_plan: Vec<OutputFrame>,
    play_cursor: usize,
    summary: Option<(usize, u64, bool)>,
}

impl Playback {
    pub fn new(source: Arc<AnimationSource>) -> Self {
        let settings = AnimationSettings {
            trim: Trim {
                start_us: 0,
                end_us: source.duration_us,
            },
            fps: None,
            gif: GifOptions::default(),
            motion: Motion::default(),
        };
        let mut player = Self {
            original: source.clone(),
            source,
            frame: 0,
            settings,
            checkpoint: settings,
            export_gif: true,
            raw_frame: false,
            allow_large: false,
            budget: GifBudget::default(),
            output_checkpoint: (GifBudget::default(), true, false),
            target_kb: 5000,
            crop: CropTrack::default(),
            crop_checkpoint: CropTrack::default(),
            advanced: Advanced::default(),
            next: None,
            last_preview: None,
            play_plan: Vec::new(),
            play_cursor: 0,
            summary: None,
        };
        player.summarize();
        player
    }

    pub fn frame_plan(&self) -> Option<Vec<OutputFrame>> {
        let frames = match self.advanced.frames.as_ref() {
            Some(list) => list.frames.clone(),
            None => self.base_plan()?,
        };
        self.settings.motion.apply(frames)
    }

    pub fn base_plan(&self) -> Option<Vec<OutputFrame>> {
        build_frames(&self.source.frames, self.settings.trim, self.settings.fps)
    }

    pub fn timestamp(&self) -> u64 {
        self.source.frames[self.frame].source_time_us
    }

    pub fn restore_output(&mut self, budget: GifBudget, gif: bool, raw_frame: bool) {
        self.set_budget(budget);
        self.export_gif = gif;
        self.raw_frame = raw_frame;
        self.output_checkpoint = (budget, gif, raw_frame);
    }

    pub fn set_budget(&mut self, budget: GifBudget) {
        self.budget = budget;
        if let Some(bytes) = budget.target_bytes {
            self.target_kb = (bytes / 1000) as u32;
        }
    }

    pub fn set_source(&mut self, source: Arc<AnimationSource>) {
        let timestamp = self.timestamp();
        self.pause();
        self.source = source;
        self.frame = frame_at(&self.source.frames, timestamp);
        self.summarize();
    }

    pub fn pause(&mut self) {
        self.next = None;
        self.last_preview = None;
        self.play_plan.clear();
    }

    fn bounds(&self) -> (usize, usize) {
        let trim = self.settings.trim;
        (
            frame_at(&self.source.frames, trim.start_us),
            frame_at(&self.source.frames, trim.end_us - 1),
        )
    }

    pub fn summarize(&mut self) {
        self.summary = self.frame_plan().map(|frames| {
            let timing = gif_timing(&frames);
            (frames.len(), timing.duration_us, timing.constrained)
        });
    }

    pub fn advance(&mut self, ctx: &egui::Context, can_decode: bool, light: bool) {
        if ctx.input(|i| i.viewport().minimized == Some(true)) {
            self.pause();
            return;
        }
        if let Some(mut next) = self.next {
            let now = Instant::now();
            let earliest = if light {
                self.last_preview
                    .map(|last| last + Duration::from_millis(100))
            } else {
                None
            };
            let ready = earliest.map_or(next, |limit| next.max(limit));
            if ready <= now {
                if !can_decode {
                    return;
                }
                if self.play_plan.is_empty() {
                    self.pause();
                    return;
                }
                for _ in 0..self.play_plan.len() {
                    self.play_cursor = (self.play_cursor + 1) % self.play_plan.len();
                    let frame = self.play_plan[self.play_cursor];
                    self.frame = frame.source.index as usize;
                    next += Duration::from_micros(frame.duration_us.max(20_000));
                    if next > now {
                        break;
                    }
                }
                if next <= now {
                    next = now + Duration::from_millis(20);
                }
                self.next = Some(next);
                self.last_preview = Some(now);
                ctx.request_repaint_after(if light {
                    (next - now).max(Duration::from_millis(100))
                } else {
                    next - now
                });
            } else {
                ctx.request_repaint_after(ready - now);
            }
        }
    }

    pub fn timeline(&mut self, ui: &mut egui::Ui, lang: Language) {
        let (first, last) = self.bounds();
        let mut toggle = false;
        let mut seek = None;
        ui.horizontal_wrapped(|ui| {
            toggle = ui
                .button(lang.text(if self.next.is_some() { "pause" } else { "play" }))
                .clicked();
            if ui
                .button("|◀")
                .on_hover_text(lang.text("first_frame"))
                .clicked()
            {
                seek = Some(first);
            }
            if ui
                .button("◀")
                .on_hover_text(lang.text("previous_frame"))
                .clicked()
            {
                seek = Some(self.frame.saturating_sub(1).max(first));
            }
            if ui
                .button("▶")
                .on_hover_text(lang.text("next_frame"))
                .clicked()
            {
                seek = Some((self.frame + 1).min(last));
            }
            if ui
                .button("▶|")
                .on_hover_text(lang.text("last_frame"))
                .clicked()
            {
                seek = Some(last);
            }
            let ref_frame = self.source.frames[self.frame];
            ui.label(format!(
                "{:.3} s  ·  {} / {}",
                ref_frame.source_time_us as f64 / 1e6,
                self.frame + 1,
                self.source.frames.len()
            ));
            let response =
                ui.add(egui::Slider::new(&mut self.frame, first..=last).show_value(false));
            if response.changed() {
                seek = Some(self.frame);
            }
            if response.has_focus() && ui.input(|i| i.key_pressed(Key::Space)) {
                toggle = true;
            }
        });
        if let Some(frame) = seek {
            self.pause();
            self.frame = frame;
        }
        if toggle {
            if self.next.is_some() {
                self.pause();
            } else if let Some(plan) = self.frame_plan().filter(|plan| !plan.is_empty()) {
                self.play_cursor = plan
                    .iter()
                    .position(|entry| entry.source.index as usize == self.frame)
                    .unwrap_or(0);
                self.frame = plan[self.play_cursor].source.index as usize;
                self.next = Some(
                    Instant::now()
                        + Duration::from_micros(plan[self.play_cursor].duration_us.max(20_000)),
                );
                self.play_plan = plan;
            }
        }
        let before = self.settings.trim;
        let trim = &mut self.settings.trim;
        ui.add_enabled_ui(self.advanced.frames.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.text("trim_start"));
                time_value(ui, &mut trim.start_us, 0..=trim.end_us.saturating_sub(1));
                ui.label(lang.text("trim_end"));
                time_value(
                    ui,
                    &mut trim.end_us,
                    trim.start_us + 1..=self.source.duration_us,
                );
                ui.label(format!(
                    "{} {:.3} s",
                    lang.text("duration"),
                    (trim.end_us - trim.start_us) as f64 / 1e6
                ));
            })
        });
        if self.settings.trim != before {
            self.pause();
            if self.source.video_is_precise() {
                self.set_source(self.original.clone());
            }
            let (first, last) = self.bounds();
            self.frame = self.frame.clamp(first, last);
            self.summarize();
        }
    }

    pub fn export_controls(&mut self, ui: &mut egui::Ui, lang: Language, size: Dimensions) {
        ui.separator();
        ui.heading(lang.text("animation"));
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.export_gif, true, "GIF");
            ui.selectable_value(&mut self.export_gif, false, lang.text("extract_frame"));
        });
        if !self.export_gif {
            ui.checkbox(&mut self.raw_frame, lang.text("raw_frame"));
            return;
        }
        let before = self.settings.fps;
        let mut original = self.settings.fps.is_none();
        if ui
            .add_enabled(
                self.advanced.frames.is_none(),
                egui::Checkbox::new(&mut original, lang.text("original_fps")),
            )
            .changed()
        {
            self.settings.fps = if original { None } else { Some(20) };
        }
        if let Some(fps) = self.settings.fps.as_mut() {
            ui.add_enabled(
                self.advanced.frames.is_none(),
                egui::Slider::new(fps, 5..=30).text("FPS"),
            );
        }
        ui.add_enabled_ui(self.advanced.frames.is_none(), |ui| {
            egui::ComboBox::from_id_salt("gif_profiles")
                .selected_text(lang.text("profiles"))
                .show_ui(ui, |ui| {
                    for (key, fps, colors) in [
                        ("ultra_light", 10, 64),
                        ("light_profile", 15, 128),
                        ("balanced", 20, 256),
                        ("high_quality", 25, 256),
                        ("max_flow", 30, 256),
                    ] {
                        if ui
                            .selectable_label(
                                self.settings.fps == Some(fps)
                                    && self.settings.gif.colors == colors,
                                format!("{} · {fps} FPS", lang.text(key)),
                            )
                            .clicked()
                        {
                            self.settings.fps = Some(fps);
                            self.settings.gif.colors = colors;
                            ui.close();
                        }
                    }
                })
        });
        let old_motion = self.settings.motion;
        ui.checkbox(&mut self.settings.motion.reverse, lang.text("reverse"));
        ui.checkbox(&mut self.settings.motion.boomerang, lang.text("boomerang"));
        ui.add(
            egui::Slider::new(&mut self.settings.motion.speed_percent, 25..=400)
                .suffix(" %")
                .text(lang.text("speed")),
        );
        if before != self.settings.fps || old_motion != self.settings.motion {
            self.pause();
            self.summarize();
        }
        let options = &mut self.settings.gif;
        ui.add(egui::Slider::new(&mut options.colors, 32..=256).text(lang.text("palette")));
        let dither_key = |dither| match dither {
            Dither::None => "none",
            Dither::Ordered => "ordered",
            Dither::Diffusion => "diffusion",
        };
        ui.label(lang.text("dither"));
        egui::ComboBox::from_id_salt("gif_dither")
            .selected_text(lang.text(dither_key(options.dither)))
            .show_ui(ui, |ui| {
                for dither in [Dither::None, Dither::Ordered, Dither::Diffusion] {
                    ui.selectable_value(&mut options.dither, dither, lang.text(dither_key(dither)));
                }
            });
        let loop_key = |loops| match loops {
            GifLoop::Infinite => "infinite",
            GifLoop::Source => "source_loop",
            GifLoop::Plays(_) => "finite",
        };
        ui.label(lang.text("loop"));
        egui::ComboBox::from_id_salt("gif_loop")
            .selected_text(lang.text(loop_key(options.loops)))
            .show_ui(ui, |ui| {
                for (state, label) in [
                    (GifLoop::Infinite, "infinite"),
                    (GifLoop::Source, "source_loop"),
                    (GifLoop::Plays(1), "finite"),
                ] {
                    if ui
                        .selectable_label(loop_key(options.loops) == label, lang.text(label))
                        .clicked()
                    {
                        options.loops = state;
                        ui.close();
                    }
                }
            });
        if let GifLoop::Plays(n) = &mut options.loops {
            ui.add(egui::DragValue::new(n).range(1..=u16::MAX));
        }
        let mut solid = options.background.is_some();
        if ui
            .checkbox(&mut solid, lang.text("solid_background"))
            .changed()
        {
            options.background = solid.then_some([255; 3]);
        }
        if let Some(rgb) = &mut options.background {
            ui.color_edit_button_srgb(rgb);
        } else {
            ui.add(
                egui::Slider::new(&mut options.alpha_threshold, 1..=255)
                    .text(lang.text("alpha_threshold")),
            );
        }
        if let Some((count, duration, constrained)) = self.summary {
            ui.label(format!(
                "{count} {} · {:.3} s",
                lang.text("frames"),
                duration as f64 / 1e6
            ));
            if constrained {
                ui.weak(lang.text("gif_timing"));
            }
        } else {
            ui.label(lang.text("timeline_limit"));
        }
        if self.settings.trim.end_us - self.settings.trim.start_us > 30_000_000 {
            ui.weak(lang.text("long_gif"));
        }
        if size.width().max(size.height()) > 1024 {
            ui.checkbox(&mut self.allow_large, lang.text("allow_large_gif"));
        } else {
            self.allow_large = false;
        }
        ui.separator();
        let mut target = self.budget.target_bytes.is_some();
        ui.checkbox(&mut target, lang.text("target_size"));
        if target {
            ui.add(
                egui::DragValue::new(&mut self.target_kb)
                    .range(1..=1_000_000)
                    .custom_formatter(|value, _| format!("{:.3}", value / 1000.0))
                    .custom_parser(|text| {
                        text.replace(',', ".")
                            .parse::<f64>()
                            .ok()
                            .filter(|value| value.is_finite())
                            .map(|value| value * 1000.0)
                    })
                    .suffix(" MB"),
            );
            ui.horizontal(|ui| {
                for preset in [2, 5, 10] {
                    if ui.small_button(format!("{preset} MB")).clicked() {
                        self.target_kb = preset * 1000;
                    }
                }
            });
            ui.checkbox(
                &mut self.budget.allow_fps_reduction,
                lang.text("allow_lower_fps"),
            );
        }
        self.budget.target_bytes = target.then_some(u64::from(self.target_kb) * 1000);
        let mut mib = self.budget.spool_bytes / (1024 * 1024);
        ui.label(lang.text("spool_budget"));
        if ui
            .add(
                egui::DragValue::new(&mut mib)
                    .range(32..=8192)
                    .suffix(" MiB"),
            )
            .changed()
        {
            self.budget.spool_bytes = mib * 1024 * 1024;
        }
    }
}

fn time_value(ui: &mut egui::Ui, time: &mut u64, range: std::ops::RangeInclusive<u64>) {
    ui.add(
        egui::DragValue::new(time)
            .range(range)
            .speed(1_000.0)
            .custom_formatter(|value, _| format!("{:.3}", value / 1e6))
            .custom_parser(|text| {
                text.replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .map(|value| value * 1e6)
            })
            .suffix(" s"),
    );
}
