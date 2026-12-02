//! 表示データと表示枠（製品の情報を載せる仕組み）。設計は「表示とマークと版の検討」の 6 章。
//!
//! - 表示データ（`App::info`）は、案件に 1 つ。項目（見出し、値、種類）の並び。表示の工程の左の欄で直す。
//!   バリエーションを選んでいる間に変えた値は、そのバリエーションだけに効く（variants.rs）。
//! - 表示枠は、柄のレイヤーの 1 種類（`Picture::Info`）。どの項目を、どんな文字で入れるかを持ち、
//!   表示データか枠の大きさが変わったら、組み直す（`refresh_info`）。

use std::path::Path;
use std::sync::Arc;

use eframe::egui;
use pakenoba_core::info::{FieldKind, InfoData, InfoField, InfoPreset, InfoSlot, Symbology, valid_key};
use pakenoba_core::project::TextSpec;
use pakenoba_core::surface::Decal;
use pakenoba_i18n::t;

use super::App;
use crate::infoblock::InfoArt;
use crate::paint::{Picture, Placed};

/// 画面用に組む細かさ（1 mm あたりの画素）。文字の柄と同じ。
const SCREEN_PPM: f32 = crate::text::SCREEN_TEXT_PPM;
/// 画面用の、1 枚の絵の画素の上限。
const SCREEN_MAX_PIXELS: f32 = 16_000_000.0;

/// 種類の選択肢（画面に出す名前）。
fn kind_label(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Text => t!("Text"),
        FieldKind::Barcode(Symbology::Ean13) => "JAN/EAN-13",
        FieldKind::Barcode(Symbology::Ean8) => "JAN/EAN-8",
        FieldKind::Barcode(Symbology::UpcA) => "UPC-A",
        FieldKind::Qr => t!("QR code"),
        FieldKind::Marks => t!("Marks"),
    }
}

const KINDS: [FieldKind; 6] = [FieldKind::Text, FieldKind::Barcode(Symbology::Ean13), FieldKind::Barcode(Symbology::Ean8), FieldKind::Barcode(Symbology::UpcA), FieldKind::Qr, FieldKind::Marks];

/// CSV を読む（二重引用符で囲んだ値、その中の二重引用符 2 つ、値の中の改行に対応）。先頭の BOM は読み飛ばす。
pub(super) fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    cell.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if cell.is_empty() => quoted = true,
            ',' => row.push(std::mem::take(&mut cell)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            _ => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows
}

/// 流し込みの結果。
#[derive(Debug, Default, PartialEq)]
pub(super) struct Imported {
    /// 値を入れた項目の数。
    pub values: usize,
    /// 新しく足した項目の数。
    pub added: usize,
    /// 値を入れた、または作ったバリエーションの名前。
    pub variants: Vec<String>,
}

impl App {
    /// 表示枠を、表示データと大きさに合わせて組み直す（変わったものだけ）。元に戻す記録には入れない（ほかから決まる絵なので）。
    pub(super) fn refresh_info(&mut self) {
        let info = self.effective_info();
        for index in 0..self.decals.len() {
            let Picture::Info(art) = &self.decals[index].picture else { continue };
            let size = self.decals[index].decal.size;
            let rows = art.slot.pick(&info);
            if art.current(&art.slot, &rows, size) {
                continue;
            }
            let slot = art.slot.clone();
            let rows: Vec<InfoField> = rows.into_iter().cloned().collect();
            let refs: Vec<&InfoField> = rows.iter().collect();
            let assets = &self.assets;
            let fresh = crate::infoblock::render(&mut self.fonts, &slot, &refs, &mut |name, long| mark_art(assets, name, long), size, SCREEN_PPM, SCREEN_MAX_PIXELS);
            self.decals[index].picture = Picture::Info(Arc::new(fresh));
            self.art_dirty = true;
            self.back_dirty = true;
        }
    }

