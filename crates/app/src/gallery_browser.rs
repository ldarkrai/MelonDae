use std::collections::HashSet;

use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Vec2};

use crate::{gallery_thumbnails::Thumbnails, i18n::Language, image_chest::gallery::Picture};

const GAP: f32 = 8.0;
const LIST_ROW: f32 = 28.0;

#[derive(Default, PartialEq, Eq, Copy, Clone)]
enum View {
    #[default]
    Grid,
    List,
}

#[derive(Default, PartialEq, Eq, Copy, Clone)]
enum TileSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl TileSize {
    fn points(self) -> f32 {
        match self {
            Self::Small => 104.0,
            Self::Medium => 136.0,
            Self::Large => 174.0,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Small => "gallery_tiles_small",
            Self::Medium => "gallery_tiles_medium",
            Self::Large => "gallery_tiles_large",
        }
    }
}

#[derive(Default, PartialEq, Eq, Copy, Clone)]
enum Sort {
    #[default]
    Original,
    Name,
    NameReverse,
    Format,
}

impl Sort {
    fn key(self) -> &'static str {
        match self {
            Self::Original => "gallery_order_original",
            Self::Name => "gallery_order_name",
            Self::NameReverse => "gallery_order_reverse",
            Self::Format => "gallery_order_format",
        }
    }
}

pub enum Action {
    Preview(usize),
    Edit(usize),
    Copy(usize),
    Remove(usize),
}

#[derive(Default)]
pub struct Browser {
    view: View,
    tile_size: TileSize,
    sort: Sort,
    query: String,
    filtered: Vec<usize>,
    names: Vec<(String, String)>,
    selected: HashSet<String>,
    anchor: Option<String>,
    thumbnails: Thumbnails,
    scroll_revision: u64,
}

impl Browser {
    pub fn load(&mut self, pictures: &[Picture], same_post: bool) {
        if same_post {
            let ids = pictures
                .iter()
                .map(|picture| picture.id.as_str())
                .collect::<HashSet<_>>();
            self.selected.retain(|id| ids.contains(id.as_str()));
            if self.anchor.as_deref().is_some_and(|id| !ids.contains(id)) {
                self.anchor = None;
            }
        } else {
            self.query.clear();
            self.selected.clear();
            self.anchor = None;
            self.pause();
            self.scroll_revision += 1;
        }
        self.names = pictures
            .iter()
            .map(|picture| {
                (
                    picture.name.to_lowercase(),
                    extension(picture).to_ascii_uppercase(),
                )
            })
            .collect();
        self.filter();
    }

    pub fn pause(&self) {
        self.thumbnails.pause();
    }

