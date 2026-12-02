//! 作業の履歴（Photoshop の「ヒストリー」パネルと同じ考え方）と、上の帯の元に戻す・やり直すのボタン。
//!
//! - 元に戻す記録の 1 つずつに、操作の名前を付ける。コマンド（人の操作もエージェントもコマンドを通る）なら、
//!   操作の記録と同じ名前。コマンドを通らない操作は、フレームの終わりに、変える前と後の違いから名前を決める。
//! - 右の列の「履歴」のタブに、いちばん上の「開いたとき」から古い順に並べる。行を押すと、その操作のあとの状態まで
//!   まとめて戻す（進む）。いまより先の行は薄く出し、押せばやり直す。新しく変えると、先の行は消える。
//! - 「操作の記録」（表示 → 履歴の窓。案件に保存し、誰が何をしたかを残す）とは別のもの。こちらは保存しない。

use eframe::egui;
use pakenoba_i18n::t;

use pakenoba_core::material::{Finish, FinishKind};

use super::{App, Snapshot, icons, theme};
use crate::paint::Picture;

/// 消したレイヤーの名前（付けた名前か、文字の 1 行目。なければ種類）。
fn old_label(d: &super::Placed) -> String {
    if let Some(name) = &d.layer.name {
        return name.clone();
    }
    match &d.picture {
        Picture::Text(art) => art.spec.text.lines().next().unwrap_or("").chars().take(20).collect(),
        Picture::Shape(_) => t!("Shape").to_owned(),
        Picture::Info(_) => t!("Info block").to_owned(),
        Picture::Adjustment => t!("Adjustment").to_owned(),
        _ => t!("Image").to_owned(),
    }
}

/// 加工の種類の名前（「箔押し」「エンボス」など。印刷と取り違えないように、種類で呼ぶ）。
fn finish_kind(f: &Finish) -> &'static str {
    match (f.kind, f.deboss) {
        (FinishKind::Foil, _) => t!("foil stamping"),
        (FinishKind::Emboss, false) => t!("embossing"),
        (FinishKind::Emboss, true) => t!("debossing"),
        (FinishKind::SpotUv, _) => t!("spot UV"),
        (FinishKind::White, _) => t!("white ink"),
    }
}

impl App {
    /// フレームの終わり: このフレームで積んだ記録に、まだ名前がなければ、前後の違いから付ける。
    /// 名前は、変える前と後の違いから、何を（どのレイヤー、どの加工を）どう変えたかが分かる形で付ける
    /// （Photoshop のヒストリーと同じく「移動」「文字の編集」のような名詞の形）。違いから分からなければ、コマンドの名前のまま。
    pub(super) fn settle_history(&mut self) {
        if !self.history.fresh() {
            return;
        }
        let library = self.snapshot().library.len();
        let mut history = std::mem::take(&mut self.history);
        history.settle(|before| self.describe(before, library));
        self.history = history;
    }