    /// 表示枠を置くパネル（背面があれば背面、なければいちばん大きい面）。
    fn info_panel(&self) -> usize {
        if let Some(i) = self.template.panels.iter().position(|p| p.name == "背面") {
            return i;
        }
        let area = |i: usize| {
            let o = &self.template.panels[i].outline;
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for p in o {
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            (hi[0] - lo[0]) * (hi[1] - lo[1])
        };
        (0..self.template.panels.len()).filter(|&i| self.template.panels[i].role == pakenoba_core::template::Role::Face).max_by(|&a, &b| area(a).total_cmp(&area(b))).unwrap_or(0)
    }

    /// パネルの外接の大きさ（mm）。
    pub(super) fn panel_size(&self, panel: usize) -> [f32; 2] {
        let o = &self.template.panels[panel].outline;
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in o {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        [(hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0)]
    }

    /// 表示枠を置いて選ぶ。表示データが空なら、家電（日本向け）のひな形を入れる。置いた柄の番号を返す。
    pub(super) fn add_info_block(&mut self, panel: Option<usize>, slot: Option<InfoSlot>, size: Option<[f32; 2]>) -> usize {
        self.checkpoint();
        if self.info.fields.is_empty() {
            self.info.add_preset(InfoPreset::ApplianceJapan);
        }
        let panel = panel.unwrap_or_else(|| self.info_panel());
        let room = self.panel_size(panel);
        let size = size.unwrap_or([(room[0] * 0.8).min(90.0), (room[1] * 0.6).min(70.0)]);
        let mut slot = slot.unwrap_or_default();
        if slot.font.is_empty() {
            slot.font = self.fonts.default_family().unwrap_or_default();
        }
        let picture = Picture::Info(Arc::new(InfoArt::waiting(&slot)));
        self.decals.push(Placed { decal: Decal { panel, at: [0.5, 0.5], size, angle: 0.0 }, picture, back: false, layer: Default::default() });
        let index = self.decals.len() - 1;
        self.select_only(Some(index));
        self.ensure_ids();
        self.refresh_info();
        index
    }

    /// 表示枠 `index` の設定を変える（元に戻す記録は、呼ぶ側で）。
    fn set_slot(&mut self, index: usize, slot: InfoSlot) {
        if let Some(Picture::Info(art)) = self.decals.get(index).map(|d| &d.picture)
            && art.slot != slot
        {
            self.decals[index].picture = Picture::Info(Arc::new(InfoArt::waiting(&slot)));
            self.refresh_info();
        }
    }

    /// 表示枠の一覧（柄の番号）。
    pub(super) fn info_blocks(&self) -> Vec<usize> {
        (0..self.decals.len()).filter(|&i| matches!(self.decals[i].picture, Picture::Info(_))).collect()
    }

    /// 表示枠の設定（右の欄）。
    pub(super) fn info_block_properties(&mut self, ui: &mut egui::Ui, index: usize, locked: bool) {
        let Some(Picture::Info(art)) = self.decals.get(index).map(|d| d.picture.clone()) else { return };
        super::kit::heading(ui, t!("Info block"));
        let earlier = self.snapshot();
        let mut slot = art.slot.clone();
        let mut changed = false;
        // 枠の大きさ（表ぜんたいの幅と高さ）。値の列の幅は、枠の幅から見出しの列の幅を引いた残り。
        let mut size = self.decals[index].decal.size;
        let mut resized = false;
        let fixed = locked || self.decals[index].layer.lock_position;
        ui.add_enabled_ui(!fixed, |ui| {
            egui::Grid::new("info-size").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label(t!("Block size"));
                ui.horizontal(|ui| {
                    resized |= super::kit::number(ui, 70.0, &mut size[0], 5.0..=1000.0, " mm").on_hover_text(t!("Width of the whole table. The value column takes what the label column leaves")).changed();
                    ui.label("×");
                    resized |= super::kit::number(ui, 70.0, &mut size[1], 5.0..=1000.0, " mm").on_hover_text(t!("Height of the block. The text shrinks to fit, down to the smallest size")).changed();
                });
                ui.end_row();
            });
        });
        if resized {
            if !self.editing {
                self.history.record(earlier.clone());
            }
            self.editing = true;
            self.decals[index].decal.size = size;
            self.refresh_info();
        }
        if art.label_width_used > 0.0 {
            super::kit::caption(ui, &t!("Label column {:.1} mm, value column {:.1} mm", art.label_width_used, (art.size_mm[0] - art.label_width_used).max(0.0)));
        }
        ui.add_enabled_ui(!locked, |ui| {
            egui::Grid::new("info-slot").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label(t!("Title"));
                changed |= ui.add(egui::TextEdit::singleline(&mut slot.title).hint_text(t!("(none)")).desired_width(f32::INFINITY)).changed();
                ui.end_row();
                ui.label(t!("Font"));
                let mut spec = TextSpec { font: slot.font.clone(), style: slot.style.clone(), ..super::typing::default_style() };
                if super::typing::font_picker_for(ui, &mut spec, &mut self.fonts) {
                    (slot.font, slot.style) = (spec.font, String::new());
                    changed = true;
                }
                ui.end_row();
                ui.label(t!("Text size"));
                ui.horizontal(|ui| {
                    changed |= super::kit::number(ui, 70.0, &mut slot.size, pakenoba_core::info::INFO_SIZE, " mm").on_hover_text(t!("The size it is set at when it fits")).changed();
                    ui.weak(format!("≈ {:.1} pt", slot.size * 72.0 / 25.4));
                });
                ui.end_row();
                ui.label(t!("Smallest size"));
                ui.horizontal(|ui| {
                    changed |= super::kit::number(ui, 70.0, &mut slot.min_size, pakenoba_core::info::INFO_SIZE, " mm").on_hover_text(t!("When the contents do not fit, the text is made smaller, but never below this size (legal labels have a minimum size)")).changed();
                    ui.weak(format!("≈ {:.1} pt", slot.min_size * 72.0 / 25.4));
                });
                ui.end_row();
                ui.label(t!("Mark height"));
                ui.horizontal(|ui| {
                    changed |= super::kit::number(ui, 70.0, &mut slot.mark_size, pakenoba_core::info::MARK_SIZE, " mm").on_hover_text(t!("The height of the marks in this block. Each mark has its own minimum (CE: 5 mm)")).changed();
                });
                ui.end_row();
                ui.label(t!("Color"));
                let mut color = egui::Color32::from_rgb(slot.color[0], slot.color[1], slot.color[2]);
                if ui.color_edit_button_srgba(&mut color).changed() {
                    slot.color = [color.r(), color.g(), color.b()];
                    changed = true;
                }
                ui.end_row();
                ui.label(t!("Lines"));
                changed |= ui.checkbox(&mut slot.frame, t!("Frame and row lines")).changed();
                ui.end_row();
                // 見出しの列の幅（自動か、mm）。枠ぜんたいの幅は、枠の四隅を引いて変える。
                ui.label(t!("Label column width"));
                ui.horizontal(|ui| {
                    let mut auto = slot.label_width.is_none();
                    if ui.checkbox(&mut auto, t!("Auto")).on_hover_text(t!("Fit the longest label. Turn off to set the width; longer labels then wrap")).changed() {
                        slot.label_width = if auto { None } else { Some(art.label_width_used.max(5.0)) };
                        changed = true;
                    }
                    if let Some(w) = &mut slot.label_width {
                        changed |= super::kit::number(ui, 70.0, w, 2.0..=art.size_mm[0].max(4.0), " mm").changed();
                    }
                });
                ui.end_row();
                // 塗り: 枠全体の地、見出しの列、いちばん上の見出しの帯。暗い塗りの上の文字は白になる。
                // 名前は「何を塗るか」が分かる形に（チェックで出るのは塗りで、列や帯そのものではない）。
                let has_title = !slot.title.trim().is_empty();
                for (label, tip, which) in [
                    (t!("Fill (whole block)"), t!("Fill the whole block. Text on a dark fill is drawn in white"), 0),
                    (t!("Fill (label column)"), t!("Fill the cells of the label column (left). Text on a dark fill is drawn in white"), 1),
                    (t!("Fill (behind the title)"), t!("Fill the band behind the title. Only shows when the block has a title"), 2),
                ] {
                    ui.label(label);
                    if which == 2 && !has_title {
                        super::kit::caption(ui, t!("Set a title to use this"));
                        ui.end_row();
                        continue;
                    }
                    let value = match which {
                        0 => &mut slot.fill,
                        1 => &mut slot.head_fill,
                        _ => &mut slot.title_fill,
                    };
                    ui.horizontal(|ui| {
                        let mut on = value.is_some();
                        if ui.checkbox(&mut on, "").on_hover_text(tip).changed() {
                            *value = on.then_some(match which {
                                0 => [255, 255, 255],
                                1 => [235, 235, 235],
                                _ => [30, 30, 30],
                            });
                            changed = true;
                        }
                        if let Some(c) = value {
                            let mut color = egui::Color32::from_rgb(c[0], c[1], c[2]);
                            if ui.color_edit_button_srgba(&mut color).changed() {
                                *c = [color.r(), color.g(), color.b()];
                                changed = true;
                            }
                        }
                    });
                    ui.end_row();
                }
            });
            // QR コード（枠に QR コードの項目があるときだけ）。
            let info = self.effective_info();
            let qr_value = slot.pick(&info).iter().find(|f| f.kind == FieldKind::Qr).map(|f| f.value.clone());
            if let Some(value) = qr_value {
                ui.add_space(4.0);
                changed |= qr_settings(ui, &mut slot.qr, &value, art.size_mm[0] - art.label_width_used);
            }
            // 入れる項目。
            ui.add_space(4.0);
            ui.label(t!("Fields in this block"));
            let mut all = slot.fields.is_empty();
            if ui.checkbox(&mut all, t!("All fields, in order")).changed() {
                slot.fields = if all { Vec::new() } else { self.effective_info().fields.iter().map(|f| f.key.clone()).collect() };
                changed = true;
            }
            if !all {
                let all_fields = self.effective_info();
                for field in &all_fields.fields {
                    let mut on = slot.fields.contains(&field.key);
                    let name = if field.label.trim().is_empty() { field.key.clone() } else { field.label.clone() };
                    if ui.checkbox(&mut on, name).changed() {
                        if on {
                            // 表示データの並びの順に入れる。
                            slot.fields.push(field.key.clone());
                            let order: Vec<&str> = all_fields.fields.iter().map(|f| f.key.as_str()).collect();
                            slot.fields.sort_by_key(|k| order.iter().position(|o| o == k).unwrap_or(usize::MAX));
                        } else {
                            slot.fields.retain(|k| k != &field.key);
                        }
                        changed = true;
                    }
                }
            }
        });
        slot.min_size = slot.min_size.min(slot.size);
        if slot.pick(&self.effective_info()).is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, t!("No fields go in this block. Check the fields to show, or pick All fields."));
        }
        // バーコードと QR コードを、別の枠に分ける（JAN は裏面の右下に、一括表示とは分けて置くことが多い）。
        let info = self.effective_info();
        let codes_inside = slot.pick(&info).iter().any(|f| matches!(f.kind, FieldKind::Barcode(_) | FieldKind::Qr));
        let others_inside = slot.pick(&info).iter().any(|f| !matches!(f.kind, FieldKind::Barcode(_) | FieldKind::Qr));
        let mut split = false;
        if codes_inside && others_inside && !locked {
            ui.add_space(4.0);
            split = ui
                .button(t!("Move the barcode to its own block"))
                .on_hover_text(t!("The barcode usually goes on its own at the lower right of the back, apart from the information table. Makes a block with only the barcode and QR code there"))
                .clicked();
        }
        // 組んだ結果。
        ui.add_space(4.0);
        if (art.used_size - art.slot.size).abs() > 0.01 && !art.overflow {
            ui.weak(t!("Made smaller to fit: {:.2} mm (≈ {:.1} pt)", art.used_size, art.used_size * 72.0 / 25.4));
        }
        for note in &art.notes {
            ui.colored_label(ui.visuals().warn_fg_color, note);
        }
        if self.workspace != super::Workspace::Info && ui.button(t!("Edit the contents…")).on_hover_text(t!("Opens the Info step, where the product information is entered")).clicked() {
            self.go_to(super::Workspace::Info);
        }
        if changed {
            self.set_slot(index, slot);
            if !self.editing {
                self.history.record(earlier);
            }
            self.editing = true;
        } else if split {
            self.split_codes(index);
        }
    }

    /// 枠 `index` のバーコードと QR コードを、同じ面の右下の、別の枠に分ける（元に戻す記録は 1 回）。新しい枠の番号。
    pub(super) fn split_codes(&mut self, index: usize) -> Option<usize> {
        let Some(Picture::Info(art)) = self.decals.get(index).map(|d| &d.picture) else { return None };
        let slot = art.slot.clone();
        let info = self.effective_info();
        let picked: Vec<&InfoField> = slot.pick(&info);
        let is_code = |f: &InfoField| matches!(f.kind, FieldKind::Barcode(_) | FieldKind::Qr);
        let codes: Vec<String> = picked.iter().filter(|f| is_code(f)).map(|f| f.key.clone()).collect();
        let rest: Vec<String> = picked.iter().filter(|f| !is_code(f)).map(|f| f.key.clone()).collect();
        if codes.is_empty() || rest.is_empty() {
            return None;
        }
        let outer = self.undo_batch.is_some();
        if !outer {
            self.undo_batch = Some(false);
        }
        self.checkpoint();
        self.set_slot(index, InfoSlot { fields: rest, ..slot.clone() });
        let panel = self.decals[index].decal.panel;
        let room = self.panel_size(panel);
        // EAN-13 の 100 % は、余白を含めて約 37 × 26 mm。
        let size = [42.0f32.min(room[0] * 0.9), 32.0f32.min(room[1] * 0.9)];
        let code_slot = InfoSlot { fields: codes, title: String::new(), frame: false, fill: None, head_fill: None, title_fill: None, ..slot };
        let new = self.add_info_block(Some(panel), Some(code_slot), Some(size));
        // 面の右下（端から 8 mm 以上あける）。
        let at = |room: f32, size: f32| ((room - 8.0 - size / 2.0) / room).clamp(0.5, 1.0);
        self.decals[new].decal.at = [at(room[0], size[0]), 1.0 - at(room[1], size[1])];
        if !outer {
            self.undo_batch = None;
        }
        self.refresh_info();
        Some(new)
    }

    /// 表示データの値を変えたことを記録する（打っている間は 1 回ぶんにまとめる）。
    fn info_edited(&mut self, earlier: super::Snapshot) {
        if !self.editing {
            self.history.record(earlier);
        }
        self.editing = true;
        self.refresh_info();
    }

    /// ラベルの工程の「ラベルの内容」のパネル（組み替えられるパネル。dock.rs）: 項目と値。
    pub(super) fn label_content_body(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("label-content").auto_shrink([false, false]).show(ui, |ui| {
            super::theme::panel_body().show(ui, |ui| {
                super::kit::compact(ui);
                self.label_content(ui);
            });
        });
    }

    fn label_content(&mut self, ui: &mut egui::Ui) {
        {
            match self.active_variant() {
                Some(v) => super::kit::caption(ui, &t!("Values you change now apply only to \"{}\". Labels, kinds and new fields apply to every variant.", v.name)),
                None if !self.variants.list.is_empty() => super::kit::caption(ui, t!("Showing the shared values. Pick a variant at the top to change its values only.")),
                None => super::kit::caption(ui, t!("Enter the product information here. Info blocks on the package show it.")),
            };
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("info-preset").selected_text(t!("Add fields from a template")).width(200.0).show_ui(ui, |ui| {
                    for preset in InfoPreset::ALL {
                        if ui.selectable_label(false, preset.label()).clicked() {
                            let earlier = self.snapshot();
                            if self.info.add_preset(preset) > 0 {
                                self.history.record(earlier);
                                self.refresh_info();
                            }
                        }
                    }
                });
                if ui.button(t!("Add a field")).clicked() {
                    self.checkpoint();
                    let key = self.info.new_key("field");
                    self.info.fields.push(InfoField { key, label: t!("New field").to_owned(), value: String::new(), kind: FieldKind::Text, required: false });
                }
                if ui.button(t!("Import CSV…")).on_hover_text(t!("Two columns (field, value) fill this variant. A header row starting with \"variant\" and one row per variant fills each variant (missing ones are made).")).clicked()
                    && let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv", "txt"]).pick_file()
                {
                    match self.import_info_csv(&path) {
                        Ok(done) => self.say(import_message(&done)),
                        Err(e) => self.say(e),
                    }
                }
            });
            ui.add_space(6.0);
            self.series_section(ui);
            super::kit::heading(ui, t!("Fields"));
            self.series_rows(ui);
            self.info_rows(ui);
        }
    }

    /// シリーズから受け継いだ項目（案件で上書きしていないもの）。値を変えると、案件で上書きする。
    fn series_rows(&mut self, ui: &mut egui::Ui) {
        let Some(series) = self.series_info().cloned() else { return };
        let inherited: Vec<InfoField> = series.fields.iter().filter(|f| self.info.field(&f.key).is_none()).cloned().collect();
        for field in &inherited {
            let earlier = self.snapshot();
            let mut value = field.value.clone();
            let mut changed = false;
            egui::Frame::new().inner_margin(egui::Margin::symmetric(4, 4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(if field.label.trim().is_empty() { &field.key } else { &field.label });
                    ui.weak(kind_label(field.kind));
                    ui.label(egui::RichText::new(t!("Series")).small().color(super::TEAL)).on_hover_text(t!("Inherited from the series. Changing the value here overrides it for this package"));
                });
                if field.kind == FieldKind::Marks {
                    ui.weak(field.value.replace('\n', ", "));
                } else {
                    changed |= ui.add(egui::TextEdit::multiline(&mut value).desired_rows(1).desired_width(f32::INFINITY)).changed();
                }
                ui.weak(&field.key);
            });
            ui.separator();
            if changed {
                self.override_series_field(field, value);
                self.info_edited(earlier);
            }
        }
    }

    fn info_rows(&mut self, ui: &mut egui::Ui) {
        if self.info.fields.is_empty() && self.series_info().is_none_or(|s| s.fields.is_empty()) {
            ui.weak(t!("No fields yet. Add fields from a template, or add them one by one."));
            return;
        }
        let common = self.variants.common_info.clone();
        let series_info = self.series_info().cloned();
        let own = self.info.clone();
        let series_movable = self.series.as_ref().is_some_and(|s| s.file.is_some());
        let mut to_series: Option<String> = None;
        let mut to_move: Option<String> = None;
        let mut action: Option<(usize, i8)> = None;
        let n = self.info.fields.len();
        for i in 0..n {
            let earlier = self.snapshot();
            let mut field = self.info.fields[i].clone();
            let varied = common.as_ref().and_then(|c| c.field(&field.key)).is_some_and(|c| c.value != field.value);
            let mut changed = false;
            let mut reset = false;
            egui::Frame::new().stroke(egui::Stroke::new(1.0, super::theme::CONTROL_EDGE)).corner_radius(4.0).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    // 見出し（太字、枠なし）。右に、種類、必須、並べ替えと削除のメニュー。
                    let width = (ui.available_width() - 150.0).max(80.0);
                    changed |= ui.add(egui::TextEdit::singleline(&mut field.label).font(egui::FontId::proportional(13.0)).frame(egui::Frame::NONE).desired_width(width).hint_text(t!("Label"))).changed();
                    if varied {
                        ui.label(egui::RichText::new("◆").color(super::theme::ACCENT)).on_hover_text(t!("Changed only in this variant"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("⋯", |ui| {
                            if ui.add_enabled(i > 0, egui::Button::new(t!("Move up"))).clicked() {
                                action = Some((i, -1));
                                ui.close();
                            }
                            if ui.add_enabled(i + 1 < n, egui::Button::new(t!("Move down"))).clicked() {
                                action = Some((i, 1));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(t!("Remove this field")).clicked() {
                                action = Some((i, 0));
                                ui.close();
                            }
                        });
                        let chip = egui::RichText::new(t!("Required")).size(11.0).color(if field.required { super::theme::TEXT } else { super::theme::FAINT });
                        if ui.selectable_label(field.required, chip).on_hover_text(t!("Check that this field is filled in and printed in an info block")).clicked() {
                            field.required = !field.required;
                            changed = true;
                        }
                        egui::ComboBox::from_id_salt(("info-kind", i)).selected_text(kind_label(field.kind)).width(84.0).show_ui(ui, |ui| {
                            for kind in KINDS {
                                if ui.selectable_label(field.kind == kind, kind_label(kind)).clicked() && field.kind != kind {
                                    field.kind = kind;
                                    changed = true;
                                }
                            }
                        });
                    });
                });
                if field.kind == FieldKind::Marks {
                    changed |= self.marks_editor(ui, i, &mut field.value);
                } else {
                    let hint = match field.kind {
                        FieldKind::Barcode(_) => t!("Number (the check digit is added when left out)"),
                        FieldKind::Qr => t!("URL or text"),
                        _ => t!("Value"),
                    };
                    let edit = if matches!(field.kind, FieldKind::Text) { egui::TextEdit::multiline(&mut field.value).desired_rows(1) } else { egui::TextEdit::singleline(&mut field.value) };
                    changed |= ui.add(edit.desired_width(f32::INFINITY).hint_text(hint)).changed();
                }
                if field.kind == FieldKind::Qr
                    && !field.value.trim().is_empty()
                    && let Err(e) = pakenoba_core::info::qr(&field.value)
                {
                    ui.colored_label(ui.visuals().warn_fg_color, e);
                }
                if let FieldKind::Barcode(symbology) = field.kind
                    && !field.value.trim().is_empty()
                {
                    match pakenoba_core::info::barcode(symbology, &field.value) {
                        Ok(code) if code.digits != field.value.trim() => {
                            ui.weak(t!("Printed as {}", code.digits));
                        }
                        Ok(_) => {}
                        Err(e) => {
                            ui.colored_label(ui.visuals().warn_fg_color, e);
                        }
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&field.key).size(10.5).color(super::theme::FAINT)).on_hover_text(t!("The field's name, used by import and AI"));
                    if varied && ui.small_button(t!("Back to the shared value")).clicked() {
                        reset = true;
                    }
                    match pakenoba_core::series::origin(series_info.as_ref(), &own, &field.key) {
                        pakenoba_core::series::Origin::Overridden => {
                            ui.label(egui::RichText::new(t!("Overrides the series")).small().color(super::TEAL));
                            if ui.small_button(t!("Back to the series value")).clicked() {
                                to_series = Some(field.key.clone());
                            }
                        }
                        pakenoba_core::series::Origin::Project if series_movable && ui.small_button(t!("Move to the series")).on_hover_text(t!("Every package in the series will use this value")).clicked() => {
                            to_move = Some(field.key.clone());
                        }
                        _ => {}
                    }
                });
            });
            ui.add_space(4.0);
            if reset && let Some(c) = common.as_ref().and_then(|c| c.field(&field.key)) {
                self.checkpoint();
                self.info.fields[i].value = c.value.clone();
                self.refresh_info();
            } else if changed {
                self.info.fields[i] = field;
                self.info_edited(earlier);
            }
        }
        if let Some(key) = to_series {
            self.back_to_series(&key);
        }
        if let Some(key) = to_move {
            self.move_to_series(&key);
        }
        if let Some((i, step)) = action {
            self.checkpoint();
            match step {
                0 => {
                    let key = self.info.fields.remove(i).key;
                    // 表示枠の中の、その項目の指定も外す。
                    for d in &mut self.decals {
                        if let Picture::Info(art) = &d.picture
                            && art.slot.fields.contains(&key)
                        {
                            let mut slot = art.slot.clone();
                            slot.fields.retain(|k| k != &key);
                            d.picture = Picture::Info(Arc::new(InfoArt::waiting(&slot)));
                        }
                    }
                }
                -1 => self.info.fields.swap(i, i - 1),
                _ => self.info.fields.swap(i, i + 1),
            }
            self.refresh_info();
        }
    }

    /// 表示マークの項目の値の編集: 並んだマーク（✕ で外す）と、素材から足すメニュー、公式の入手先。変えたら真。
    fn marks_editor(&mut self, ui: &mut egui::Ui, index: usize, value: &mut String) -> bool {
        let mut names = pakenoba_core::info::mark_names(value);
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let mut remove = None;
            for (k, name) in names.iter().enumerate() {
                let found = mark_art(&self.assets, name, 64.0).is_some();
                let text = if found { format!("{name}  ✕") } else { format!("⚠ {name}  ✕") };
                let chip = ui.add(egui::Button::new(text).small());
                let chip = if found { chip.on_hover_text(t!("Click to remove")) } else { chip.on_hover_text(t!("Not in the assets. Add the official artwork to the assets with this name.")) };
                if chip.clicked() {
                    remove = Some(k);
                }
            }
            if let Some(k) = remove {
                names.remove(k);
                changed = true;
            }
            // 素材（取り込んだ画像と SVG）から足す。
            let choices: Vec<String> = (0..self.assets.len()).filter(|&a| !self.assets[a].bundled && matches!(self.assets[a].picture, Picture::Image { .. })).map(|a| self.asset_title(a)).filter(|t| !names.contains(t)).collect();
            egui::ComboBox::from_id_salt(("info-marks", index)).selected_text(t!("Add a mark")).width(120.0).show_ui(ui, |ui| {
                if choices.is_empty() {
                    ui.weak(t!("No artwork in the assets yet. Drop the official mark files (SVG is best) into the window first."));
                }
                for title in choices {
                    if ui.selectable_label(false, &title).clicked() {
                        names.push(title);
                        changed = true;
                    }
                }
            });
        });
        egui::CollapsingHeader::new(t!("Where to get the official marks")).id_salt(("info-mark-sources", index)).show(ui, |ui| {
            ui.weak(t!("PAKENOBA does not include these marks: their exact shapes come from the official artwork, and most may only be used on products that meet the rules. Download them, then drop them into the window to add them to the assets."));
            for (mark, url, rule) in pakenoba_core::info::MARK_SOURCES {
                ui.horizontal_wrapped(|ui| {
                    ui.hyperlink_to(pakenoba_i18n::tr(mark), url);
                    ui.weak(pakenoba_i18n::tr(rule));
                });
            }
            ui.weak(t!("China CCC is not listed: the CCC mark may only be printed after applying to the certification body."));
        });
        if changed {
            *value = names.join("\n");
        }
        changed
    }

    /// ラベルの工程の「ラベル枠」のパネル: 枠の一覧（レイヤーの欄と同じ行の形）と、選んだ枠の設定。
    pub(super) fn label_blocks_body(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("label-blocks").auto_shrink([false, false]).show(ui, |ui| {
            super::theme::panel_body().show(ui, |ui| {
                super::kit::compact(ui);
                super::kit::caption(ui, t!("Areas on the package where the product information goes."));
                ui.add_space(4.0);
                if ui.button(format!("＋ {}", t!("Place an info block"))).clicked() {
                    self.add_info_block(None, None, None);
                }
                ui.add_space(6.0);
                let blocks = self.info_blocks();
                if blocks.is_empty() {
                    super::kit::caption(ui, t!("No info blocks yet."));
                }
                for &index in &blocks {
                    let label = self.layer_label(index);
                    let problem = matches!(&self.decals[index].picture, Picture::Info(art) if art.overflow || !art.notes.is_empty());
                    let selected = self.selected == Some(index);
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::click());
                    let painter = ui.painter();
                    let fill = if selected { super::theme::SELECTED } else if response.hovered() { super::theme::HOVER } else { egui::Color32::TRANSPARENT };
                    painter.rect_filled(rect, 3.0, fill);
                    super::icons::draw_label_block(painter, egui::pos2(rect.left() + 14.0, rect.center().y), egui::Stroke::new(1.0, super::theme::MUTED));
                    painter.text(egui::pos2(rect.left() + 30.0, rect.center().y), egui::Align2::LEFT_CENTER, &label, egui::FontId::proportional(12.0), super::theme::TEXT);
                    if problem {
                        painter.text(egui::pos2(rect.right() - 8.0, rect.center().y), egui::Align2::RIGHT_CENTER, "⚠", egui::FontId::proportional(12.0), super::theme::WARN);
                    }
                    if response.clicked() {
                        self.select_only(Some(index));
                    }
                }
                if let Some(index) = self.selected.filter(|i| blocks.contains(i)) {
                    ui.add_space(6.0);
                    let locked = self.decals[index].layer.locked;
                    self.info_block_properties(ui, index, locked);
                }
            });
        });
    }

    /// ラベルの工程の「ラベルの検査」のパネル。
    pub(super) fn label_check_body(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("label-check").auto_shrink([false, false]).show(ui, |ui| {
            super::theme::panel_body().show(ui, |ui| {
                super::kit::compact(ui);
                self.info_check(ui);
            });
        });
    }

    /// CSV から表示データに流し込む。
    pub(super) fn import_info_csv(&mut self, path: &Path) -> Result<Imported, String> {
        let bytes = std::fs::read(path).map_err(|e| t!("Could not read {}: {e}", path.display()))?;
        let text = String::from_utf8(bytes).map_err(|_| t!("{} is not UTF-8 text. Save the CSV as UTF-8.", path.display()).to_owned())?;
        self.import_info_rows(&parse_csv(&text))
    }

    /// 表の行から流し込む。
    /// - はじめの行のはじめの値が `variant`（か「バリエーション」）なら、残りの値は項目（名前か見出し）、続く行はバリエーションごとの値。
    /// - そうでなければ、1 行 1 項目（項目、値）。いま選んでいるバリエーションの値になる。知らない項目は足す。
    pub(super) fn import_info_rows(&mut self, rows: &[Vec<String>]) -> Result<Imported, String> {
        let Some(head) = rows.first() else { return Err(t!("The file has no rows").to_owned()) };
        let by_variant = head.first().is_some_and(|c| matches!(c.trim().to_lowercase().as_str(), "variant" | "バリエーション"));
        let outer = self.undo_batch.is_some();
        if !outer {
            self.undo_batch = Some(false);
        }
        let mut done = Imported::default();
        if by_variant {
            let keys: Vec<String> = head[1..].iter().map(|c| self.field_for(c.trim(), &mut done)).collect();
            let back_to = self.variants.active;
            for row in &rows[1..] {
                let name = row.first().map(|c| c.trim().to_owned()).unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                match self.variants.list.iter().find(|v| v.name == name).map(|v| v.id) {
                    Some(id) => self.select_variant(Some(id)),
                    None => {
                        self.select_variant(None);
                        self.add_variant(Some(name.clone()));
                    }
                }
                for (key, value) in keys.iter().zip(row.iter().skip(1)) {
                    if let Some(field) = self.info.field_mut(key) {
                        field.value = value.trim().to_owned();
                        done.values += 1;
                    }
                }
                done.variants.push(name);
            }
            self.select_variant(back_to);
        } else {
            self.checkpoint();
            for row in rows {
                let (Some(name), value) = (row.first(), row.get(1)) else { continue };
                if name.trim().is_empty() {
                    continue;
                }
                let key = self.field_for(name.trim(), &mut done);
                if let Some(field) = self.info.field_mut(&key) {
                    field.value = value.map(|v| v.trim().to_owned()).unwrap_or_default();
                    done.values += 1;
                }
            }
        }
        if !outer {
            self.undo_batch = None;
        }
        self.refresh_info();
        Ok(done)
    }

    /// 名前か見出しで項目を探す。なければ、その見出しで足す。項目の名前を返す。
    fn field_for(&mut self, name: &str, done: &mut Imported) -> String {
        if let Some(f) = self.info.fields.iter().find(|f| f.key == name || f.label.trim() == name) {
            return f.key.clone();
        }
        let key = if valid_key(name) { name.to_owned() } else { self.info.new_key(name) };
        // バリエーションを選んでいる間に足した項目は、共通にも入る（値は空）。
        if let Some(common) = &mut self.variants.common_info {
            common.fields.push(InfoField { key: key.clone(), label: name.to_owned(), value: String::new(), kind: FieldKind::Text, required: false });
        }
        self.info.fields.push(InfoField { key: key.clone(), label: name.to_owned(), value: String::new(), kind: FieldKind::Text, required: false });
        done.added += 1;
        key
    }
}

