//! バリエーションを並べて見る出力と、校正紙（設計は「バリエーションとシリーズの検討」の出力の表）。
//!
//! - 並べた絵（PNG）: すべてのバリエーションを、同じ視点の箱か、展開図（外側）で並べる。展開図では、
//!   共通と違うレイヤーに赤い枠と番号を付ける。
//! - 校正紙（PDF）: バリエーションごとに 1 ページ。展開図（違うところに番号）、表示データ（違う値に ◆）、
//!   変更の一覧、確認の欄。人が見て判を押すための紙。

use eframe::egui;
use pakenoba_core::info::InfoData;
use pakenoba_core::project::TextAlign;
use pakenoba_i18n::t;

use super::App;
use super::variants::apply;
use crate::art::{compose, sheet_lines};
use crate::paint::{Canvas, Marks, Placed, paint};
use crate::print::Paper;
use crate::proof::{Page, pages_pdf};

/// 共通と違うところの印の色。
const MARK: [u8; 3] = [220, 38, 38];
/// 文字の色。
const INK: [u8; 3] = [24, 24, 27];
const MUTED: [u8; 3] = [113, 113, 122];
const RULE: [u8; 3] = [212, 212, 216];

/// 共通と、何が違うか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    /// このバリエーションでは隠している。
    Hidden,
    /// このバリエーションでは見せている（共通では隠している）。
    Shown,
    /// 中身を差し替えている。
    Content,
}

/// 書き出す 1 つぶんの状態（バリエーション 1 つ。バリエーションがなければ、いまの案件）。
pub(super) struct VariantView {
    pub name: String,
    pub decals: Vec<Placed>,
    pub info: InfoData,
    pub finishes: Vec<pakenoba_core::material::Finish>,
    /// 共通と違うレイヤー（柄の番号と、違い）。
    pub changes: Vec<(usize, Vec<Change>)>,
    /// 共通と違う、表示データの項目の名前。
    pub info_changes: Vec<String>,
}

impl App {
    /// すべてのバリエーションの状態。バリエーションがなければ、いまの案件 1 つ。
    pub(super) fn variant_views(&self) -> Vec<VariantView> {
        if self.variants.list.is_empty() {
            return vec![VariantView { name: self.project_name(), decals: self.decals.clone(), info: self.info.clone(), finishes: self.finishes.clone(), changes: Vec::new(), info_changes: Vec::new() }];
        }
        let super::variants::Parts { decals: shared, list, info: shared_info, finishes: shared_finishes } = self.variant_parts();
        list.iter()
            .map(|v| {
                let decals = apply(&shared, &v.picks);
                let mut changes: Vec<(usize, Vec<Change>)> = Vec::new();
                for pick in &v.picks {
                    let Some(index) = decals.iter().position(|d| d.layer.id == pick.layer) else { continue };
                    let base = shared.iter().find(|d| d.layer.id == pick.layer);
                    let mut what = Vec::new();
                    if let Some(hidden) = pick.hidden
                        && base.is_some_and(|b| b.layer.hidden != hidden)
                    {
                        what.push(if hidden { Change::Hidden } else { Change::Shown });
                    }
                    if pick.picture.is_some() {
                        what.push(Change::Content);
                    }
                    if !what.is_empty() {
                        changes.push((index, what));
                    }
                }
                changes.sort_by_key(|(i, _)| *i);
                let info = shared_info.with_values(&v.info);
                let info_changes = v.info.iter().filter(|x| shared_info.field(&x.key).is_some_and(|f| f.value != x.value)).map(|x| x.key.clone()).collect();
                let finishes = super::variants::apply_finishes(&shared_finishes, &v.finishes);
                VariantView { name: v.name.clone(), decals, info, finishes, changes, info_changes }
            })
            .collect()
    }

