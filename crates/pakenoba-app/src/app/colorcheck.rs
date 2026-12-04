//! 色覚の多様性の確かめ: いまの箱を、色覚の見え方ごとに並べた絵と、見分けにくさの検査。
//!
//! - 並べた絵（PNG）: そのまま、P 型、D 型、T 型、白黒の 5 つを、同じ視点の箱か展開図で並べる。
//! - 検査: 文字とその地のコントラスト（WCAG 2 の比）と、バリエーション同士の色の違い（CIE76 の ΔE）を、
//!   見え方ごとに測る。知らせるだけで、最終の判断は人がする。

use eframe::egui;
use pakenoba_core::project::TextAlign;
use pakenoba_i18n::t;

use super::App;
use super::compare::VariantView;
use super::infocheck::{Finding, Level};
use crate::paint::Picture;
use crate::proof::Page;
use crate::vision::{Vision, contrast, delta_e};

const INK: [u8; 3] = [24, 24, 27];
const MUTED: [u8; 3] = [113, 113, 122];
const RULE: [u8; 3] = [212, 212, 216];

/// 文字と地のコントラスト比が、これより低いと知らせる（WCAG 2 の大きな文字の下限）。
pub(super) const MIN_CONTRAST: f32 = 3.0;
/// バリエーションの違う所の色の差（ΔE）が、そのままでこれ以上あるのに、
const DISTINCT: f32 = 15.0;
/// ある見え方でこれより小さくなると、見分けにくいと知らせる。
const CLOSE: f32 = 12.0;

/// 色のおおよその代表（中央値）。
fn median(colors: &mut [[u8; 3]]) -> [u8; 3] {
    let mut out = [0; 3];
    for (k, slot) in out.iter_mut().enumerate() {
        colors.sort_unstable_by_key(|c| c[k]);
        *slot = colors[colors.len() / 2][k];
    }
    out
}

/// 透けている所を、紙の色で埋める（絵のない所は紙が見える）。
fn over_paper(art: &mut [u8], paper: [u8; 3]) {
    for px in art.chunks_exact_mut(4) {
        let a = px[3] as u32;
        for k in 0..3 {
            px[k] = ((px[k] as u32 * a + paper[k] as u32 * (255 - a) + 127) / 255) as u8;
        }
        px[3] = 255;
    }
}

impl App {
    /// 紙の表の色（sRGB）。
    fn paper_rgb(&self) -> [u8; 3] {
        crate::gpu::paper_colors(self.material.paper)[0].0
    }

    /// 書き出しと同じ展開図の絵を、紙の色の上に置いたもの（検査用）。
    fn sheet_on_paper(&mut self, view: &VariantView) -> Vec<u8> {
        let mut art = self.view_sheet(view);
        over_paper(&mut art, self.paper_rgb());
        art
    }

    /// いまの案件の状態（いま選んでいるバリエーション）。
    pub(super) fn current_view(&self) -> VariantView {
        let name = self.active_variant().map(|v| v.name.clone()).unwrap_or_else(|| self.project_name());
        VariantView { name, decals: self.decals.clone(), info: self.info.clone(), finishes: self.finishes.clone(), changes: Vec::new(), info_changes: Vec::new() }
    }