/// QR コードの設定（大きさ、誤り訂正、ドットの数、地）。変えたら真。`room` は値の列の幅（mm）。
fn qr_settings(ui: &mut egui::Ui, qr: &mut pakenoba_core::info::QrStyle, value: &str, room: f32) -> bool {
    use pakenoba_core::info::{QR_QUIET, QR_SIZE, QrEcc, qr_modules_of, qr_with};
    let mut changed = false;
    super::kit::caption(ui, t!("QR code"));
    egui::Grid::new("info-qr").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        // 大きさ（余白を含む 1 辺）。
        ui.label(t!("QR size"));
        ui.horizontal(|ui| {
            let mut auto = qr.size.is_none();
            if ui.checkbox(&mut auto, t!("Auto")).on_hover_text(t!("Fit the value column, up to 25 mm")).changed() {
                qr.size = if auto { None } else { Some(room.clamp(*QR_SIZE.start(), 25.0)) };
                changed = true;
            }
            if let Some(size) = &mut qr.size {
                changed |= super::kit::number(ui, 70.0, size, QR_SIZE, " mm").on_hover_text(t!("One side, including the white margin around the code")).changed();
            }
        });
        ui.end_row();
        // 誤り訂正。
        ui.label(t!("Error correction"));
        let name = |e: QrEcc| match e {
            QrEcc::Low => t!("L (7 %)"),
            QrEcc::Medium => t!("M (15 %)"),
            QrEcc::Quartile => t!("Q (25 %)"),
            QrEcc::High => t!("H (30 %)"),
        };
        egui::ComboBox::from_id_salt("info-qr-ecc").selected_text(name(qr.ecc)).show_ui(ui, |ui| {
            for e in QrEcc::ALL {
                changed |= ui.selectable_value(&mut qr.ecc, e, name(e)).changed();
            }
        })
        .response
        .on_hover_text(t!("How much of the code can be dirty or missing and still read. Higher needs more dots"));
        ui.end_row();
        // ドットの数（型番）。
        ui.label(t!("Dots"));
        let made = qr_with(value, qr);
        let used = made.as_ref().map(|c| c.size).unwrap_or(0);
        let text = |v: u8| if v == 0 { t!("Auto (fewest)").to_owned() } else { let n = qr_modules_of(v); t!("{n} × {n} (version {v})", n = n, v = v).to_owned() };
        egui::ComboBox::from_id_salt("info-qr-version").selected_text(text(qr.version)).height(300.0).show_ui(ui, |ui| {
            for v in 0..=40u8 {
                changed |= ui.selectable_value(&mut qr.version, v, text(v)).changed();
            }
        })
        .response
        .on_hover_text(t!("More dots read the same text but each dot is smaller. If the text does not fit, more are used"));
        ui.end_row();
        ui.label("");
        match &made {
            Ok(_) => {
                let side = qr.size.unwrap_or_else(|| room.min(25.0));
                let module = side / (used + 2 * QR_QUIET) as f32;
                super::kit::caption(ui, &t!("{n} × {n} dots, one dot ≈ {m:.2} mm", n = used, m = module));
            }
            Err(e) => super::kit::caption(ui, e),
        }
        ui.end_row();
        // 地。
        ui.label(t!("Background"));
        changed |= ui.checkbox(&mut qr.clear, t!("Transparent")).on_hover_text(t!("Do not paint the white square behind the code. Only for light paper or artwork: dark ground does not scan")).changed();
        ui.end_row();
    });
    changed
}