    /// バリエーションの展開図（外側）の絵。表示枠は、そのバリエーションの値で組む。
    pub(super) fn view_sheet(&mut self, view: &VariantView) -> Vec<u8> {
        let kept = std::mem::replace(&mut self.decals, view.decals.clone());
        let kept_info = std::mem::replace(&mut self.info, view.info.clone());
        let kept_finishes = std::mem::replace(&mut self.finishes, view.finishes.clone());
        self.refresh_info();
        let (w, h) = (self.sheet.w, self.sheet.h);
        let art = compose(&self.sheet, self.custom[0].as_deref(), false, |rgba| paint(&self.surface, &self.template, &self.decals, Marks::default(), false, Canvas::output(w, h, rgba)));
        self.decals = kept;
        self.info = kept_info;
        self.finishes = kept_finishes;
        self.refresh_info();
        art
    }

    /// 展開図を、ページの `at`（左上）から、`room`（幅と高さ）に収めて描き、切り線と折り線、違いの印を重ねる。
    /// 描いた大きさ（mm）を返す。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_sheet(&self, page: &mut Page, fonts: &mut crate::text::Fonts, art: &[u8], view: &VariantView, at: [f32; 2], room: [f32; 2], marks: bool) -> [f32; 2] {
        let t = &self.template;
        let size = [t.max[0] - t.min[0], t.max[1] - t.min[1]];
        let s = (room[0] / size[0]).min(room[1] / size[1]);
        let drawn = [size[0] * s, size[1] * s];
        let at = [at[0] + (room[0] - drawn[0]) / 2.0, at[1] + (room[1] - drawn[1]) / 2.0];
        page.image(art, self.sheet.w, self.sheet.h, at, drawn);
        let to_page = |p: [f32; 2]| [at[0] + (p[0] - t.min[0]) * s, at[1] + (t.max[1] - p[1]) * s];
        let (cuts, folds) = sheet_lines(t);
        let line = (0.25 * s).clamp(0.1, 0.4);
        for (a, b) in &cuts {
            page.polyline(&[to_page(*a), to_page(*b)], false, line, [40, 40, 46], 0.0);
        }
        for (a, b) in &folds {
            page.polyline(&[to_page(*a), to_page(*b)], false, line, [0, 140, 217], 1.5);
        }
        if marks {
            for (n, (index, _)) in view.changes.iter().enumerate() {
                let placed = &view.decals[*index];
                if placed.back {
                    continue;
                }
                let corners = super::transform::corners(&placed.decal, t, [-1.0, -1.0, 1.0, 1.0]).map(to_page);
                page.polyline(&corners, true, 0.5, MARK, 1.2);
                // 番号（変更の一覧と同じ）。左上に近い角に。
                let top = corners.iter().copied().fold([f32::MAX, f32::MAX], |m, c| if c[1] + c[0] * 0.1 < m[1] + m[0] * 0.1 { c } else { m });
                let label = format!("{}", n + 1);
                let size = 3.2;
                let box_w = page.measure(fonts, &label, size, 0.0)[0] + 1.6;
                page.fill([top[0] - 0.6, top[1] - size * 1.4, top[0] - 0.6 + box_w, top[1] - 0.2], MARK);
                page.text(fonts, &label, size, [top[0] + 0.2, top[1] - size * 1.35], 0.0, TextAlign::Left, [255, 255, 255]);
            }
        }
        drawn
    }

    /// 変更の一覧の文（「レイヤーの名前: 隠す、中身を差し替え」）。
    fn change_text(&self, view: &VariantView, index: usize, what: &[Change]) -> String {
        let name = {
            let kept = &view.decals[index];
            match &kept.layer.name {
                Some(name) if !name.trim().is_empty() => name.clone(),
                _ => kept.picture.label().to_owned(),
            }
        };
        let words: Vec<&str> = what
            .iter()
            .map(|c| match c {
                Change::Hidden => t!("hidden"),
                Change::Shown => t!("shown"),
                Change::Content => t!("contents replaced"),
            })
            .collect();
        let side = if view.decals[index].back { t!(" (inside)") } else { "" };
        format!("{name}{side}: {}", words.join(t!(", ")))
    }

    /// バリエーションを並べた絵を書き出す。
    pub(super) fn export_compare(&mut self, ctx: &egui::Context) {
        let Some(path) = self.ask_output(t!("Save the variants side by side"), "PNG", "png", t!("variants")) else { return };
        match self.compare_image(ctx).and_then(|(w, h, rgba)| super::outputs::png_bytes(w as u32, h as u32, &rgba)).and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string())) {
            Ok(()) => self.say(t!("Saved {}", path.display())),
            Err(e) => self.say(t!("Could not save the image: {e}")),
        }
    }

    /// 並べた絵（幅は 16:9 の画像の大きさの設定に合わせる）。
    pub(super) fn compare_image(&mut self, ctx: &egui::Context) -> Result<(usize, usize, Vec<u8>), String> {
        let views = self.variant_views();
        let n = views.len();
        let cols = if n <= 4 { n } else { (n as f32).sqrt().ceil() as usize };
        let rows = n.div_ceil(cols);
        let width_px = super::outputs::SHOT_SIZES[self.output.shot_size].1[0] as f32;
        // ページの単位: 幅 400。
        let unit_w = 400.0;
        let ppm = width_px / unit_w;
        let (pad, label_h, title_h) = (6.0, 12.0, 14.0);
        let tile_w = (unit_w - pad * (cols as f32 + 1.0)) / cols as f32;
        let t = &self.template;
        let tile_h = if self.output.compare_3d { tile_w * 9.0 / 16.0 } else { tile_w * (t.max[1] - t.min[1]) / (t.max[0] - t.min[0]) };
        let height = title_h + pad + rows as f32 * (tile_h + label_h + pad);
        // 箱の絵（3D）は、先にまとめて描く（そのたびに、柄の絵を GPU へ送り直す）。
        let mut shots: Vec<Option<Vec<u8>>> = vec![None; n];
        let shot_px = [(tile_w * ppm).round().max(16.0) as u32, (tile_h * ppm).round().max(9.0) as u32];
        if self.output.compare_3d {
            let Some(rs) = self.render_state.clone() else { return Err(t!("This PC cannot draw the box, so the image cannot be exported.").to_owned()) };
            for (i, view) in views.iter().enumerate() {
                let kept = std::mem::replace(&mut self.decals, view.decals.clone());
                let kept_info = std::mem::replace(&mut self.info, view.info.clone());
                let kept_finishes = std::mem::replace(&mut self.finishes, view.finishes.clone());
                let marks = self.clean_art(ctx, &rs);
                let background = [1.0, 1.0, 1.0, 1.0];
                let shot = self.render_box(&rs, shot_px, self.open, self.yaw, background, false, None);
                self.restore_marks(marks);
                self.decals = kept;
                self.info = kept_info;
                self.finishes = kept_finishes;
                shots[i] = Some(shot?);
            }
            self.refresh_info();
        }
        let mut sheets: Vec<Option<Vec<u8>>> = if self.output.compare_3d { vec![None; n] } else { views.iter().map(|v| Some(self.view_sheet(v))).collect() };
        // 色覚の見え方で描くときは、描いた絵の色を移す。
        let vision = self.output.compare_vision;
        for art in shots.iter_mut().chain(sheets.iter_mut()).flatten() {
            vision.apply_rgba(art);
        }
        let mut fonts = std::mem::take(&mut self.fonts);
        let mut page = Page::new([unit_w, height], ppm, &mut fonts);
        let title = if vision == crate::vision::Vision::Normal { self.project_name() } else { format!("{} — {}", self.project_name(), vision.name()) };
        page.text(&mut fonts, &title, 6.0, [pad, 4.0], 0.0, TextAlign::Left, INK);
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let right = page.measure(&mut fonts, &date, 3.5, 0.0)[0];
        page.text(&mut fonts, &date, 3.5, [unit_w - pad - right, 6.0], 0.0, TextAlign::Left, MUTED);
        for (i, view) in views.iter().enumerate() {
            let (col, row) = (i % cols, i / cols);
            let x = pad + col as f32 * (tile_w + pad);
            let y = title_h + pad + row as f32 * (tile_h + label_h + pad);
            if let Some(shot) = &shots[i] {
                page.image(shot, shot_px[0] as usize, shot_px[1] as usize, [x, y], [tile_w, tile_h]);
            }
            if let Some(art) = &sheets[i] {
                self.draw_sheet(&mut page, &mut fonts, art, view, [x, y], [tile_w, tile_h], self.output.compare_marks);
            }
            page.frame([x, y, x + tile_w, y + tile_h], 0.2, RULE);
            page.text(&mut fonts, &view.name, 4.5, [x, y + tile_h + 2.0], tile_w, TextAlign::Center, INK);
            if !view.changes.is_empty() || !view.info_changes.is_empty() {
                let note = t!("{} layer(s) and {} info value(s) differ from the shared design", view.changes.len(), view.info_changes.len());
                page.text(&mut fonts, &note, 2.8, [x, y + tile_h + 7.5], tile_w, TextAlign::Center, MUTED);
            }
        }
        self.fonts = fonts;
        Ok(page.finish())
    }

    /// 校正紙を書き出す。
    pub(super) fn export_proof(&mut self) {
        let Some(path) = self.ask_output(t!("Save the proof sheets"), "PDF", "pdf", t!("proof")) else { return };
        match self.proof_pdf().and_then(|(bytes, pages)| std::fs::write(&path, bytes).map(|()| pages).map_err(|e| e.to_string())) {
            Ok(pages) => self.say(t!("Saved {} ({pages} page(s))", path.display())),
            Err(e) => self.say(t!("Could not save the proof sheets: {e}")),
        }
    }

    /// 校正紙の PDF と、ページの数。
    pub(super) fn proof_pdf(&mut self) -> Result<(Vec<u8>, usize), String> {
        let views = self.variant_views();
        let paper = self.output.proof_paper;
        // 横長に使う。
        let size = [paper.size()[1], paper.size()[0]];
        let ppm = if paper == Paper::A3 { 5.0 } else { 6.0 };
        let arts: Vec<Vec<u8>> = views.iter().map(|v| self.view_sheet(v)).collect();
        let mut fonts = std::mem::take(&mut self.fonts);
        let total = views.len();
        let title = self.project_name();
        let date = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let mut pages = Vec::new();
        for (number, (view, art)) in views.iter().zip(&arts).enumerate() {
            pages.push(self.proof_page(&mut fonts, size, ppm, view, art, &title, &date, number + 1, total));
        }
        self.fonts = fonts;
        let bytes = pages_pdf(&pages, size, &t!("Proof: {}", title))?;
        Ok((bytes, total))
    }

    /// 校正紙の 1 ページ。
    #[allow(clippy::too_many_arguments)]
    fn proof_page(&self, fonts: &mut crate::text::Fonts, size: [f32; 2], ppm: f32, view: &VariantView, art: &[u8], title: &str, date: &str, number: usize, total: usize) -> (usize, usize, Vec<u8>) {
        let mut page = Page::new(size, ppm, fonts);
        let m = 12.0;
        let [pw, ph] = size;
        // 見出し。
        let head = if self.variants.list.is_empty() { title.to_owned() } else { format!("{title} — {}", view.name) };
        page.text(fonts, &head, 6.0, [m, m - 2.0], pw * 0.62, TextAlign::Left, INK);
        let right = format!("{}   {date}   {number} / {total}", t!("Proof sheet"));
        let rw = page.measure(fonts, &right, 3.2, 0.0)[0];
        page.text(fonts, &right, 3.2, [pw - m - rw, m], 0.0, TextAlign::Left, MUTED);
        let top = m + 10.0;
        page.fill([m, top - 0.15, pw - m, top + 0.15], INK);

        // 確認の欄（いちばん下）。
        let sign_h = 22.0;
        let foot = 6.0;
        let bottom = ph - m - foot - sign_h - 4.0;
        // 左: 展開図。
        let left_w = (pw - 2.0 * m) * 0.6;
        let t = &self.template;
        let dims = format!("{} · {} {:.0} × {:.0} mm", self.shape_summary(), t!("dieline"), t.max[0] - t.min[0], t.max[1] - t.min[1]);
        page.text(fonts, &dims, 3.0, [m, top + 3.0], left_w, TextAlign::Left, MUTED);
        self.draw_sheet(&mut page, fonts, art, view, [m, top + 9.0], [left_w, bottom - top - 9.0], true);

        // 右: 表示データと、変更の一覧。
        let x = m + left_w + 8.0;
        let w = pw - m - x;
        let mut y = top + 3.0;
        y += page.text(fonts, t!("Product information"), 4.2, [x, y], w, TextAlign::Left, INK) + 2.0;
        if self.inherited(&view.info).fields.is_empty() {
            y += page.text(fonts, t!("(none)"), 3.0, [x, y], w, TextAlign::Left, MUTED) + 2.0;
        }
        let label_w = w * 0.34;
        let info = self.inherited(&view.info);
        for field in &info.fields {
            if y > bottom - 20.0 {
                y += page.text(fonts, "…", 3.0, [x, y], w, TextAlign::Left, MUTED);
                break;
            }
            let changed = view.info_changes.contains(&field.key);
            let color = if changed { MARK } else { INK };
            let label = if changed { format!("◆ {}", field.label) } else { field.label.clone() };
            let value = if field.value.trim().is_empty() { "—".to_owned() } else { field.value.trim().to_owned() };
            let a = page.text(fonts, &label, 2.9, [x, y], label_w - 2.0, TextAlign::Left, if changed { MARK } else { MUTED });
            let b = page.text(fonts, &value, 2.9, [x + label_w, y], w - label_w, TextAlign::Left, color);
            y += a.max(b) + 1.2;
            page.fill([x, y - 0.6, x + w, y - 0.5], RULE);
        }
        y += 5.0;
        if !self.variants.list.is_empty() {
            y += page.text(fonts, t!("Changes from the shared design"), 4.2, [x, y], w, TextAlign::Left, INK) + 2.0;
            if view.changes.is_empty() && view.info_changes.is_empty() {
                page.text(fonts, t!("None. This variant is the same as the shared design."), 3.0, [x, y], w, TextAlign::Left, MUTED);
            }
            for (n, (index, what)) in view.changes.iter().enumerate() {
                if y > bottom - 6.0 {
                    page.text(fonts, "…", 3.0, [x, y], w, TextAlign::Left, MUTED);
                    break;
                }
                let line = format!("{}. {}", n + 1, self.change_text(view, *index, what));
                y += page.text(fonts, &line, 3.0, [x, y], w, TextAlign::Left, MARK) + 1.2;
            }
            if !view.info_changes.is_empty() && y < bottom - 6.0 {
                page.text(fonts, &t!("◆ Info values for this variant: {}", view.info_changes.len()), 3.0, [x, y], w, TextAlign::Left, MARK);
            }
        }

        // 確認の欄: 3 つの枠（役目と、日付と印）。
        let sign_y = ph - m - foot - sign_h;
        let roles = [t!("Design"), t!("Quality assurance"), t!("Approval")];
        let box_w = 42.0;
        for (i, role) in roles.iter().enumerate() {
            let bx = pw - m - (roles.len() - i) as f32 * box_w;
            page.frame([bx, sign_y, bx + box_w, sign_y + sign_h], 0.3, MUTED);
            page.fill([bx, sign_y + 6.0, bx + box_w, sign_y + 6.2], RULE);
            page.text(fonts, role, 3.0, [bx, sign_y + 1.5], box_w, TextAlign::Center, INK);
            page.text(fonts, t!("Date"), 2.4, [bx + 1.5, sign_y + sign_h - 4.5], 0.0, TextAlign::Left, MUTED);
        }
        page.text(fonts, t!("Check the contents, the information and the marks, then sign. The red frames and numbers show what differs from the shared design."), 2.8, [m, sign_y + 2.0], pw - 2.0 * m - roles.len() as f32 * box_w - 6.0, TextAlign::Left, MUTED);
        page.text(fonts, t!("Made with PAKENOBA. This sheet is for checking; it is not production data and does not guarantee colors, die-cutting or print positions."), 2.4, [m, ph - m - foot + 2.0], pw - 2.0 * m, TextAlign::Left, MUTED);
        page.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::Picture;

    #[test]
    fn バリエーションごとの違いを集め_校正紙を作る() {
        let mut app = App::new(&super::super::Initial::default());
        let index = app.add_info_block(None, None, Some([80.0, 50.0]));
        app.info.field_mut("model").unwrap().value = "HA-30".into();
        let shape = pakenoba_core::project::ShapeSpec { kind: pakenoba_core::project::ShapeKind::Rect, fill: Some([200, 0, 0]), stroke: None, stroke_width: 1.0, radius: 0.0 };
        app.decals.push(Placed { decal: app.decals[index].decal, picture: Picture::Shape(shape), back: false, layer: Default::default() });
        app.ensure_ids();
        app.add_variant(Some("EU".into()));
        app.decals[1].layer.hidden = true;
        app.info.field_mut("model").unwrap().value = "HA-30/EU".into();
        app.add_variant(Some("JP".into()));
        app.decals[1].layer.hidden = false;
        app.info.field_mut("model").unwrap().value = "HA-30".into();
        let views = app.variant_views();
        assert_eq!(views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["EU", "JP"]);
        assert_eq!(views[0].changes, [(1, vec![Change::Hidden])]);
        assert_eq!(views[0].info_changes, ["model"]);
        assert!(views[1].changes.is_empty() && views[1].info_changes.is_empty());
        let (pdf, pages) = app.proof_pdf().unwrap();
        assert_eq!(pages, 2);
        assert!(pdf.starts_with(b"%PDF"));
        // 書き出しのあとも、画面の状態は変わらない。
        assert_eq!(app.variants.active, Some(views.len() as u32));
        assert!(!app.decals[1].layer.hidden);
    }

    #[test]
    #[ignore]
    fn 見本の校正紙を作る() {
        let mut app = App::new(&super::super::Initial::default());
        let index = app.add_info_block(None, Some(pakenoba_core::info::InfoSlot { title: "仕様".into(), ..Default::default() }), Some([90.0, 70.0]));
        let labels = [("product", "品名", "USB スピーカー"), ("model", "型番", "USP-01/BK"), ("rating", "定格", "DC 5 V 2 A（USB 給電）"), ("origin", "原産国", "中国"), ("maker", "製造・販売元", "株式会社パケノバ"), ("address", "住所", "〒100-0001 東京都千代田区千代田 1-1"), ("contact", "問い合わせ先", "support@example.com"), ("jan", "JAN コード", "490123456789")];
        for (k, l, v) in labels {
            let f = app.info.field_mut(k).unwrap();
            f.label = l.into();
            f.value = v.into();
        }
        let front = app.template.panels.iter().position(|p| p.name == "正面").unwrap_or(0);
        let shape = pakenoba_core::project::ShapeSpec { kind: pakenoba_core::project::ShapeKind::Ellipse, fill: Some([230, 120, 30]), stroke: None, stroke_width: 1.0, radius: 0.0 };
        app.decals.push(Placed { decal: pakenoba_core::surface::Decal { panel: front, at: [0.5, 0.5], size: [60.0, 60.0], angle: 0.0 }, picture: Picture::Shape(shape), back: false, layer: pakenoba_core::project::Layer { name: Some("限定のシール".into()), ..Default::default() } });
        app.ensure_ids();
        let _ = index;
        app.add_variant(Some("日本向け".into()));
        app.add_variant(Some("EU 向け".into()));
        let seal = app.decals.len() - 1;
        app.decals[seal].layer.hidden = true;
        app.info.field_mut("model").unwrap().value = "USP-01/BK-EU".into();
        app.info.field_mut("origin").unwrap().value = "Made in China".into();
        let (pdf, pages) = app.proof_pdf().unwrap();
        std::fs::write("/tmp/proof.pdf", pdf).unwrap();
        eprintln!("pages {pages}");
        app.output.compare_3d = false;
        let (w, h, rgba) = app.compare_image(&egui::Context::default()).unwrap();
        std::fs::write("/tmp/compare.png", super::super::outputs::png_bytes(w as u32, h as u32, &rgba).unwrap()).unwrap();
        let file = std::fs::File::create("/tmp/variants.pknb").unwrap();
        app.project().unwrap().write(std::io::BufWriter::new(file)).unwrap();
    }
}