    /// 見え方ごとに並べた絵（幅は 16:9 の画像の大きさの設定に合わせる）。
    pub(super) fn vision_image(&mut self, ctx: &egui::Context) -> Result<(usize, usize, Vec<u8>), String> {
        let view = self.current_view();
        let (cols, rows) = (3usize, 2usize);
        let width_px = super::outputs::SHOT_SIZES[self.output.shot_size].1[0] as f32;
        let unit_w = 400.0;
        let ppm = width_px / unit_w;
        let (pad, label_h, title_h) = (6.0, 12.0, 14.0);
        let tile_w = (unit_w - pad * (cols as f32 + 1.0)) / cols as f32;
        let t = &self.template;
        let tile_h = if self.output.compare_3d { tile_w * 9.0 / 16.0 } else { tile_w * (t.max[1] - t.min[1]) / (t.max[0] - t.min[0]) };
        let height = title_h + pad + rows as f32 * (tile_h + label_h + pad);
        let shot_px = [(tile_w * ppm).round().max(16.0) as u32, (tile_h * ppm).round().max(9.0) as u32];
        // そのままの色で 1 回だけ描き、見え方ごとに色を移す。
        let (art, art_w, art_h) = if self.output.compare_3d {
            let Some(rs) = self.render_state.clone() else { return Err(t!("This PC cannot draw the box, so the image cannot be exported.").to_owned()) };
            let marks = self.clean_art(ctx, &rs);
            let shot = self.render_box(&rs, shot_px, self.open, self.yaw, [1.0, 1.0, 1.0, 1.0], false, None);
            self.restore_marks(marks);
            (shot?, shot_px[0] as usize, shot_px[1] as usize)
        } else {
            (self.view_sheet(&view), self.sheet.w, self.sheet.h)
        };
        let mut fonts = std::mem::take(&mut self.fonts);
        let mut page = Page::new([unit_w, height], ppm, &mut fonts);
        page.text(&mut fonts, &format!("{} — {}", self.project_name(), t!("Color vision")), 6.0, [pad, 4.0], 0.0, TextAlign::Left, INK);
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let right = page.measure(&mut fonts, &date, 3.5, 0.0)[0];
        page.text(&mut fonts, &date, 3.5, [unit_w - pad - right, 6.0], 0.0, TextAlign::Left, MUTED);
        for (i, v) in Vision::ALL.into_iter().enumerate() {
            let (col, row) = (i % cols, i / cols);
            let x = pad + col as f32 * (tile_w + pad);
            let y = title_h + pad + row as f32 * (tile_h + label_h + pad);
            let mut seen = art.clone();
            v.apply_rgba(&mut seen);
            if self.output.compare_3d {
                page.image(&seen, art_w, art_h, [x, y], [tile_w, tile_h]);
            } else {
                self.draw_sheet(&mut page, &mut fonts, &seen, &view, [x, y], [tile_w, tile_h], false);
            }
            page.frame([x, y, x + tile_w, y + tile_h], 0.2, RULE);
            page.text(&mut fonts, v.name(), 3.6, [x, y + tile_h + 2.0], tile_w, TextAlign::Center, INK);
        }
        // 6 つ目の枠に、注意書き。
        let (x, y) = (pad + 2.0 * (tile_w + pad), title_h + pad + tile_h + label_h + pad);
        let note = t!("The views are simulated with Machado et al. (2009) and are a guide only; real color vision differs from person to person. Do not tell things apart by color alone: add words, shapes or patterns.");
        page.text(&mut fonts, note, 3.0, [x + 2.0, y + 2.0], tile_w - 4.0, TextAlign::Left, MUTED);
        self.fonts = fonts;
        Ok(page.finish())
    }