/// 表示マークの絵を、素材から引く（素材の見出しか名前で。大文字と小文字は区別しない）。
/// SVG の素材は、ほしい細かさで描き直す。
pub(super) fn mark_art(assets: &[super::assets::Asset], name: &str, long: f32) -> crate::infoblock::MarkArt {
    let wanted = name.trim().to_lowercase();
    let asset = assets.iter().find(|a| {
        let title = a.stored.as_ref().and_then(|s| s.label.clone()).unwrap_or_else(|| super::assets::tidy_name(&a.name));
        title.to_lowercase() == wanted || a.name.to_lowercase() == wanted || std::path::Path::new(&a.name).file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == wanted)
    })?;
    let Picture::Image { w, h, rgba, vector } = &asset.picture else { return None };
    if *vector
        && let Some(svg) = crate::vector::svg_of(rgba)
        && let Ok((w, h, fine)) = crate::vector::decode_svg_long(svg.as_bytes(), long.clamp(64.0, 4096.0))
    {
        return Some((w, h, Arc::new(fine)));
    }
    Some((*w, *h, rgba.clone()))
}

/// 流し込みの結果を知らせる文。
pub(super) fn import_message(done: &Imported) -> String {
    let mut message = t!("Imported {} value(s)", done.values);
    if done.added > 0 {
        message.push_str(&t!(", added {} field(s)", done.added));
    }
    if !done.variants.is_empty() {
        message.push_str(&t!(" for {} variant(s): {}", done.variants.len(), done.variants.join(", ")));
    }
    message
}