    pub fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }

    pub fn includes(&self, picture: &Picture) -> bool {
        self.selected.is_empty() || self.selected.contains(&picture.id)
    }

    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        self.filtered.clear();
        self.filtered
            .extend(
                self.names
                    .iter()
                    .enumerate()
                    .filter_map(|(index, (name, format))| {
                        (name.contains(&query) || format.to_ascii_lowercase().contains(&query))
                            .then_some(index)
                    }),
            );
        let names = &self.names;
        match self.sort {
            Sort::Original => {}
            Sort::Name => self.filtered.sort_by(|&a, &b| names[a].0.cmp(&names[b].0)),
            Sort::NameReverse => self.filtered.sort_by(|&a, &b| names[b].0.cmp(&names[a].0)),
            Sort::Format => self.filtered.sort_by(|&a, &b| {
                names[a]
                    .1
                    .cmp(&names[b].1)
                    .then_with(|| names[a].0.cmp(&names[b].0))
            }),
        }
    }

    fn select(&mut self, pictures: &[Picture], index: usize, mods: egui::Modifiers) {
        let id = &pictures[index].id;
        if mods.shift
            && let Some(anchor) = self.anchor.as_deref()
            && let Some(first) = self.filtered.iter().position(|&i| pictures[i].id == anchor)
            && let Some(last) = self.filtered.iter().position(|&i| i == index)
        {
            if !mods.command {
                self.selected.clear();
            }
            self.selected.extend(
                self.filtered[first.min(last)..=first.max(last)]
                    .iter()
                    .map(|&i| pictures[i].id.clone()),
            );
            return;
        }
        if !mods.command {
            self.selected.clear();
        }
        if !mods.command || !self.selected.remove(id) {
            self.selected.insert(id.clone());
        }
        self.anchor = Some(id.clone());
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        pictures: &[Picture],
    ) -> Option<Action> {
        let mut action = None;
        let previous_sort = self.sort;
        let previous_size = self.tile_size;
        let mut filter_changed = false;
        ui.horizontal_wrapped(|ui| {
            filter_changed = ui
                .add(
                    egui::TextEdit::singleline(&mut self.query)
                        .desired_width(176.0)
                        .char_limit(128)
                        .hint_text(lang.text("gallery_find_picture")),
                )
                .changed();
            egui::ComboBox::from_id_salt("image-order")
                .selected_text(lang.text(self.sort.key()))
                .show_ui(ui, |ui| {
                    for sort in [Sort::Original, Sort::Name, Sort::NameReverse, Sort::Format] {
                        ui.selectable_value(&mut self.sort, sort, lang.text(sort.key()));
                    }
                });
            ui.selectable_value(&mut self.view, View::Grid, lang.text("gallery_grid"));
            ui.selectable_value(&mut self.view, View::List, lang.text("gallery_list_view"));
            if self.view == View::Grid {
                egui::ComboBox::from_id_salt("image-tile-size")
                    .selected_text(lang.text(self.tile_size.key()))
                    .show_ui(ui, |ui| {
                        for size in [TileSize::Small, TileSize::Medium, TileSize::Large] {
                            ui.selectable_value(&mut self.tile_size, size, lang.text(size.key()));
                        }
                    });
            }
        });
        if filter_changed || self.sort != previous_sort {
            self.filter();
        }
        if filter_changed || self.sort != previous_sort || self.tile_size != previous_size {
            self.scroll_revision += 1;
        }

        ui.horizontal_wrapped(|ui| {
            ui.weak(if self.selected.is_empty() {
                format!(
                    "{} {}",
                    self.filtered.len(),
                    lang.text("gallery_file_count")
                )
            } else {
                format!(
                    "{} {} · {} {}",
                    self.filtered.len(),
                    lang.text("gallery_file_count"),
                    self.selected.len(),
                    lang.text("gallery_selected_count")
                )
            });
            if ui
                .add_enabled(
                    !self.filtered.is_empty(),
                    egui::Button::new(lang.text("gallery_select_results")),
                )
                .on_hover_text(lang.text("gallery_selection_hint"))
                .clicked()
            {
                self.select_results(pictures);
            }
            if ui
                .add_enabled(
                    self.has_selection(),
                    egui::Button::new(lang.text("gallery_select_none")),
                )
                .clicked()
            {
                self.selected.clear();
                self.anchor = None;
            }
            if self.selected.len() == 1
                && let Some(index) = pictures
                    .iter()
                    .position(|picture| self.selected.contains(&picture.id))
            {
                ui.separator();
                action = file_actions(ui, lang, &pictures[index], index, false);
            }
        });
        ui.separator();

        if self.filtered.is_empty() {
            self.thumbnails.update(ui.ctx(), &[]);
            ui.label(lang.text(if pictures.is_empty() {
                "gallery_no_pictures"
            } else {
                "gallery_no_matches"
            }));
            return action;
        }
        let mut visible = Vec::new();
        let grid = self.view == View::Grid;
        let content_width = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(1.0);
        let viewport_height = ui
            .available_height()
            .min(ui.ctx().content_rect().bottom() - ui.cursor().top() - 14.0)
            .max(44.0);
        let tile = self
            .tile_size
            .points()
            .min((viewport_height - 24.0).max(64.0));
        let columns = if grid {
            ((content_width + GAP) / (tile + GAP)).floor().max(1.0) as usize
        } else {
            1
        };
        let tile_width = (content_width - GAP * (columns - 1) as f32) / columns as f32;
        let row_height = if grid { tile + 20.0 } else { LIST_ROW };
        let row_count = self.filtered.len().div_ceil(columns);
        if !grid {
            let width = ui.available_width();
            let (row, _) = ui.allocate_exact_size(egui::vec2(width, 22.0), Sense::hover());
            let painter = ui.painter();
            painter.text(
                row.left_center() + egui::vec2(10.0, 0.0),
                egui::Align2::LEFT_CENTER,
                lang.text("gallery_file_name"),
                egui::TextStyle::Small.resolve(ui.style()),
                ui.visuals().weak_text_color(),
            );
            painter.text(
                row.right_center() - egui::vec2(12.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                lang.text("gallery_file_type"),
                egui::TextStyle::Small.resolve(ui.style()),
                ui.visuals().weak_text_color(),
            );
        }
        egui::ScrollArea::vertical()
            .id_salt(("image-viewport", grid, self.scroll_revision))
            .auto_shrink([false, false])
            .max_height(viewport_height.min(ui.available_height()).max(40.0))
            .show_rows(ui, row_height, row_count, |ui, rows| {
                for row in rows {
                    let (rect, _) = ui
                        .allocate_exact_size(egui::vec2(content_width, row_height), Sense::hover());
                    for (col, offset) in
                        (row * columns..((row + 1) * columns).min(self.filtered.len())).enumerate()
                    {
                        let index = self.filtered[offset];
                        let picture = &pictures[index];
                        let pos = rect.min + egui::vec2(col as f32 * (tile_width + GAP), 0.0);
                        let item = Rect::from_min_size(pos, egui::vec2(tile_width, row_height));
                        let response =
                            ui.interact(item, ui.make_persistent_id(&picture.id), Sense::click());
                        let selected = self.selected.contains(&picture.id);
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                ui.is_enabled(),
                                selected,
                                &picture.name,
                            )
                        });
                        if grid {
                            let thumbnail = picture.thumbnail.as_deref().map(|url| {
                                visible.push(url);
                                self.thumbnails.get(url)
                            });
                            paint_tile(ui, &response, picture, selected, thumbnail.flatten());
                        } else {
                            paint_row(
                                ui,
                                &response,
                                picture,
                                &self.names[index].1,
                                selected,
                                row % 2 == 1,
                            );
                        }
                        if response.clicked() {
                            self.select(pictures, index, ui.input(|input| input.modifiers));
                        }
                        if response.has_focus()
                            && ui.input(|input| {
                                input.modifiers.command && input.key_pressed(egui::Key::A)
                            })
                        {
                            self.select_results(pictures);
                        }
                        if picture.url.is_some()
                            && (response.double_clicked()
                                || response.has_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        {
                            action = Some(if picture.thumbnail.is_some() {
                                Action::Preview(index)
                            } else {
                                Action::Edit(index)
                            });
                        }
                        response.context_menu(|ui| {
                            if let Some(from_menu) = file_actions(ui, lang, picture, index, true) {
                                action = Some(from_menu);
                            }
                        });
                        response.on_hover_text(&picture.name);
                    }
                }
            });
        self.thumbnails
            .update(ui.ctx(), if ui.is_enabled() { &visible } else { &[] });
        action
    }

    fn select_results(&mut self, pictures: &[Picture]) {
        self.selected = self
            .filtered
            .iter()
            .map(|&index| pictures[index].id.clone())
            .collect();
        self.anchor = self
            .filtered
            .first()
            .map(|&index| pictures[index].id.clone());
    }
}