    /// 変える前 `b` から、いまの状態への違いの名前。分からなければ None。
    fn describe(&self, b: &Snapshot, library: usize) -> Option<String> {
        let a = &self.decals;
        let named = |list: Vec<String>| -> String {
            match list.len() {
                0 => String::new(),
                1 => list[0].clone(),
                n => t!("{first} and {more} more", first = list[0], more = n - 1),
            }
        };
        if !b.dims.same_layout(&self.dims) {
            return Some(t!("Box type change").to_owned());
        }
        if b.dims != self.dims {
            return Some(t!("Dimensions change").to_owned());
        }
        if b.variants.active != self.variants.active {
            let name = self.active_variant().map(|v| v.name.clone()).unwrap_or_else(|| t!("Shared").to_owned());
            return Some(t!("Variant switch ({name})"));
        }
        if self.variants.list.len() != b.variants.list.len() {
            return Some(if self.variants.list.len() > b.variants.list.len() {
                let name = self.variants.list.iter().find(|v| !b.variants.list.iter().any(|o| o.id == v.id)).map(|v| v.name.clone()).unwrap_or_default();
                t!("New variant ({name})")
            } else {
                let name = b.variants.list.iter().find(|v| !self.variants.list.iter().any(|o| o.id == v.id)).map(|v| v.name.clone()).unwrap_or_default();
                t!("Variant deleted ({name})")
            });
        }
        if self.variants.list.iter().zip(&b.variants.list).any(|(x, y)| x.name != y.name) {
            return Some(t!("Variant renamed").to_owned());
        }
        if library > b.library.len() {
            return Some(t!("Asset import").to_owned());
        }
        let index_of = |id: u32| a.iter().position(|d| d.layer.id == id);
        if a.len() > b.decals.len() {
            let new: Vec<String> = (0..a.len()).filter(|&i| !b.decals.iter().any(|d| d.layer.id == a[i].layer.id)).map(|i| self.layer_label(i)).collect();
            return Some(t!("Place ({})", named(new)));
        }
        if a.len() < b.decals.len() {
            let gone: Vec<String> = b.decals.iter().filter(|d| index_of(d.layer.id).is_none()).map(old_label).collect();
            return Some(t!("Delete layer ({})", named(gone)));
        }
        let base_id = |x: &Option<super::base::BaseArt>| x.as_ref().map(|b| b.file.id().to_owned());
        if (0..2).any(|i| base_id(&self.bases[i]) != base_id(&b.bases[i])) {
            return Some(t!("Dieline artwork change").to_owned());
        }
        if a.iter().map(|d| d.layer.id).ne(b.decals.iter().map(|d| d.layer.id)) {
            let moved: Vec<String> = (0..a.len()).filter(|&i| b.decals.get(i).is_none_or(|d| d.layer.id != a[i].layer.id)).map(|i| self.layer_label(i)).take(1).collect();
            return Some(t!("Stacking order ({})", named(moved)));
        }
        // ここからは、同じ並びのレイヤーの中身の違い。変わったレイヤーの名前を添える。
        let changed = |test: &dyn Fn(&super::Placed, &super::Placed) -> bool| -> Vec<usize> { (0..a.len()).filter(|&i| test(&a[i], &b.decals[i])).collect() };
        let names = |list: &[usize]| named(list.iter().map(|&i| self.layer_label(i)).collect());
        let edited = changed(&|x, y| !super::variants::same_picture(&x.picture, &y.picture));
        if let Some(&first) = edited.first() {
            let what = match &a[first].picture {
                Picture::Text(_) => t!("Edit text ({})", names(&edited)),
                Picture::Shape(_) => t!("Edit shape ({})", names(&edited)),
                Picture::Info(_) => t!("Edit info block ({})", names(&edited)),
                Picture::Adjustment => t!("Edit adjustment ({})", names(&edited)),
                _ => t!("Replace image ({})", names(&edited)),
            };
            return Some(what);
        }
        let flipped = changed(&|x, y| x.back != y.back);
        if !flipped.is_empty() {
            return Some(t!("Move to the other side ({})", names(&flipped)));
        }
        let placed = changed(&|x, y| x.decal != y.decal);
        if let Some(&first) = placed.first() {
            let (x, y) = (&a[first].decal, &b.decals[first].decal);
            let resized = x.size != y.size;
            let turned = x.angle != y.angle;
            let moved = x.at != y.at || x.panel != y.panel;
            let list = names(&placed);
            return Some(match (moved, resized, turned) {
                (_, false, false) => t!("Move ({list})"),
                (false, true, false) => t!("Scale ({list})"),
                (false, false, true) => t!("Rotate ({list})"),
                _ => t!("Transform ({list})"),
            });
        }
        let shown = changed(&|x, y| x.layer.hidden != y.layer.hidden);
        if let Some(&first) = shown.first() {
            return Some(if a[first].layer.hidden { t!("Hide ({})", names(&shown)) } else { t!("Show ({})", names(&shown)) });
        }
        let layer = |test: &dyn Fn(&pakenoba_core::project::Layer, &pakenoba_core::project::Layer) -> bool| changed(&|x, y| test(&x.layer, &y.layer));
        for (list, label) in [
            (layer(&|x, y| x.name != y.name), t!("Rename layer")),
            (layer(&|x, y| x.opacity != y.opacity), t!("Opacity")),
            (layer(&|x, y| x.fill != y.fill), t!("Fill opacity")),
            (layer(&|x, y| x.blend != y.blend), t!("Blend mode")),
            (layer(&|x, y| x.locked != y.locked || x.lock_pixels != y.lock_pixels || x.lock_position != y.lock_position), t!("Lock")),
            (layer(&|x, y| x.clipped != y.clipped), t!("Clipping mask")),
            (layer(&|x, y| x.mask != y.mask), t!("Layer mask")),
            (layer(&|x, y| x.adjust != y.adjust), t!("Adjustment")),
            (layer(&|x, y| x.depth != y.depth), t!("Group")),
            (layer(&|x, y| x.tile != y.tile), t!("Repeat pattern")),
            (layer(&|x, y| x != y), t!("Layer settings")),
        ] {
            if !list.is_empty() {
                return Some(t!("{label} ({list})", list = names(&list)));
            }
        }
        if self.finishes.len() != b.finishes.len() {
            return Some(if self.finishes.len() > b.finishes.len() {
                let i = (0..self.finishes.len()).find(|&i| !b.finishes.iter().any(|f| f.id == self.finishes[i].id)).unwrap_or(self.finishes.len() - 1);
                t!("New {kind} ({name})", kind = finish_kind(&self.finishes[i]), name = self.finish_label(i).replace('（', "・").replace('）', ""))
            } else {
                let gone = b.finishes.iter().find(|f| !self.finishes.iter().any(|g| g.id == f.id)).unwrap_or(&b.finishes[0]);
                t!("Delete {kind}", kind = finish_kind(gone))
            });
        }
        if let Some(i) = (0..self.finishes.len()).find(|&i| self.finishes[i] != b.finishes[i]) {
            let (x, y) = (&self.finishes[i], &b.finishes[i]);
            let name = self.finish_label(i).replace('（', "・").replace('）', "");
            return Some(if x.hidden != y.hidden {
                if x.hidden { t!("Hide {kind} ({name})", kind = finish_kind(x)) } else { t!("Show {kind} ({name})", kind = finish_kind(x)) }
            } else {
                t!("Edit {kind} ({name})", kind = finish_kind(x))
            });
        }
        if self.info != b.info {
            let fields: Vec<String> = self
                .info
                .fields
                .iter()
                .filter(|f| b.info.fields.iter().find(|g| g.key == f.key) != Some(f))
                .map(|f| if f.label.trim().is_empty() { f.key.clone() } else { f.label.trim().to_owned() })
                .collect();
            return Some(if self.info.fields.len() != b.info.fields.len() || fields.is_empty() { t!("Product information fields").to_owned() } else { t!("Edit product information ({})", named(fields)) });
        }
        if library != b.library.len() {
            return Some(t!("Asset replaced").to_owned());
        }
        None
    }