    /// 見え方ごとに並べた絵を書き出す。
    pub(super) fn export_vision(&mut self, ctx: &egui::Context) {
        let Some(path) = self.ask_output(t!("Save the color vision check"), "PNG", "png", t!("color-vision")) else { return };
        match self.vision_image(ctx).and_then(|(w, h, rgba)| super::outputs::png_bytes(w as u32, h as u32, &rgba)).and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string())) {
            Ok(()) => self.say(t!("Saved {}", path.display())),
            Err(e) => self.say(t!("Could not save the image: {e}")),
        }
    }

    /// 色の見分けにくさを検査する。
    pub(super) fn color_findings(&mut self) -> Vec<Finding> {
        let mut out = Vec::new();
        self.text_contrast(&mut out);
        self.variant_colors(&mut out);
        out
    }

    /// 文字（表に置いた、見えている文字の柄）と、その下の地のコントラスト。
    /// 地は、その文字だけを隠して描いた展開図の、文字の枠の中の色の中央値。
    fn text_contrast(&mut self, out: &mut Vec<Finding>) {
        let (w, h) = (self.sheet.w, self.sheet.h);
        let frame = self.sheet.frame;
        let texts: Vec<usize> = (0..self.decals.len()).filter(|&i| !self.decals[i].back && !self.decals[i].layer.hidden && matches!(self.decals[i].picture, Picture::Text(_))).collect();
        for index in texts {
            let placed = &self.decals[index];
            let Picture::Text(text) = &placed.picture else { continue };
            let ink = text.spec.color;
            let quad = super::transform::corners(&placed.decal, &self.template, super::visible::of(placed)).map(|p| frame.to_px(p));
            let (x0, x1) = (quad.iter().map(|p| p[0]).fold(f32::MAX, f32::min), quad.iter().map(|p| p[0]).fold(f32::MIN, f32::max));
            let (y0, y1) = (quad.iter().map(|p| p[1]).fold(f32::MAX, f32::min), quad.iter().map(|p| p[1]).fold(f32::MIN, f32::max));
            let (x0, x1) = ((x0.floor().max(0.0) as usize).min(w), (x1.ceil().max(0.0) as usize).min(w));
            let (y0, y1) = ((y0.floor().max(0.0) as usize).min(h), (y1.ceil().max(0.0) as usize).min(h));
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let mut view = self.current_view();
            view.decals[index].layer.hidden = true;
            let art = self.sheet_on_paper(&view);
            let step = (((x1 - x0) * (y1 - y0)) as f32 / 40_000.0).sqrt().ceil().max(1.0) as usize;
            let mut ground = Vec::new();
            for y in (y0..y1).step_by(step) {
                for x in (x0..x1).step_by(step) {
                    let o = (y * w + x) * 4;
                    ground.push([art[o], art[o + 1], art[o + 2]]);
                }
            }
            if ground.is_empty() {
                continue;
            }
            let ground = median(&mut ground);
            let name = self.layer_label(index);
            let as_is = contrast(ink, ground);
            let (worst, low) = Vision::SIMULATED.into_iter().map(|v| (v, contrast(v.srgb(ink), v.srgb(ground)))).fold((Vision::Normal, as_is), |m, x| if x.1 < m.1 { x } else { m });
            if as_is < MIN_CONTRAST {
                out.push(Finding { level: Level::Problem, text: t!("\"{name}\": the contrast between the text and its background is {as_is:.1}:1, below {MIN_CONTRAST:.0}:1 even as is"), block: Some(index) });
            } else if low < MIN_CONTRAST {
                out.push(Finding { level: Level::Caution, text: t!("\"{name}\": the contrast drops to {low:.1}:1 in the {view} view ({as_is:.1}:1 as is)", view = worst.short()), block: Some(index) });
            }
            // 明るさの差はあっても、色の差だけで見分けている文字（赤い地に緑の文字など）。
            let hue_only = delta_e(ink, ground);
            if hue_only >= DISTINCT && as_is >= MIN_CONTRAST {
                for v in [Vision::Protan, Vision::Deutan, Vision::Tritan] {
                    let d = delta_e(v.srgb(ink), v.srgb(ground));
                    if d < CLOSE {
                        out.push(Finding { level: Level::Caution, text: t!("\"{name}\": the text and its background look alike in the {view} view (ΔE {d:.0}; {hue_only:.0} as is)", view = v.short()), block: Some(index) });
                        break;
                    }
                }
            }
        }
    }

    /// バリエーション同士で違う所の色が、見え方によって近くならないか。
    fn variant_colors(&mut self, out: &mut Vec<Finding>) {
        if self.variants.list.len() < 2 {
            return;
        }
        let views = self.variant_views();
        let arts: Vec<Vec<u8>> = views.iter().map(|v| self.sheet_on_paper(v)).collect();
        let n = self.sheet.w * self.sheet.h;
        let step = (n / 60_000).max(1);
        for a in 0..views.len() {
            for b in a + 1..views.len() {
                let (pa, pb) = (&arts[a], &arts[b]);
                let mut sums = [0.0f32; 5];
                let mut count = 0usize;
                for i in (0..n).step_by(step) {
                    let o = i * 4;
                    if pa[o + 3] < 128 || pb[o + 3] < 128 {
                        continue;
                    }
                    let (ca, cb) = ([pa[o], pa[o + 1], pa[o + 2]], [pb[o], pb[o + 1], pb[o + 2]]);
                    let d = delta_e(ca, cb);
                    if d < 10.0 {
                        continue;
                    }
                    count += 1;
                    sums[0] += d;
                    for (k, v) in Vision::SIMULATED.into_iter().enumerate() {
                        sums[k + 1] += delta_e(v.srgb(ca), v.srgb(cb));
                    }
                }
                // 違う所が全体の 1% に満たないなら、色ではなく、文字や小さな柄の違い。
                if count * 100 < (n / step) {
                    continue;
                }
                let mean = sums.map(|s| s / count as f32);
                if mean[0] < DISTINCT {
                    continue;
                }
                let close: Vec<String> = Vision::SIMULATED.into_iter().enumerate().filter(|(k, _)| mean[k + 1] < CLOSE).map(|(k, v)| format!("{} (ΔE {:.0})", v.short(), mean[k + 1])).collect();
                if !close.is_empty() {
                    let (x, y) = (&views[a].name, &views[b].name);
                    out.push(Finding {
                        level: Level::Caution,
                        text: t!("The variants \"{x}\" and \"{y}\" differ mainly by color (ΔE {d:.0}), and look alike in: {list}. Add a word, a pattern or a mark that tells them apart", d = mean[0], list = close.join(t!(", "))),
                        block: None,
                    });
                }
            }
        }
    }

    /// 出力の「色の見え方」の欄の、検査の結果。
    pub(super) fn color_findings_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button(t!("Check the colors")).on_hover_text(t!("Measures the contrast of text against its background, and how far apart the variants' colors stay, in each color vision")).clicked() {
                self.color_check = Some(self.color_findings());
            }
            if self.color_check.is_some() && ui.small_button(t!("Clear")).clicked() {
                self.color_check = None;
            }
        });
        let Some(findings) = self.color_check.clone() else { return };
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
                Some(index) if index < self.decals.len() => {
                    if ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_text(t!("Select this layer")).clicked() {
                        self.select_only(Some(index));
                    }
                }
                _ => {
                    ui.label(text);
                }
            }
        }
        ui.weak(t!("The check only points things out. The final decision is made by a person."));
    }
}

