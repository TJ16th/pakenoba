//! 作業の履歴（Photoshop の「ヒストリー」パネルと同じ考え方）と、上の帯の元に戻す・やり直すのボタン。
//!
//! - 元に戻す記録の 1 つずつに、操作の名前を付ける。コマンド（人の操作もエージェントもコマンドを通る）なら、
//!   操作の記録と同じ名前。コマンドを通らない操作は、フレームの終わりに、変える前と後の違いから名前を決める。
//! - 右の列の「履歴」のタブに、いちばん上の「開いたとき」から古い順に並べる。行を押すと、その操作のあとの状態まで
//!   まとめて戻す（進む）。いまより先の行は薄く出し、押せばやり直す。新しく変えると、先の行は消える。
//! - 「操作の記録」（表示 → 履歴の窓。案件に保存し、誰が何をしたかを残す）とは別のもの。こちらは保存しない。

use eframe::egui;
use pakenoba_i18n::t;

use super::{App, Snapshot, icons, theme};

/// 変える前 `b` と後 `a` の違いから、操作の名前を決める（コマンドを通らなかった操作のため）。
fn describe(b: &Snapshot, a: &Snapshot) -> String {
    let s = |text: &str| text.to_owned();
    if !b.dims.same_layout(&a.dims) {
        return s(t!("Changed the box type"));
    }
    if b.dims != a.dims {
        return s(t!("Changed the dimensions"));
    }
    if b.variants.active != a.variants.active {
        return s(t!("Showed another variant"));
    }
    if a.variants.list.len() != b.variants.list.len() {
        return s(if a.variants.list.len() > b.variants.list.len() { t!("Added a variant") } else { t!("Removed a variant") });
    }
    if a.library.len() > b.library.len() {
        return s(t!("Imported an asset"));
    }
    if a.decals.len() != b.decals.len() {
        return s(if a.decals.len() > b.decals.len() { t!("Added artwork") } else { t!("Deleted layers") });
    }
    let base_id = |x: &Option<super::base::BaseArt>| x.as_ref().map(|b| b.file.id().to_owned());
    if (0..2).any(|i| base_id(&a.bases[i]) != base_id(&b.bases[i])) {
        return s(t!("Changed the dieline artwork"));
    }
    if a.decals.iter().map(|d| d.layer.id).ne(b.decals.iter().map(|d| d.layer.id)) {
        return s(t!("Changed the stacking order"));
    }
    let pairs = || a.decals.iter().zip(&b.decals);
    if pairs().any(|(x, y)| !super::variants::same_picture(&x.picture, &y.picture)) {
        return s(t!("Changed the content of a layer"));
    }
    if pairs().any(|(x, y)| x.decal != y.decal || x.back != y.back) {
        return s(t!("Moved, resized or rotated"));
    }
    if pairs().any(|(x, y)| x.layer.hidden != y.layer.hidden) {
        return s(t!("Showed or hid layers"));
    }
    if pairs().any(|(x, y)| x.layer != y.layer) {
        return s(t!("Changed layer settings"));
    }
    if a.finishes.len() != b.finishes.len() {
        return s(if a.finishes.len() > b.finishes.len() { t!("Added a finish (foil or embossing)") } else { t!("Removed a finish") });
    }
    if a.finishes != b.finishes {
        return s(t!("Changed a finish"));
    }
    if a.info != b.info {
        return s(t!("Changed the product information"));
    }
    if a.library.len() != b.library.len() {
        return s(t!("Replaced an asset"));
    }
    s(t!("Changed"))
}

impl App {
    /// フレームの終わり: このフレームで積んだ記録に、まだ名前がなければ、前後の違いから付ける。
    pub(super) fn settle_history(&mut self) {
        if !self.history.needs_label() {
            return;
        }
        let now = self.snapshot();
        self.history.settle(|before| describe(before, &now));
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
        let labels: Vec<String> = self.history.labels().into_iter().map(|l| l.unwrap_or(t!("Changed")).to_owned()).collect();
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
        assert_eq!(labels, [t!("Added artwork"), t!("Showed or hid layers"), t!("Moved, resized or rotated")]);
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
