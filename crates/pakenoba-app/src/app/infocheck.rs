//! 表示データの検査: 必須の項目が埋まっているか、表示枠の文字が決まりの大きさより小さくないか。
//! 見つけたことを知らせるだけで、直したり、止めたりはしない（最終の判断は人がする）。

use pakenoba_core::info::{InfoSlot, Measure};
use pakenoba_core::template::Role;

use eframe::egui;
use pakenoba_core::info::SizeRule;

use super::App;
use pakenoba_i18n::t;
use crate::paint::Picture;

/// 見つけたことの重さ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    /// 決まりに合っていない（直すべきこと）。
    Problem,
    /// 確かめてほしいこと（見積もりや、測れなかったこと）。
    Caution,
}

#[derive(Clone, Debug)]
pub(super) struct Finding {
    pub level: Level,
    pub text: String,
    /// 関わる表示枠（レイヤーの番号）。押すと選ぶ。
    pub block: Option<usize>,
}

/// 多角形の面積（mm²）。
fn polygon_area(points: &[[f32; 2]]) -> f32 {
    let n = points.len();
    let mut sum = 0.0;
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        sum += a[0] * b[1] - b[0] * a[1];
    }
    (sum * 0.5).abs()
}

/// 表示枠の入れる項目の名前（空ならすべて）を、項目が入るかで見る。
fn picks(slot: &InfoSlot, key: &str) -> bool {
    slot.fields.is_empty() || slot.fields.iter().any(|k| k == key)
}

impl App {
    /// 外側の面（箱の役割が「面」のパネル）の面積の合計と、いちばん大きい面（cm²）。
    pub(super) fn face_areas(&self) -> (f32, f32) {
        let areas: Vec<f32> = self.template.panels.iter().filter(|p| p.role == Role::Face).map(|p| polygon_area(&p.outline) / 100.0).collect();
        (areas.iter().sum(), areas.iter().copied().fold(0.0, f32::max))
    }

    /// 表示の工程の右の欄: 検査の決まりと、見つけたこと。
    pub(super) fn info_check(&mut self, ui: &mut egui::Ui) {
        let mut rule = self.info_rule;
        let same = |a: SizeRule, b: SizeRule| a.key() == b.key();
        egui::ComboBox::from_id_salt("info-rule").selected_text(rule.name()).wrap_mode(egui::TextWrapMode::Truncate).width(ui.available_width()).show_ui(ui, |ui| {
            for choice in SizeRule::CHOICES {
                if ui.selectable_label(same(rule, choice), choice.name()).clicked() && !same(rule, choice) {
                    rule = choice;
                }
            }
        });
        if let SizeRule::Custom(pt) = &mut rule {
            ui.horizontal(|ui| {
                ui.label(t!("Smallest text"));
                ui.add(egui::DragValue::new(pt).range(2.0..=72.0).speed(0.1).suffix(" pt"));
            });
        }
        if rule != self.info_rule {
            self.info_rule = rule;
        }
        if let Some(source) = rule.source() {
            super::kit::caption(ui, source);
        }
        let findings = self.info_findings();
        if findings.is_empty() {
            ui.label(egui::RichText::new(format!("✔ {}", t!("Nothing found"))).color(ui.visuals().weak_text_color()));
        }
        for finding in &findings {
            let (mark, color) = match finding.level {
                Level::Problem => ("⚠", ui.visuals().error_fg_color),
                Level::Caution => ("ℹ", ui.visuals().warn_fg_color),
            };
            let text = egui::RichText::new(format!("{mark} {}", finding.text)).color(color);
            match finding.block {
                Some(index) => {
                    if ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_text(t!("Select this info block")).clicked() {
                        self.select_only(Some(index));
                    }
                }
                None => {
                    ui.label(text);
                }
            }
        }
        ui.weak(t!("The check only points things out. The final decision is made by a person."));
    }