/// 見え方の名前の一覧（コマンドの説明用）。
pub(super) fn vision_keys() -> String {
    Vision::ALL.map(|v| v.key()).join(", ")
}

/// 見え方を名前から（コマンド用）。
pub(super) fn parse_vision(value: Option<&serde_json::Value>) -> Result<Vision, String> {
    match value.and_then(serde_json::Value::as_str) {
        None => Ok(Vision::Normal),
        Some(key) => Vision::from_key(key).ok_or_else(|| t!("\"vision\" is one of: {}", vision_keys())),
    }
}

#[cfg(test)]
mod tests {
    use super::super::infocheck::Level;
    use crate::paint::Picture;
    use serde_json::json;

    #[test]
    fn 文字のコントラストとバリエーションの色を調べる() {
        let mut app = super::App::new(&super::super::Initial::default());
        // 白い紙に、薄い灰色の文字（そのままでも低い）。
        let added = app.run_command("person", "decal.add", json!({ "text": { "text": "MATCHA", "size": 12, "color": "#dddddd" }, "size": [60, 20] })).unwrap();
        let index = app.decals.iter().position(|d| u64::from(d.layer.id) == added["id"].as_u64().unwrap()).unwrap();
        let Picture::Text(art) = &app.decals[index].picture else { panic!() };
        if art.rgba.is_empty() {
            return; // フォントのない環境では描けない。
        }
        let found = app.color_findings();
        assert!(found.iter().any(|f| f.level == Level::Problem && f.block == Some(index)), "{found:?}");
        // 黒い文字にすれば、知らせは出ない。
        app.run_command("person", "text.set", json!({ "id": added["id"], "color": "#000000" })).unwrap();
        assert!(app.color_findings().iter().all(|f| f.block != Some(index)), "{:?}", app.color_findings());
    }

