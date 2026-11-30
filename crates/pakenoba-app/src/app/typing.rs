//! 文字の道具と、文字の柄の設定。
//!
//! 文字の道具（T）で箱や展開図を押すと、そこに文字の柄を置いて、右の欄で文字を打てるようにする。
//! 文字と書式（フォント、大きさ、色、揃え、字間、行送り）を変えると、絵を描き直す。拡大や縮小をしていれば、その倍率を保つ。

use pakenoba_i18n::t;
use std::sync::Arc;

use eframe::egui;

use pakenoba_core::project::{TEXT_LEADING, TEXT_SCALE, TEXT_SIZE, TEXT_SPACING, TextAlign, TextSpec};
use pakenoba_core::surface::Decal;
use pakenoba_core::template::P2;

use super::App;
use crate::paint::{Picture, Placed};
use crate::text::Fonts;

/// 新しく置く文字の、はじめの言葉。
const FIRST_WORDS: &str = "Your text";

/// はじめの書式（フォントは、見つかったものを入れる）。
pub(super) fn default_style() -> TextSpec {
    TextSpec { text: String::new(), font: String::new(), style: String::new(), size: 8.0, color: [20, 20, 20], align: TextAlign::Left, spacing: 0.0, leading: 1.5, width: 0.0, scale: 100.0 }
}

/// フォントを選ぶ（文字の柄以外から使う。表示枠など）。選んだら真。
pub(super) fn font_picker_for(ui: &mut egui::Ui, spec: &mut TextSpec, fonts: &mut Fonts) -> bool {
    font_picker(ui, spec, fonts, &[], false)
}

/// フォントの一覧の 1 行の高さ。
const FONT_ROW: f32 = 26.0;

/// フォントを選ぶ。一覧の上に名前の検索、各行に名前と、そのフォントで描いた見本。
/// この案件で使っているフォントを先に並べる。選んだら真。
fn font_picker(ui: &mut egui::Ui, spec: &mut TextSpec, fonts: &mut Fonts, used: &[String], compact: bool) -> bool {
    let mut changed = false;
    let id = ui.make_persistent_id(if compact { "text-font-bar" } else { "text-font" });
    let font_label = if spec.font.is_empty() { t!("(font)").to_owned() } else { spec.font.clone() };
    egui::ComboBox::from_id_salt(id).width(if compact { 170.0 } else { 200.0 }).height(420.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).selected_text(font_label).show_ui(ui, |ui| {
        ui.set_min_width(300.0);
        let query_id = id.with("query");
        let mut query: String = ui.data_mut(|d| d.get_temp(query_id)).unwrap_or_default();
        let search = ui.add(egui::TextEdit::singleline(&mut query).hint_text(t!("Search fonts")).desired_width(f32::INFINITY));
        if search.changed() {
            ui.data_mut(|d| d.insert_temp(query_id, query.clone()));
        }
        if !search.has_focus() && query.is_empty() {
            search.request_focus();
        }
        // 絞り込み: すべて、和文、欧文。
        let kind_id = id.with("kind");
        let mut kind: u8 = ui.data_mut(|d| d.get_temp(kind_id)).unwrap_or(0);
        ui.horizontal(|ui| {
            for (k, label) in [(0u8, t!("All")), (1, t!("Japanese")), (2, t!("Latin"))] {
                if ui.selectable_label(kind == k, label).clicked() {
                    kind = k;
                    ui.data_mut(|d| d.insert_temp(kind_id, kind));
                }
            }
        });
        let needle = query.to_lowercase();
        let all: Vec<(String, bool)> = used.iter().map(|n| (n.clone(), true)).chain(fonts.families().iter().map(|n| (n.clone(), false))).collect();
        let mut rows: Vec<(String, bool)> = Vec::new();
        for (name, in_project) in all {
            let kind_ok = match kind {
                1 => fonts.japanese(&name),
                2 => !fonts.japanese(&name),
                _ => true,
            };
            if kind_ok && (needle.is_empty() || name.to_lowercase().contains(&needle)) {
                rows.push((name, in_project));
            }
        }
        if rows.is_empty() {
            ui.weak(t!("No font matches"));
            return;
        }
        if !used.is_empty() && needle.is_empty() {
            ui.weak(t!("Fonts used in this project first"));
        }
        let mut budget = 6;
        egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show_rows(ui, FONT_ROW, rows.len(), |ui, range| {
            for (name, in_project) in &rows[range] {
                let selected = spec.font == *name;
                let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), FONT_ROW), egui::Sense::click());
                let visuals = ui.style().interact_selectable(&response, selected);
                if selected || response.hovered() {
                    ui.painter().rect_filled(rect, 3.0, visuals.weak_bg_fill);
                }
                let label = if *in_project { format!("● {name}") } else { name.clone() };
                let text_rect = rect.shrink2(egui::vec2(6.0, 0.0));
                ui.painter().with_clip_rect(text_rect.with_max_x(text_rect.max.x - 110.0)).text(text_rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), visuals.text_color());
                if let Some(texture) = fonts.sample(ui.ctx(), name, &mut budget) {
                    let size = texture.size_vec2();
                    let h = (FONT_ROW - 8.0).min(size.y);
                    let w = (size.x * h / size.y.max(1.0)).min(104.0);
                    let at = egui::Rect::from_min_size(egui::pos2(rect.max.x - 6.0 - w, rect.center().y - h * 0.5), egui::vec2(w, h));
                    ui.painter().image(texture.id(), at, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(w / (size.x * h / size.y.max(1.0)), 1.0)), visuals.text_color());
                }
                if response.clicked() && !selected {
                    spec.font = name.clone();
                    spec.style.clear();
                    changed = true;
                    ui.close();
                }
            }
        });
    });
    changed
}

