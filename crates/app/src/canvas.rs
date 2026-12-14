use eframe::egui::{self, Color32, Key, Pos2, Rect, Response, Stroke, Vec2, pos2, vec2};
use melondae_core::{CropPose, Edit, Preset};

use crate::{Document, i18n::Language};

#[derive(Default)]
pub struct Canvas {
    result: bool,
    eyedropper: bool,
    pan_tool: bool,
    thirds: bool,
    actual: bool,
    magnification: f32,
    offset: Vec2,
    gesture: Option<(Edit, Option<usize>)>,
}

impl Canvas {
    pub fn showing_source(&self) -> bool {
        !self.result
    }

    pub fn new() -> Self {
        Self {
            magnification: 1.0,
            ..Self::default()
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, document: &mut Document, lang: Language) {
        let compact = ui.available_width() < 500.0;
        ui.horizontal_wrapped(|ui| {
            let source_clicked = ui
                .selectable_value(&mut self.result, false, lang.text("source"))
                .clicked();
            let result_clicked = ui
                .selectable_value(&mut self.result, true, lang.text("result"))
                .clicked();
            if source_clicked || result_clicked {
                self.offset = Vec2::ZERO;
                self.eyedropper = false;
            }
            ui.separator();
            if ui.button(lang.text("fit")).clicked() {
                self.actual = false;
                self.magnification = 1.0;
                self.offset = Vec2::ZERO;
            }
            if ui.button(lang.text("actual")).clicked() {
                self.actual = true;
                self.magnification = 1.0;
                self.offset = Vec2::ZERO;
            }
            let zoom = lang.text("view_zoom");
            let slider = egui::Slider::new(&mut self.magnification, 0.5..=4.0)
                .logarithmic(true)
                .show_value(false);
            if compact {
                ui.add(slider).on_hover_text(zoom);
            } else {
                ui.add(slider.text(zoom));
            }
            if !self.result {
                ui.toggle_value(&mut self.pan_tool, lang.text("pan"));
                ui.toggle_value(&mut self.thirds, lang.text("thirds"));
            }
            if ui
                .toggle_value(&mut self.eyedropper, lang.text("eyedropper"))
                .clicked()
                && self.eyedropper
            {
                self.result = true;
                self.offset = Vec2::ZERO;
            }
        });

        let (viewport, area) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        area.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Other,
                ui.is_enabled(),
                lang.text(if self.result { "result" } else { "crop_canvas" }),
            )
        });
        let painter = ui.painter_at(viewport);
        let surface = ui.visuals().extreme_bg_color;
        painter.rect_filled(viewport, 4.0, surface);
        if viewport.width() < 30.0 || viewport.height() < 30.0 {
            return;
        }

        let (texture, dimensions) = if self.result {
            let Some(preview) = &document.result else {
                egui::Spinner::new().paint_at(
                    ui,
                    viewport
                        .shrink(20.0)
                        .intersect(Rect::from_center_size(viewport.center(), Vec2::splat(22.0))),
                );
                return;
            };
            let size = document.edit.dimensions();
            (preview, vec2(size.width() as f32, size.height() as f32))
        } else {
            let size = document.source.dimensions;
            (
                &document.texture,
                vec2(size.width() as f32, size.height() as f32),
            )
        };

        let move_view = self.pan_tool || ui.input(|input| input.key_down(Key::Space));
        if area.dragged_by(egui::PointerButton::Middle) || (move_view && area.dragged()) {
            self.offset += area.drag_delta();
        }
        let avail = viewport.size() - Vec2::splat(24.0);
        let scale = if self.actual {
            1.0 / ui.pixels_per_point()
        } else {
            (avail.x / dimensions.x).min(avail.y / dimensions.y)
        };
        let rect = Rect::from_center_size(
            viewport.center() + self.offset,
            dimensions * scale * self.magnification,
        );
        checkerboard(&painter, rect, viewport, ui.visuals().dark_mode);
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        if self.result {
            if self.eyedropper && area.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            if self.eyedropper
                && area.clicked()
                && let Some(point) = area
                    .interact_pointer_pos()
                    .filter(|point| rect.contains(*point))
                && let Some(underneath) = document.current_pre_border()
                && let Some(sample) = sample_pixel(underneath, normalized(rect, point))
            {
                document.select_color(sample);
                self.eyedropper = false;
            }
            return;
        }
        self.crop_interaction(ui, &area, rect, document, move_view);
        self.paint_crop(&painter, rect, selection(rect, document.edit, document));
    }

    fn crop_interaction(
        &mut self,
        ui: &egui::Ui,
        area: &Response,
        rect: Rect,
        document: &mut Document,
        move_view: bool,
    ) {
        let source = document.source.dimensions;
        let output = document.edit.dimensions();
        let selected = selection(rect, document.edit, document);
        let pointer = area.interact_pointer_pos().or_else(|| area.hover_pos());
        let corner = pointer.and_then(|pos| {
            corners(selected)
                .iter()
                .position(|pt| pt.distance(pos) < 12.0)
        });
        if (area.hovered() || area.dragged()) && area.dragged_by(egui::PointerButton::Middle) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if area.hovered() {
            ui.ctx().set_cursor_icon(match corner {
                Some(0 | 2) if !move_view => egui::CursorIcon::ResizeNwSe,
                Some(_) if !move_view => egui::CursorIcon::ResizeNeSw,
                _ => egui::CursorIcon::Grab,
            });
        }
        if area.clicked() || area.drag_started_by(egui::PointerButton::Primary) {
            area.request_focus();
        }
        if !move_view && area.drag_started_by(egui::PointerButton::Primary) {
            let start_pos = ui.input(|i| i.pointer.press_origin());
            let start_corner = start_pos.and_then(|p| {
                corners(selected)
                    .iter()
                    .position(|pt| pt.distance(p) < 12.0)
            });
            self.gesture = Some((document.edit, start_corner));
        }
        if let Some((before, which)) = self.gesture {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                document.edit = before;
                self.gesture = None;
                return;
            }
            if let (Some(pos), Some(which)) = (pointer, which) {
                let start = corners(selection(rect, before, document));
                let opposite = start[(which + 2) % 4];
                let diagonal = start[which] - opposite;
                let fraction = (pos - opposite).dot(diagonal) / diagonal.length_sq().max(0.01);
                document.edit.pose = before.pose.zoom_about(
                    before.pose.zoom / f64::from(fraction.max(0.01)),
                    normalized(rect, opposite),
                    source,
                    output,
                );
            } else if let Some(delta) = area.total_drag_delta() {
                document.edit.pose = CropPose {
                    center_x: before.pose.center_x + f64::from(delta.x / rect.width()),
                    center_y: before.pose.center_y + f64::from(delta.y / rect.height()),
                    ..before.pose
                }
                .bounded(source, output);
            }
            if !area.dragged_by(egui::PointerButton::Primary) {
                if !document.track_active() {
                    document.history.record(before, document.edit);
                }
                self.gesture = None;
            }
            return;
        }
        if let Some(pos) = pointer.filter(|pos| area.hovered() && rect.contains(*pos)) {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll != 0.0 {
                let before = document.edit;
                let multiplier = f64::from(scroll.clamp(-240.0, 240.0) / 320.0).exp();
                document.edit.pose = before.pose.zoom_about(
                    before.pose.zoom * multiplier,
                    normalized(rect, pos),
                    source,
                    output,
                );
                if !document.track_active() {
                    document.history.record(before, document.edit);
                }
            }
        }
        if area.has_focus() {
            let before = document.edit;
            ui.input(|input| {
                for (key, preset) in [Key::Num1, Key::Num2, Key::Num3]
                    .into_iter()
                    .zip(Preset::ALL)
                {
                    if input.key_pressed(key) {
                        document.edit.preset = preset;
                        document.edit.custom = None;
                    }
                }
                let dx = i8::from(input.key_pressed(Key::ArrowRight))
                    - i8::from(input.key_pressed(Key::ArrowLeft));
                let dy = i8::from(input.key_pressed(Key::ArrowDown))
                    - i8::from(input.key_pressed(Key::ArrowUp));
                document.edit.pose.center_x += f64::from(dx) / f64::from(source.width()) * 5.0;
                document.edit.pose.center_y += f64::from(dy) / f64::from(source.height()) * 5.0;
            });
            if before != document.edit {
                document.edit.pose = document
                    .edit
                    .pose
                    .bounded(source, document.edit.dimensions());
                if !document.track_active() {
                    document.history.record(before, document.edit);
                }
            }
        }
    }

    fn paint_crop(&self, painter: &egui::Painter, image: Rect, crop: Rect) {
        let shade = Color32::from_black_alpha(175);
        for overlay in [
            Rect::from_min_max(image.min, pos2(image.right(), crop.top())),
            Rect::from_min_max(pos2(image.left(), crop.bottom()), image.max),
            Rect::from_min_max(
                pos2(image.left(), crop.top()),
                pos2(crop.left(), crop.bottom()),
            ),
            Rect::from_min_max(
                pos2(crop.right(), crop.top()),
                pos2(image.right(), crop.bottom()),
            ),
        ] {
            painter.rect_filled(overlay, 0.0, shade);
        }
        painter.rect_stroke(
            crop,
            0.0,
            Stroke::new(3.0_f32, Color32::BLACK),
            egui::StrokeKind::Outside,
        );
        painter.rect_stroke(
            crop,
            0.0,
            Stroke::new(1.0_f32, Color32::WHITE),
            egui::StrokeKind::Inside,
        );
        for corner in corners(crop) {
            painter.rect_filled(
                Rect::from_center_size(corner, Vec2::splat(7.0)),
                1.0,
                Color32::WHITE,
            );
        }
        if self.thirds {
            let stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(160));
            for n in [1.0 / 3.0, 2.0 / 3.0] {
                let x = crop.left() + crop.width() * n;
                let y = crop.top() + crop.height() * n;
                painter.line_segment([pos2(x, crop.top()), pos2(x, crop.bottom())], stroke);
                painter.line_segment([pos2(crop.left(), y), pos2(crop.right(), y)], stroke);
            }
        }
    }
}