    /// 履歴の `target` 番目（0 は開いたとき）の状態まで、まとめて戻す（進む）。
    pub(super) fn jump_history(&mut self, target: usize) {
        while self.history.depth() > target && self.history.can_undo() {
            self.undo();
        }
        while self.history.depth() < target && self.history.can_redo() {
            self.redo();
        }
    }

    /// 右の列の「履歴」のタブの中身。
    pub(super) fn history_list(&mut self, ui: &mut egui::Ui) {
        let labels: Vec<String> = self.history.labels().into_iter().map(|l| l.unwrap_or(t!("Edit")).to_owned()).collect();
        let current = self.history.depth();
        let first = if self.history.trimmed { t!("(Earlier steps are no longer kept)") } else { t!("Opened") };
        let mut jump = None;
        egui::ScrollArea::vertical().id_salt("history-steps").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (k, label) in std::iter::once(first).chain(labels.iter().map(String::as_str)).enumerate() {
                let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::click());
                let painter = ui.painter();
                if k == current {
                    painter.rect_filled(rect, 0.0, theme::SELECTED);
                } else if response.hovered() {
                    painter.rect_filled(rect, 0.0, theme::HOVER);
                }
                painter.hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, theme::ROW_LINE));
                // いまより先（やり直せる操作）は薄く。
                let color = if k > current { theme::FAINT } else { theme::TEXT };
                painter.text(egui::pos2(rect.left() + 12.0, rect.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.5), color);
                let tip = if k == current {
                    t!("The state you see now")
                } else if k < current {
                    t!("Click to go back to right after this step (Ctrl+Z steps back one at a time)")
                } else {
                    t!("Click to redo up to this step")
                };
                if response.on_hover_text(tip).clicked() {
                    jump = Some(k);
                }
            }
        });
        if let Some(k) = jump {
            self.jump_history(k);
        }
    }

    /// 上の帯の、保存、元に戻す、やり直すのボタン（Office のクイックアクセスと同じ考え方）。
    pub(super) fn undo_redo_buttons(&mut self, ui: &mut egui::Ui) {
        let size = egui::vec2(26.0, 24.0);
        let unsaved = self.unsaved();
        let tip = if unsaved { t!("Save (Ctrl+S) — there are unsaved changes") } else { t!("Save (Ctrl+S)") };
        let response = icons::bare_button(ui, size, false, !self.is_saving(), tip, icons::draw_save);
        if unsaved {
            // 保存していない変更があれば、右上に小さな点。
            ui.painter().circle_filled(response.rect.right_top() + egui::vec2(-6.0, 6.0), 2.5, theme::ACCENT);
        }
        if response.clicked() {
            self.file.action = Some(super::file::FileAction::Save);
        }
        ui.add_space(6.0);
        let back = self.history.can_undo();
        let tip = if back { t!("Undo (Ctrl+Z)") } else { t!("Nothing to undo") };
        if icons::bare_button(ui, size, false, back, tip, icons::draw_undo).clicked() {
            self.undo();
        }
        let ahead = self.history.can_redo();
        let tip = if ahead { t!("Redo (Ctrl+Shift+Z)") } else { t!("Nothing to redo") };
        if icons::bare_button(ui, size, false, ahead, tip, icons::draw_redo).clicked() {
            self.redo();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Initial;
    use super::*;

    #[test]
    fn 履歴に操作の名前が並び_押した手順まで戻せる() {
        let mut app = App::new(&Initial::default());
        let (_, text) = super::super::samples::SAMPLES[3];
        assert!(app.apply_project(pakenoba_core::project::Project::from_text(text).unwrap().project).is_empty());
        let before = app.decals.len();
        // コマンドを通る操作（名前はコマンドの名前）。
        app.person("decal.add", serde_json::json!({ "builtin": "logo", "panel": "正面" })).expect("added");
        app.settle_history();
        // コマンドを通らない操作（名前は前後の違いから）。
        app.checkpoint();
        app.decals[0].layer.hidden = !app.decals[0].layer.hidden;
        app.settle_history();
        app.checkpoint();
        app.decals[0].decal.at[0] += 0.1;
        app.settle_history();
        let labels: Vec<String> = app.history.labels().into_iter().map(|l| l.unwrap().to_owned()).collect();
        // 名前は、何をどう変えたか（どのレイヤーか）まで分かる形。
        let added = (0..app.decals.len()).rfind(|&i| matches!(app.decals[i].picture, crate::paint::Picture::Logo)).map(|i| app.layer_label(i)).unwrap();
        let first = app.layer_label(0);
        let shown = if app.decals[0].layer.hidden { t!("Hide ({})", first) } else { t!("Show ({})", first) };
        assert_eq!(labels, [t!("Place ({})", added), shown, t!("Move ({list})", list = first)]);
        // 1 つ目のあと（柄を足したあと）まで戻す。
        app.jump_history(1);
        assert_eq!(app.history.depth(), 1);
        assert_eq!(app.decals.len(), before + 1);
        // 開いたときまで戻して、また最後まで進む。
        app.jump_history(0);
        assert_eq!(app.decals.len(), before);
        app.jump_history(3);
        assert_eq!(app.history.depth(), 3);
        assert_eq!(app.history.labels().len(), 3);
    }
}