    /// 表示データを検査する。
    pub(super) fn info_findings(&mut self) -> Vec<Finding> {
        let mut out = Vec::new();
        let visible: Vec<usize> = self.info_blocks().into_iter().filter(|&i| !self.decals[i].layer.hidden).collect();
        let slots: Vec<(usize, InfoSlot)> = visible.iter().filter_map(|&i| if let Picture::Info(art) = &self.decals[i].picture { Some((i, art.slot.clone())) } else { None }).collect();

        // 必須の項目。バリエーションがあれば、それぞれで。
        let runs = self.variant_runs();
        let many = runs.len() > 1;
        let mut seen_missing: Vec<String> = Vec::new();
        for run in &runs {
            let info = self.inherited(&run.info);
            for field in info.fields.iter().filter(|f| f.required) {
                let label = if field.label.trim().is_empty() { field.key.clone() } else { field.label.trim().to_owned() };
                if field.value.trim().is_empty() {
                    let text = match (&run.name, many) {
                        (Some(name), true) => t!("The required field \"{label}\" is empty in the variant \"{name}\""),
                        _ => t!("The required field \"{label}\" is empty"),
                    };
                    out.push(Finding { level: Level::Problem, text, block: None });
                }
                if !slots.is_empty() && !slots.iter().any(|(_, slot)| picks(slot, &field.key)) && !seen_missing.contains(&field.key) {
                    seen_missing.push(field.key.clone());
                    out.push(Finding { level: Level::Problem, text: t!("The required field \"{label}\" is not in any shown info block"), block: None });
                }
            }
        }
        let has_required = runs.iter().any(|r| self.inherited(&r.info).fields.iter().any(|f| f.required));
        if has_required && slots.is_empty() {
            out.push(Finding { level: Level::Caution, text: t!("No info block is shown on the package, so the required fields are not printed").to_owned(), block: None });
        }

        // 文字の大きさ。
        let (printable, largest) = self.face_areas();
        if let Some(limit) = self.info_rule.limit(printable, largest) {
            if let Some(note) = &limit.area_note
                && !slots.is_empty()
            {
                out.push(Finding { level: Level::Caution, text: note.clone(), block: None });
            }
            for &(index, ref slot) in &slots {
                let Picture::Info(art) = &self.decals[index].picture else { continue };
                if art.rgba.is_empty() || art.used_size <= 0.0 {
                    continue;
                }
                let name = self.layer_label(index);
                let measured = match limit.measure {
                    Measure::Em => Some(art.used_size),
                    Measure::XHeight => self.fonts.x_height_ratio(&slot.font, &slot.style).map(|r| art.used_size * r),
                };
                match measured {
                    Some(mm) if mm + 0.005 < limit.min_mm => {
                        let text = match limit.measure {
                            Measure::Em => t!("\"{name}\": the text is {mm:.2} mm ({pt:.1} pt), smaller than {min}", pt = mm / pakenoba_core::info::DTP_POINT, min = limit.label),
                            Measure::XHeight => t!("\"{name}\": the x-height is {mm:.2} mm, smaller than {min}", min = limit.label),
                        };
                        out.push(Finding { level: Level::Problem, text, block: Some(index) });
                    }
                    Some(_) => {}
                    None => out.push(Finding { level: Level::Caution, text: t!("\"{name}\": the x-height of the font could not be read, so the size was not checked"), block: Some(index) }),
                }
                if art.overflow {
                    out.push(Finding { level: Level::Problem, text: t!("\"{name}\": the text does not fit in the block even at the smallest size"), block: Some(index) });
                }
            }
            if matches!(self.info_rule, pakenoba_core::info::SizeRule::UsProp65) {
                out.push(Finding { level: Level::Caution, text: t!("The warning must also be no smaller than the largest other consumer information on the package. Check that by eye.").to_owned(), block: None });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{Level, polygon_area};
    use crate::paint::Picture;
    use pakenoba_core::info::SizeRule;
    use serde_json::json;

    #[test]
    fn 必須の項目と文字の大きさを調べる() {
        let mut app = super::App::new(&super::super::Initial::default());
        app.run_command("person", "info.field.add", json!({ "preset": "appliance_jp" })).unwrap();
        assert!(app.info.field("model").unwrap().required);
        // 何も入れていない: 必須の項目が空。表示枠がない注意。
        let found = app.info_findings();
        assert_eq!(found.iter().filter(|f| f.level == Level::Problem).count(), 4, "{found:?}");
        assert!(found.iter().any(|f| f.level == Level::Caution));
        for key in ["product", "model", "rating", "maker"] {
            app.info.field_mut(key).unwrap().value = "x".into();
        }
        let layer = app.run_command("person", "info_block.add", json!({ "fields": ["product", "model", "rating"], "size": [70, 50] })).unwrap();
        let id = layer["id"].as_u64().unwrap();
        let found = app.info_findings();
        assert_eq!(found.iter().filter(|f| f.level == Level::Problem).count(), 1, "枠に入っていない必須の項目（製造者）: {found:?}");
        app.run_command("person", "info_block.set", json!({ "id": id, "fields": [] })).unwrap();
        assert!(app.info_findings().is_empty(), "{:?}", app.info_findings());
        // 文字の大きさ。自分で決めた 12 ポイントには足りない。
        let index = app.info_blocks()[0];
        let Picture::Info(art) = &app.decals[index].picture else { panic!() };
        if art.rgba.is_empty() {
            return; // フォントのない環境では描けない。
        }
        app.info_rule = SizeRule::Custom(12.0);
        let found = app.info_findings();
        assert!(found.iter().any(|f| f.level == Level::Problem && f.block == Some(index)), "{found:?}");
        app.info_rule = SizeRule::Custom(3.0);
        assert!(app.info_findings().iter().all(|f| f.level != Level::Problem));
        let checked = app.run_command("person", "info.check", json!({})).unwrap();
        assert_eq!(checked["rule"], "custom");
        // 保存して開き直しても、決まりと必須は残る。
        let project = app.project().unwrap();
        let mut again = super::App::new(&super::super::Initial::default());
        again.apply_project(project);
        assert_eq!(again.info_rule, SizeRule::Custom(3.0));
        assert!(again.info.field("maker").unwrap().required);
    }

    #[test]
    fn area_of_a_rectangle() {
        assert!((polygon_area(&[[0.0, 0.0], [100.0, 0.0], [100.0, 50.0], [0.0, 50.0]]) - 5000.0).abs() < 1e-3);
    }
}