/// フォントのスタイル（太さなど）を選ぶ。スタイルが 1 つしかないフォントでは出さない。選んだら真。
fn style_picker(ui: &mut egui::Ui, spec: &mut TextSpec, fonts: &Fonts, compact: bool) -> bool {
    let styles = fonts.styles(&spec.font);
    if styles.len() < 2 {
        return false;
    }
    let mut changed = false;
    let current = if spec.style.is_empty() { styles.iter().find(|s| s.eq_ignore_ascii_case("Regular")).cloned().unwrap_or_else(|| styles[0].clone()) } else { spec.style.clone() };
    egui::ComboBox::from_id_salt(if compact { "text-style-bar" } else { "text-style" }).width(if compact { 110.0 } else { 200.0 }).selected_text(current.clone()).show_ui(ui, |ui| {
        for style in &styles {
            if ui.selectable_label(*style == current, style).clicked() && *style != current {
                spec.style = if style.eq_ignore_ascii_case("Regular") { String::new() } else { style.clone() };
                changed = true;
            }
        }
    })
    .response
    .on_hover_text(t!("Font style (weight and slant)"));
    changed
}

/// 書式の操作（フォント、スタイル、大きさ、色、揃え、字間、行送り）。変えたら真。
fn style_controls(ui: &mut egui::Ui, spec: &mut TextSpec, fonts: &mut Fonts, used: &[String], compact: bool) -> bool {
    let mut changed = font_picker(ui, spec, fonts, used, compact);
    if !compact {
        ui.end_row();
        ui.label(t!("Style"));
    }
    changed |= style_picker(ui, spec, fonts, compact);
    if !compact {
        ui.end_row();
        ui.label(t!("Size"));
    }
    changed |= ui.add(egui::DragValue::new(&mut spec.size).range(TEXT_SIZE).speed(0.1).max_decimals(1).suffix(" mm")).on_hover_text(t!("Text size (height of one full-width character)")).changed();
    if !compact {
        ui.end_row();
        ui.label(t!("Color"));
    }
    changed |= ui.color_edit_button_srgb(&mut spec.color).on_hover_text(t!("Text color")).changed();
    if !compact {
        ui.end_row();
        ui.label(t!("Alignment"));
    }
    ui.horizontal(|ui| {
        for (align, label) in [(TextAlign::Left, t!("Left")), (TextAlign::Center, t!("Center")), (TextAlign::Right, t!("Right"))] {
            changed |= ui.selectable_value(&mut spec.align, align, label).on_hover_text(t!("Align {label}")).changed();
        }
        // 両端揃えは、折り返す幅があるときに効く。
        changed |= ui.selectable_value(&mut spec.align, TextAlign::Justify, t!("Justify")).on_hover_text(t!("Spread each line to both edges of the wrap width (the last line stays left)")).changed();
    });
    if !compact {
        ui.end_row();
        ui.label(t!("Tracking"));
        changed |= ui.add(egui::DragValue::new(&mut spec.spacing).range(TEXT_SPACING).speed(5.0).max_decimals(0)).on_hover_text(t!("In 1/1000 of a full-width character. 0 is normal")).changed();
        ui.end_row();
        ui.label(t!("Leading"));
        changed |= ui.add(egui::DragValue::new(&mut spec.leading).range(TEXT_LEADING).speed(0.01).max_decimals(2).suffix(t!(" ×"))).on_hover_text(t!("How far to move to the next line, as a multiple of the text size")).changed();
        ui.end_row();
        ui.label(t!("Character width"));
        changed |= ui.add(egui::DragValue::new(&mut spec.scale).range(TEXT_SCALE).speed(0.5).max_decimals(0).suffix(" %")).on_hover_text(t!("100% is normal. Less makes the characters narrower (condensed), as is common in labels")).changed();
        ui.end_row();
        ui.label(t!("Wrap width"));
        ui.horizontal(|ui| {
            let mut wrap = spec.width > 0.0;
            if ui.checkbox(&mut wrap, "").on_hover_text(t!("Wrap the text at a fixed width, keeping line-break rules (kinsoku)")).changed() {
                spec.width = if wrap { 60.0 } else { 0.0 };
                changed = true;
            }
            if wrap {
                changed |= ui.add(egui::DragValue::new(&mut spec.width).range(1.0..=2000.0).speed(0.5).max_decimals(1).suffix(" mm")).changed();
            }
        });
        ui.end_row();
    }
    changed
}

