use eframe::egui::{self, Color32};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Melon,
}

impl Theme {
    pub fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Melon => "melon",
        }
    }

    pub fn apply(self, ctx: &egui::Context) {
        let (mut visuals, bg, panel, text, accent, selected) = match self {
            Self::Dark => (
                egui::Visuals::dark(),
                [23, 26, 30],
                [37, 42, 48],
                [242, 244, 245],
                [123, 210, 165],
                [34, 79, 63],
            ),
            Self::Light => (
                egui::Visuals::light(),
                [245, 246, 247],
                [255, 255, 255],
                [32, 36, 42],
                [13, 105, 74],
                [195, 231, 216],
            ),
            Self::Melon => (
                egui::Visuals::dark(),
                [20, 37, 29],
                [32, 57, 43],
                [247, 244, 239],
                [120, 198, 138],
                [47, 86, 63],
            ),
        };
        let color = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
        visuals.panel_fill = color(bg);
        visuals.window_fill = color(panel);
        visuals.extreme_bg_color = color(panel);
        visuals.override_text_color = Some(color(text));
        visuals.hyperlink_color = color(accent);
        visuals.selection.bg_fill = color(selected);
        visuals.selection.stroke.color = color(accent);
        visuals.error_fg_color = color(if self == Self::Light {
            [155, 36, 36]
        } else {
            [255, 137, 137]
        });
        visuals.warn_fg_color = color(if self == Self::Light {
            [106, 76, 24]
        } else {
            [245, 201, 115]
        });
        ctx.set_visuals(visuals);
        ctx.style_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
        });
    }
}