fn normalized(image: Rect, point: Pos2) -> [f64; 2] {
    [
        f64::from((point.x - image.left()) / image.width()),
        f64::from((point.y - image.top()) / image.height()),
    ]
}

fn selection(image: Rect, edit: Edit, document: &Document) -> Rect {
    let size = document.source.dimensions;
    let crop = edit.pose.rect(size, edit.dimensions());
    let x = image.width() / size.width() as f32;
    let y = image.height() / size.height() as f32;
    Rect::from_min_size(
        image.min + vec2(crop.left as f32 * x, crop.top as f32 * y),
        vec2(crop.width as f32 * x, crop.height as f32 * y),
    )
}

fn sample_pixel(pixels: &image::RgbaImage, point: [f64; 2]) -> Option<[u8; 4]> {
    if !point
        .iter()
        .all(|coordinate| (0.0..1.0).contains(coordinate))
    {
        return None;
    }
    let x = (point[0] * f64::from(pixels.width())) as u32;
    let y = (point[1] * f64::from(pixels.height())) as u32;
    let sampled = pixels.get_pixel_checked(x, y)?.0;
    (sampled[3] > 0).then_some(sampled)
}

fn corners(rect: Rect) -> [Pos2; 4] {
    [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
}

pub fn checkerboard(painter: &egui::Painter, rect: Rect, clip: Rect, dark: bool) {
    let visible = rect.intersect(clip);
    if !visible.is_positive() {
        return;
    }
    let (base, square) = if dark { (45, 58) } else { (220, 241) };
    painter.rect_filled(visible, 0.0, Color32::from_gray(base));
    let step = 14.0;
    let start_x = ((visible.left() - rect.left()) / step).floor() as i32;
    let start_y = ((visible.top() - rect.top()) / step).floor() as i32;
    let end_x = ((visible.right() - rect.left()) / step).ceil() as i32;
    let end_y = ((visible.bottom() - rect.top()) / step).ceil() as i32;
    for y in start_y..end_y {
        for x in start_x..end_x {
            if (x + y) % 2 == 0 {
                let tile = Rect::from_min_size(
                    rect.min + vec2(x as f32 * step, y as f32 * step),
                    Vec2::splat(step),
                );
                painter.rect_filled(tile.intersect(visible), 0.0, Color32::from_gray(square));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_uses_exact_texels_and_ignores_fully_transparent_pixels() {
        let mut pixels = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 100]));
        pixels.put_pixel(1, 0, image::Rgba([90, 99, 98, 0]));
        pixels.put_pixel(1, 1, image::Rgba([12, 34, 56, 255]));
        assert_eq!(sample_pixel(&pixels, [0.01, 0.01]), Some([10, 20, 30, 100]));
        assert_eq!(sample_pixel(&pixels, [0.51, 0.01]), None);
        assert_eq!(sample_pixel(&pixels, [0.99, 0.99]), Some([12, 34, 56, 255]));
        assert_eq!(sample_pixel(&pixels, [1.1, 0.99]), None);
        assert_eq!(sample_pixel(&pixels, [-0.1, 0.01]), None);
    }
}