impl App {
    /// 文字から、柄の絵を描く。求めたフォントがなかったら、そう知らせる。
    pub(super) fn text_picture(&mut self, spec: &TextSpec) -> Result<Picture, String> {
        let art = self.fonts.render(spec)?;
        Ok(Picture::Text(Arc::new(art)))
    }

    /// 新しく置く文字の書式。フォントが空なら、見つかったフォントを入れる。
    fn new_style(&mut self) -> TextSpec {
        if self.text_style.font.is_empty() {
            self.text_style.font = self.fonts.default_family().unwrap_or_default();
        }
        TextSpec { text: pakenoba_i18n::tr(FIRST_WORDS).to_owned(), ..self.text_style.clone() }
    }

    /// 文字の柄を、パネル `panel` の、展開図の上の点 `at` を中心に、向き `angle` で置き、選んで、文字を打てるようにする。
    pub(super) fn add_text_at(&mut self, panel: usize, at: P2, back: bool, angle: f32) {
        let spec = self.new_style();
        let picture = match self.text_picture(&spec) {
            Ok(picture) => picture,
            Err(e) => return self.say(t!("Could not place the text: {e}")),
        };
        let Picture::Text(art) = &picture else { return };
        let size = art.size_mm;
        self.checkpoint();
        let mut decal = Decal { panel, at: [0.5, 0.5], size, angle };
        decal.set_center(&self.template, at);
        self.decals.push(Placed { decal, picture, back, layer: Default::default() });
        self.select_only(Some(self.decals.len() - 1));
        self.log_added(self.decals.len() - 1);
        self.focus_text = true;
        self.say(t!("Placed text. Type it in the right panel."));
    }