    #[test]
    fn 赤と緑だけで分けたバリエーションを知らせる() {
        let mut app = super::App::new(&super::super::Initial::default());
        let band = app.run_command("person", "decal.add", json!({ "shape": { "kind": "rect", "fill": "#c0392b" }, "size": [200, 200] })).unwrap();
        let a = app.run_command("person", "variant.add", json!({ "name": "いちご" })).unwrap();
        app.run_command("person", "variant.add", json!({ "name": "メロン" })).unwrap();
        app.run_command("person", "shape_art.set", json!({ "id": band["id"], "fill": "#3a9a3a" })).unwrap();
        let found = app.color_findings();
        let hit = found.iter().find(|f| f.block.is_none() && f.text.contains("いちご") && f.text.contains("メロン"));
        assert!(hit.is_some_and(|f| f.level == Level::Caution), "{found:?}");
        // 青と黄なら、どの見え方でも分かれる（白黒は明るさが近いと出ることがあるので、色覚の型だけ見る）。
        app.run_command("person", "shape_art.set", json!({ "id": band["id"], "fill": "#f1c40f" })).unwrap();
        app.run_command("person", "variant.select", json!({ "id": a["id"] })).unwrap();
        app.run_command("person", "shape_art.set", json!({ "id": band["id"], "fill": "#1f3a93" })).unwrap();
        let found = app.color_findings();
        assert!(found.iter().all(|f| !(f.text.contains("P type") || f.text.contains("D type"))), "{found:?}");
        // 並べた絵（展開図）も作れる。
        app.output.compare_3d = false;
        let (w, h, rgba) = app.vision_image(&eframe::egui::Context::default()).unwrap();
        assert_eq!(rgba.len(), w * h * 4);
    }

    #[test]
    #[ignore = "見本の案件と絵を /tmp に作る（画面の確かめ用）"]
    fn 見本の案件を作る() {
        let mut app = super::App::new(&super::super::Initial::default());
        let band = app.run_command("person", "decal.add", json!({ "shape": { "kind": "rect", "fill": "#c0392b" }, "size": [150, 110] })).unwrap();
        app.run_command("person", "decal.add", json!({ "text": { "text": "FRUIT TEA", "size": 14, "color": "#2e8b57" }, "size": [110, 22] })).unwrap();
        app.run_command("person", "decal.add", json!({ "text": { "text": "100g", "size": 8, "color": "#d9d9d9" }, "at": [0.5, 0.85], "size": [40, 12] })).unwrap();
        app.run_command("person", "variant.add", json!({ "name": "いちご" })).unwrap();
        app.run_command("person", "variant.add", json!({ "name": "メロン" })).unwrap();
        app.run_command("person", "shape_art.set", json!({ "id": band["id"], "fill": "#3a9a3a" })).unwrap();
        for f in app.color_findings() {
            eprintln!("{:?} {}", f.level, f.text);
        }
        app.output.compare_3d = false;
        let (w, h, rgba) = app.vision_image(&eframe::egui::Context::default()).unwrap();
        std::fs::write("/tmp/cv.png", super::super::outputs::png_bytes(w as u32, h as u32, &rgba).unwrap()).unwrap();
        let project = app.project().unwrap();
        project.write(std::io::BufWriter::new(std::fs::File::create("/tmp/cv.pknb").unwrap())).unwrap();
    }
}