/// 表示データの JSON（コマンドの結果）。
pub(super) fn info_json(data: &InfoData) -> serde_json::Value {
    serde_json::Value::Array(data.fields.iter().map(|f| serde_json::json!({ "key": f.key, "label": f.label, "value": f.value, "kind": f.kind.name(), "required": f.required })).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csvを読む() {
        let rows = parse_csv("\u{feff}a,b\r\n\"c,1\",\"say \"\"hi\"\"\nnext\"\n\n,\n");
        assert_eq!(rows, vec![vec!["a".to_owned(), "b".to_owned()], vec!["c,1".to_owned(), "say \"hi\"\nnext".to_owned()]]);
    }

    #[test]
    fn 表示枠を置き_データを変えると組み直し_バリエーションごとに値を持つ() {
        let mut app = App::new(&super::super::Initial::default());
        let index = app.add_info_block(None, None, Some([80.0, 60.0]));
        assert_eq!(app.info.fields.len(), 8, "ひな形が入る");
        let Picture::Info(first) = app.decals[index].picture.clone() else { panic!() };
        assert_eq!(first.rows.len(), 8);
        app.info.field_mut("model").unwrap().value = "HA-30".into();
        app.refresh_info();
        let Picture::Info(second) = app.decals[index].picture.clone() else { panic!() };
        assert!(!Arc::ptr_eq(&first, &second), "値が変わったら組み直す");

        // 1 行 1 項目の流し込み（知らない項目は足す）。
        let model_label = app.info.field("model").unwrap().label.clone();
        let done = app.import_info_rows(&[vec![model_label, "HA-31".into()], vec!["Wattage".into(), "10 W".into()]]).unwrap();
        assert_eq!((done.values, done.added), (2, 1));
        assert_eq!(app.info.field("model").unwrap().value, "HA-31");
        assert_eq!(app.info.field("wattage").unwrap().value, "10 W");

        // バリエーションごとの流し込み。
        let done = app.import_info_rows(&[vec!["variant".into(), "model".into()], vec!["日本向け".into(), "HA-31/JP".into()], vec!["EU".into(), "HA-31/EU".into()]]).unwrap();
        assert_eq!(done.variants, ["日本向け", "EU"]);
        assert!(app.variants.active.is_none(), "流し込んだあとは、もとの共通に戻る");
        assert_eq!(app.info.field("model").unwrap().value, "HA-31");
        let eu = app.variants.list.iter().find(|v| v.name == "EU").unwrap().id;
        app.select_variant(Some(eu));
        assert_eq!(app.info.field("model").unwrap().value, "HA-31/EU");
        // 保存して開き直しても、値はバリエーションごと。
        let project = app.project().unwrap();
        assert_eq!(project.info.field("model").unwrap().value, "HA-31");
        let mut again = App::new(&super::super::Initial::default());
        again.apply_project(project);
        assert_eq!(again.variants.active, Some(eu));
        assert_eq!(again.info.field("model").unwrap().value, "HA-31/EU");
        again.select_variant(None);
        assert_eq!(again.info.field("model").unwrap().value, "HA-31");
        assert!(again.decals.iter().any(|d| matches!(&d.picture, Picture::Info(art) if art.rows.len() == 9)));
        // 元に戻すと、値も戻る。
        again.undo();
        assert_eq!(again.variants.active, Some(eu));
    }

    #[test]
    fn コマンドで表示データを入れ_表示枠を置く() {
        let mut app = App::new(&super::super::Initial::default());
        let added = app.run_command("person", "info.field.add", serde_json::json!({ "preset": "appliance_eu" })).unwrap();
        assert_eq!(added["added"].as_array().unwrap().len(), 7);
        app.run_command("person", "info.set", serde_json::json!({ "values": { "model": "HA-30", "ean": "490123456789" } })).unwrap();
        assert!(app.run_command("person", "info.set", serde_json::json!({ "values": { "nothing": "x" } })).is_err());
        app.run_command("person", "info.set", serde_json::json!({ "values": { "power": "10 W" }, "add": true })).unwrap();
        let layer = app.run_command("person", "info_block.add", serde_json::json!({ "fields": ["model", "power", "ean"], "size": [70, 50], "title": "Specifications" })).unwrap();
        assert_eq!(layer["kind"], "info_block");
        assert_eq!(layer["info_block"]["fields"], serde_json::json!(["model", "power", "ean"]));
        assert_eq!(layer["overflow"], false);
        let id = layer["id"].as_u64().unwrap();
        let small = app.run_command("person", "info_block.set", serde_json::json!({ "id": id, "text_size": 4, "min_size": 3 })).unwrap();
        assert_eq!(small["info_block"]["text_size"], 4.0);
        let info = app.run_command("person", "info.get", serde_json::json!({})).unwrap();
        assert_eq!(info["fields"].as_array().unwrap().iter().find(|f| f["key"] == "ean").unwrap()["kind"], "ean13");
        app.run_command("person", "info.field.remove", serde_json::json!({ "key": "power" })).unwrap();
        let Picture::Info(art) = &app.decals.last().unwrap().picture else { panic!() };
        assert_eq!(art.slot.fields, ["model", "ean"], "枠の中の指定からも外れる");
    }

    #[test]
    #[ignore]
    fn 見本の案件を作る() {
        let mut app = App::new(&super::super::Initial::default());
        let index = app.add_info_block(None, Some(InfoSlot { title: "仕様".into(), ..InfoSlot::default() }), Some([70.0, 95.0]));
        for (k, v) in [("product", "USB スピーカー"), ("model", "USP-01/BK"), ("rating", "DC 5 V 2 A（USB 給電）"), ("origin", "中国"), ("maker", "株式会社パケノバ"), ("address", "〒100-0001 東京都千代田区千代田 1-1"), ("contact", "support@example.com"), ("jan", "490123456789")] {
            app.info.field_mut(k).unwrap().value = v.to_owned();
        }
        app.refresh_info();
        let Picture::Info(art) = &app.decals[index].picture else { panic!() };
        eprintln!("used {} overflow {} notes {:?}", art.used_size, art.overflow, art.notes);
        let rows: Vec<InfoField> = art.slot.pick(&app.info).into_iter().cloned().collect();
        let refs: Vec<&InfoField> = rows.iter().collect();
        let big = crate::infoblock::render(&mut app.fonts, &art.slot, &refs, &mut |_, _| None, [70.0, 95.0], 8.0, 1e8);
        let mut flat = big.rgba.to_vec();
        for p in flat.chunks_exact_mut(4) {
            let a = p[3] as u32;
            for c in p.iter_mut().take(3) {
                *c = ((*c as u32 * a + 255 * (255 - a)) / 255) as u8;
            }
            p[3] = 255;
        }
        std::fs::write("/tmp/info_block.png", super::super::outputs::png_bytes(big.w as u32, big.h as u32, &flat).unwrap()).unwrap();
        let project = app.project().unwrap();
        let file = std::fs::File::create("/tmp/info.pknb").unwrap();
        project.write(std::io::BufWriter::new(file)).unwrap();
    }

    #[test]
    fn svgの素材をマークとして細かく描く() {
        let mut app = App::new(&super::super::Initial::default());
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><rect x="1" y="1" width="38" height="18" rx="3" fill="none" stroke="#000" stroke-width="2"/><circle cx="10" cy="10" r="5" fill="#000"/><circle cx="30" cy="10" r="5" fill="#000"/></svg>"##;
        let picture = super::super::decode_image(svg).unwrap();
        app.assets.push(super::super::assets::Asset { name: "Sample.svg".into(), picture, size: [40.0, 20.0], thumb: None, bundled: false, stored: None });
        let (w, h, _) = mark_art(&app.assets, "sample", 800.0).expect("ファイル名でも見つかる");
        assert_eq!((w, h), (800, 400), "SVG は、ほしい細かさで描き直す");
        assert!(mark_art(&app.assets, "nothing", 100.0).is_none());

        app.info.fields.push(InfoField { key: "support".into(), label: "サポート".into(), value: "https://example.com/support".into(), kind: FieldKind::Qr, required: false });
        app.info.fields.push(InfoField { key: "marks".into(), label: "マーク".into(), value: "Sample\nSample".into(), kind: FieldKind::Marks, required: false });
        let index = app.add_info_block(None, Some(InfoSlot { mark_size: 7.0, ..InfoSlot::default() }), Some([60.0, 45.0]));
        let Picture::Info(art) = &app.decals[index].picture else { panic!() };
        assert!(art.notes.is_empty(), "{:?}", art.notes);
        if std::env::var_os("PAKENOBA_SAMPLE").is_some() {
            let mut flat = art.rgba.to_vec();
            for p in flat.chunks_exact_mut(4) {
                let a = p[3] as u32;
                for c in p.iter_mut().take(3) {
                    *c = ((*c as u32 * a + 255 * (255 - a)) / 255) as u8;
                }
                p[3] = 255;
            }
            std::fs::write("/tmp/info_marks.png", super::super::outputs::png_bytes(art.w as u32, art.h as u32, &flat).unwrap()).unwrap();
        }
    }

    #[test]
    #[ignore = "付属の見本（ラベル）の元を /tmp に作る"]
    fn ラベルの見本の元を作る() {
        let mut app = App::new(&super::super::Initial::default());
        app.run_command("person", "decal.add", serde_json::json!({ "shape": { "kind": "rect", "fill": "#14213d" }, "panel": "背面", "size": [400, 400] })).unwrap();
        app.run_command("person", "decal.add", serde_json::json!({ "shape": { "kind": "rect", "fill": "#14213d" }, "panel": "正面", "size": [400, 400] })).unwrap();
        app.run_command("person", "decal.add", serde_json::json!({ "text": { "text": "USB SPEAKER", "size": 9, "color": "#ffffff" }, "panel": "正面", "at": [0.5, 0.6], "size": [90, 14] })).unwrap();
        app.run_command("person", "decal.add", serde_json::json!({ "text": { "text": "USP-01", "size": 5, "color": "#fca311" }, "panel": "正面", "at": [0.5, 0.48], "size": [40, 8] })).unwrap();
        app.run_command("person", "info.field.add", serde_json::json!({ "preset": "appliance_jp" })).unwrap();
        for (key, value) in [
            ("product", "USB スピーカー"),
            ("model", "USP-01/BK"),
            ("rating", "DC 5 V 2 A（USB 給電）"),
            ("origin", "中国"),
            ("maker", "株式会社パケノバ"),
            ("address", "〒100-0001 東京都千代田区千代田 1-1"),
            ("contact", "support@example.com"),
            ("jan", "490123456789"),
        ] {
            app.info.field_mut(key).unwrap().value = value.to_owned();
        }
        app.refresh_info();
        let block = app.run_command(
            "person",
            "info_block.add",
            serde_json::json!({ "panel": "背面", "at": [0.3, 0.5], "size": [96, 66], "title": "仕様", "color": "#1a1a1a", "fill": "#ffffff", "head_fill": "#e8edf3", "title_fill": "#fca311" }),
        )
        .unwrap();
        app.run_command("person", "info_block.split_codes", serde_json::json!({ "id": block["id"] })).unwrap();
        app.info_rule = pakenoba_core::info::SizeRule::Custom(6.0);
        let project = app.project().unwrap();
        project.write(std::io::BufWriter::new(std::fs::File::create("/tmp/label_sample.pknb").unwrap())).unwrap();
    }
}