    /// この案件で使っているフォント。
    fn used_fonts(&self) -> Vec<String> {
        let mut used: Vec<String> = self.decals.iter().filter_map(|d| if let Picture::Text(art) = &d.picture { Some(art.spec.font.clone()) } else { None }).collect();
        used.sort();
        used.dedup();
        used
    }

    /// 文字の柄 `index` の文字か書式を `spec` に変えて、描き直す。大きさは、いまの倍率を保つ。
    pub(super) fn retype(&mut self, index: usize, spec: TextSpec) {
        let Some(Picture::Text(old)) = self.decals.get(index).map(|d| d.picture.clone()) else { return };
        if old.spec == spec {
            return;
        }
        match self.text_picture(&spec) {
            Ok(picture) => {
                let Picture::Text(art) = &picture else { return };
                let scale = [self.decals[index].size[0] / old.size_mm[0].max(1e-3), self.decals[index].size[1] / old.size_mm[1].max(1e-3)];
                let size = [art.size_mm[0] * scale[0], art.size_mm[1] * scale[1]];
                let template = self.template.clone();
                let decal = &mut self.decals[index];
                let center = decal.center(&template);
                decal.size = size;
                decal.set_center(&template, center);
                decal.picture = picture;
                (self.art_dirty, self.back_dirty) = (true, true);
            }
            Err(e) => self.say(t!("Could not draw the text: {e}")),
        }
    }