fn extension(picture: &Picture) -> &str {
    picture
        .url
        .as_deref()
        .and_then(|url| url.rsplit('/').next()?.rsplit_once('.').map(|(_, ext)| ext))
        .or_else(|| picture.name.rsplit_once('.').map(|(_, ext)| ext))
        .unwrap_or("")
}

fn file_actions(
    ui: &mut egui::Ui,
    lang: Language,
    picture: &Picture,
    index: usize,
    menu: bool,
) -> Option<Action> {
    let actions = [
        (
            "gallery_preview_picture",
            picture.thumbnail.is_some(),
            Action::Preview(index),
        ),
        (
            "gallery_open_picture",
            picture.url.is_some(),
            Action::Edit(index),
        ),
        (
            "gallery_copy_link",
            picture.url.is_some(),
            Action::Copy(index),
        ),
        ("gallery_remove", true, Action::Remove(index)),
    ];
    for (label, enabled, action) in actions {
        if ui
            .add_enabled(enabled, egui::Button::new(lang.text(label)))
            .clicked()
        {
            if menu {
                ui.close();
            }
            return Some(action);
        }
    }
    None
}

fn paint_base(ui: &egui::Ui, response: &Response, selected: bool, shaded: bool, radius: f32) {
    let visuals = ui.visuals();
    let fill = if selected {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else if shaded {
        visuals.faint_bg_color
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if response.has_focus() {
        visuals.selection.stroke
    } else {
        Stroke::NONE
    };
    ui.painter()
        .rect(response.rect, radius, fill, stroke, StrokeKind::Inside);
}

fn paint_tile(
    ui: &egui::Ui,
    response: &Response,
    picture: &Picture,
    selected: bool,
    image: Option<Option<&egui::TextureHandle>>,
) {
    paint_base(ui, response, selected, false, 6.0);
    let rect = response.rect;
    let frame = Rect::from_min_max(
        rect.min + egui::vec2(5.0, 5.0),
        rect.max - egui::vec2(5.0, 28.0),
    );
    let painter = ui.painter();
    painter.rect_filled(frame, 4.0, ui.visuals().panel_fill);
    if let Some(Some(image)) = image {
        let size = image.size_vec2();
        let scale = (frame.width() / size.x).min(frame.height() / size.y);
        let target = Rect::from_center_size(frame.center(), size * scale);
        painter.image(
            image.id(),
            target,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let icon = Rect::from_center_size(
            frame.center() - egui::vec2(0.0, 6.0),
            egui::vec2(24.0, 19.0),
        );
        let ink = ui.visuals().weak_text_color();
        let stroke = Stroke::new(1.3_f32, ink);
        painter.rect_stroke(icon, 2.0, stroke, StrokeKind::Inside);
        painter.circle_filled(icon.left_top() + egui::vec2(7.0, 6.0), 1.7, ink);
        painter.add(egui::Shape::line(
            vec![
                icon.left_bottom() + egui::vec2(2.0, -3.0),
                icon.center() + egui::vec2(2.0, -1.0),
                icon.right_bottom() - egui::vec2(2.0, 6.0),
            ],
            stroke,
        ));
    }
    text_left(
        ui,
        Rect::from_min_max(
            Pos2::new(rect.left() + 8.0, frame.bottom()),
            rect.right_bottom() - egui::vec2(8.0, 1.0),
        ),
        &picture.name,
    );
}

fn paint_row(
    ui: &egui::Ui,
    response: &Response,
    picture: &Picture,
    format: &str,
    selected: bool,
    shaded: bool,
) {
    paint_base(ui, response, selected, shaded, 3.0);
    let rect = response.rect;
    text_left(
        ui,
        Rect::from_min_max(
            rect.min + egui::vec2(10.0, 0.0),
            rect.max - egui::vec2(76.0, 0.0),
        ),
        &picture.name,
    );
    ui.painter().text(
        rect.right_center() - egui::vec2(12.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        format,
        egui::TextStyle::Small.resolve(ui.style()),
        ui.visuals().weak_text_color(),
    );
}

fn text_left(ui: &egui::Ui, clip: Rect, text: &str) {
    let painter = ui.painter().with_clip_rect(clip);
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    job.wrap.max_width = clip.width().max(0.0);
    job.wrap.max_rows = 1;
    let galley = painter.layout_job(job);
    painter.galley(
        clip.left_center() - Vec2::new(0.0, galley.size().y / 2.0),
        galley,
        ui.visuals().text_color(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(id: &str, name: &str) -> Picture {
        Picture {
            id: id.into(),
            name: name.into(),
            url: None,
            thumbnail: None,
            position: 0,
        }
    }

    #[test]
    fn selection_and_range_follow_the_sort_and_survive_view_switch_and_refresh() {
        let mut browser = Browser::default();
        let pictures = [
            picture("a", "Zulu.png"),
            picture("b", "Alfa.jpg"),
            picture("c", "Beta.gif"),
        ];
        browser.load(&pictures, false);
        browser.sort = Sort::Name;
        browser.filter();
        browser.select(&pictures, 1, egui::Modifiers::NONE);
        browser.select(&pictures, 0, egui::Modifiers::SHIFT);
        assert_eq!(browser.selected.len(), 3);
        browser.view = View::List;
        browser.load(&pictures[1..], true);
        assert_eq!(browser.selected.len(), 2);
        browser.query = "gif".into();
        browser.filter();
        browser.select_results(&pictures[1..]);
        assert_eq!(browser.selected.into_iter().collect::<Vec<_>>(), ["c"]);
    }
}