    /// 右の欄の、文字の柄の設定（文字と書式）。プロパティの欄の上に出す。
    pub(super) fn text_properties(&mut self, ui: &mut egui::Ui, index: usize, locked: bool) {
        let Some(Picture::Text(art)) = self.decals.get(index).map(|d| d.picture.clone()) else { return };
        super::kit::heading(ui, t!("Text"));
        let earlier = self.snapshot();
        let mut spec = art.spec.clone();
        let mut changed = false;
        ui.add_enabled_ui(!locked, |ui| {
            let edit = ui.add(egui::TextEdit::multiline(&mut spec.text).desired_rows(2).desired_width(f32::INFINITY).hint_text(t!("Type text (Enter for a new line)")));
            if std::mem::take(&mut self.focus_text) {
                edit.request_focus();
                // はじめの言葉は、すぐ打ち替えられるよう、全体を選んでおく。
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit.id) {
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(spec.text.chars().count()))));
                    state.store(ui.ctx(), edit.id);
                }
            }
            changed |= edit.changed();
            let used = self.used_fonts();
            let fonts = &mut self.fonts;
            egui::Grid::new("text-style").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label(t!("Font"));
                changed |= style_controls(ui, &mut spec, fonts, &used, false);
            });
        });
        if art.font_used != art.spec.font {
            ui.colored_label(ui.visuals().warn_fg_color, t!("\"{}\" is not on this PC, so it is drawn with {}.", art.spec.font, art.font_used));
        }
        if changed {
            self.retype(index, spec.clone());
            // 次に置く文字も、同じ書式にする。
            self.text_style = TextSpec { text: String::new(), ..spec };
            // 打っているあいだは、1 回ぶんにまとめる。
            if !self.editing {
                self.history.record(earlier);
            }
            self.editing = true;
        }
        ui.add_space(4.0);
    }

    /// 上の帯（文字の道具のとき）。選んでいるのが文字なら、その書式を変える。そうでなければ、次に置く文字の書式。
    pub(super) fn text_bar(&mut self, ui: &mut egui::Ui) {
        let target = self.selected.filter(|&i| matches!(self.decals.get(i).map(|d| &d.picture), Some(Picture::Text(_))) && !self.decals[i].layer.locked);
        let mut spec = match target.and_then(|i| if let Picture::Text(art) = &self.decals[i].picture { Some(art.spec.clone()) } else { None }) {
            Some(spec) => spec,
            None => {
                if self.text_style.font.is_empty() {
                    self.text_style.font = self.fonts.default_family().unwrap_or_default();
                }
                self.text_style.clone()
            }
        };
        let used = self.used_fonts();
        let earlier = self.snapshot();
        let changed = style_controls(ui, &mut spec, &mut self.fonts, &used, true);
        ui.separator();
        ui.weak(if target.is_some() { t!("Format of the selected text") } else { t!("Click the box or the dieline to place text there") });
        if changed {
            if let Some(index) = target {
                self.retype(index, spec.clone());
                if !self.editing {
                    self.history.record(earlier);
                }
                self.editing = true;
            }
            self.text_style = TextSpec { text: String::new(), ..spec };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Initial;
    use super::*;

    #[test]
    fn 文字を置いて打ち替えると_倍率を保って描き直し_保存して戻る() {
        let mut app = App::new(&Initial::default());
        if app.fonts.families().is_empty() {
            eprintln!("フォントがない環境なので、確かめない");
            return;
        }
        let panel = app.template.panels.iter().position(|p| p.name == "正面").unwrap();
        let at = Decal { panel, at: [0.5, 0.5], size: [1.0, 1.0], angle: 0.0 }.center(&app.template);
        app.add_text_at(panel, at, false, 0.0);
        let index = app.decals.len() - 1;
        assert!(matches!(&app.decals[index].picture, Picture::Text(art) if art.spec.text == FIRST_WORDS));
        assert!(app.focus_text, "置いたら、すぐ打てるようにする");
        // 2 倍に広げてから、文字を長くする。高さの倍率は保つ。
        let natural = app.decals[index].size;
        app.decals[index].decal.size = [natural[0] * 2.0, natural[1] * 2.0];
        let Picture::Text(art) = app.decals[index].picture.clone() else { unreachable!() };
        app.retype(index, TextSpec { text: "テキストを長くした".to_owned(), ..art.spec.clone() });
        let now = app.decals[index].size;
        assert!((now[1] - natural[1] * 2.0).abs() < 0.2, "高さの倍率が変わった: {natural:?} → {now:?}");
        assert!(now[0] > natural[0] * 3.0, "文字を長くしたのに、幅が増えない");
        assert!((app.decals[index].center(&app.template)[0] - at[0]).abs() < 1e-3, "中心は動かない");
        // 保存して開くと、同じ文字と書式で描き直される。
        let project = app.project().unwrap();
        let mut again = App::new(&Initial::default());
        let problems = again.apply_project(project);
        assert!(problems.is_empty(), "{problems:?}");
        let Picture::Text(back) = &again.decals[index].picture else { panic!("文字の柄にならない") };
        assert_eq!(back.spec.text, "テキストを長くした");
        assert_eq!(again.decals[index].size, now);
        // 元に戻すと、置く前に戻る。
        app.undo();
        app.undo();
        assert_eq!(app.decals.len(), index);
    }

    #[test]
    fn ないフォントの文字は_別のフォントで描いて知らせる() {
        let mut app = App::new(&Initial::default());
        if app.fonts.families().is_empty() {
            return;
        }
        let mut project = app.project().unwrap();
        let panel = app.template.panels.iter().position(|p| p.name == "正面").unwrap();
        project.decals.push(pakenoba_core::project::Placement {
            decal: Decal { panel, at: [0.5, 0.5], size: [30.0, 10.0], angle: 0.0 },
            back: false,
            source: pakenoba_core::project::Source::Text(TextSpec { text: "箱".to_owned(), font: "この世にないフォント".to_owned(), ..default_style() }),
            layer: Default::default(),
        });
        let problems = app.apply_project(project);
        assert_eq!(app.decals.len(), 1);
        assert!(problems.iter().any(|p| p.contains("この世にないフォント")), "{problems:?}");
        // 保存しても、求めたフォントの名前は残す（そのフォントがある PC では、そのフォントで描く）。
        let Some(pakenoba_core::project::Source::Text(spec)) = app.project().unwrap().decals.first().map(|d| d.source.clone()) else { panic!() };
        assert_eq!(spec.font, "この世にないフォント");
    }
}
