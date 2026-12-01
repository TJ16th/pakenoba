//! 文字の柄。文字と書式（`TextSpec`）から、柄の絵（RGBA）を描く。
//!
//! 文字の並べ方は、VectorCraft の文字の部品（`vectorcraft-text`）に任せる。字形の組み合わせ（カーニング、合字、
//! 文字の組み合わせが要る文字）、足りない字のほかのフォントからの補い、字形の輪郭まで、部品が出す。パケノバは、
//! 出てきた字形の輪郭を、vello_cpu で絵に塗る。
//!
//! フォントは、OS に入っているものを使う。案件にはフォントのファイルを入れない（フォントの使用許諾で、配れないものが
//! 多いため）。開いた PC に同じフォントがなければ、別のフォントで描き、そう知らせる。

use pakenoba_i18n::t;
use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;

use pakenoba_core::project::{TextAlign, TextSpec};
use vectorcraft_doc::geom::shapes::rectangle;
use vectorcraft_doc::text::{CharStyle, Justify, TextKind};
use vectorcraft_text::{FontDb, TextObject};
use vello_cpu::kurbo::{Affine, BezPath, Point, Rect, Shape};
use vello_cpu::{Pixmap, RenderContext, Resources, color};

/// 文字を描くときの細かさ（1 mm あたりの画素）。約 300 dpi。
const TEXT_PX_PER_MM: f32 = 12.0;
/// 1 枚の絵の画素の上限（大きすぎる文字は、細かさを落として描く）。
const MAX_PIXELS: f32 = 24_000_000.0;
/// 書き出しで描き直すときの、画素の上限。
pub const EXPORT_MAX_PIXELS: f32 = 96_000_000.0;
/// 画面用の文字の細かさ（1 mm あたりの画素）。これより細かく書き出すときは、描き直す。
pub const SCREEN_TEXT_PPM: f32 = TEXT_PX_PER_MM;
/// 求めたフォントがないときに使う、ほかのフォント（ある順に使う）。
const FALLBACK: [&str; 12] = ["Yu Gothic UI", "Yu Gothic", "Meiryo", "Hiragino Sans", "Hiragino Kaku Gothic ProN", "Noto Sans CJK JP", "Noto Sans JP", "Source Han Sans JP", "Noto Sans", "DejaVu Sans", "Arial", "Liberation Sans"];
/// 1 mm は何ポイントか（文字の部品はポイントで組む）。
pub const PT_PER_MM: f64 = 72.0 / 25.4;

/// 組んだ文字（ポイントの座標）。
pub struct Laid {
    /// 実際に使ったフォント。
    pub font_used: String,
    /// 字形の輪郭。
    pub outlines: Vec<BezPath>,
    /// 字形と行の高さを合わせた範囲。原点は 1 行目の始まり（ベースライン）。
    pub area: Rect,
}

/// 描いた文字の絵。
pub struct TextArt {
    pub spec: TextSpec,
    /// 実際に使ったフォント（求めたフォントがなかったときは、別のもの）。
    pub font_used: String,
    pub w: usize,
    pub h: usize,
    /// RGBA（アルファは乗算なし）。
    pub rgba: Arc<Vec<u8>>,
    /// 柄としての大きさ（mm）。
    pub size_mm: [f32; 2],
}

/// OS のフォント。フォントの一覧は、はじめて使うときに作る（起動を遅くしないため）。
#[derive(Default)]
pub struct Fonts {
    names: Vec<String>,
    /// フォントの一覧に出す見本の絵（描けなかったものは None）。
    samples: HashMap<String, Option<egui::TextureHandle>>,
    /// 和文の字を持つフォントか（覚えておく）。
    japanese: HashMap<String, bool>,
}

/// フォントの一覧の見本の言葉（和文のフォントと、それ以外）。
const SAMPLE_JA: &str = "Aa あア亜";
const SAMPLE: &str = "Aa Bb 123";

impl Fonts {
    fn db(&self) -> &'static FontDb {
        FontDb::global()
    }

    /// 入っているフォントの名前（名前順）。
    pub fn families(&mut self) -> &[String] {
        if self.names.is_empty() {
            self.names = self.db().families();
        }
        &self.names
    }

    fn has(&self, name: &str) -> bool {
        !name.is_empty() && self.db().has_family(name)
    }

    /// 和文の字を持つフォントか（フォントのファイルは読まない。一覧の絞り込みに使う）。
    pub fn japanese(&mut self, family: &str) -> bool {
        if let Some(&known) = self.japanese.get(family) {
            return known;
        }
        let known = self.db().family_traits(family).japanese;
        self.japanese.insert(family.to_owned(), known);
        known
    }

    /// フォントのスタイルの名前（Regular、Bold、W6 など）。
    pub fn styles(&self, family: &str) -> Vec<String> {
        if family.is_empty() { Vec::new() } else { self.db().styles(family) }
    }

    /// フォントの一覧に出す、そのフォントで描いた見本。まだなければ、`budget` が残っていれば描く
    /// （一覧を開いたときに、まとめて描いて止まらないように、1 回の描画で描く数を限る）。
    pub fn sample(&mut self, ctx: &egui::Context, family: &str, budget: &mut usize) -> Option<egui::TextureHandle> {
        if let Some(found) = self.samples.get(family) {
            return found.clone();
        }
        if *budget == 0 {
            ctx.request_repaint();
            return None;
        }
        *budget -= 1;
        let sample = if self.japanese(family) { SAMPLE_JA } else { SAMPLE };
        let spec = TextSpec { text: sample.to_owned(), font: family.to_owned(), style: String::new(), size: 4.0, color: [235, 235, 235], align: TextAlign::Left, spacing: 0.0, leading: 1.2, width: 0.0, scale: 100.0 };
        let texture = self.render_at(&spec, 8.0, 400_000.0).ok().filter(|art| art.font_used == family).map(|art| {
            let image = egui::ColorImage::from_rgba_unmultiplied([art.w, art.h], &art.rgba);
            ctx.load_texture(format!("font-sample-{family}"), image, egui::TextureOptions::LINEAR)
        });
        self.samples.insert(family.to_owned(), texture.clone());
        texture
    }

    /// 求めたフォントがなかったときに使う、はじめのフォントの名前。
    pub fn default_family(&mut self) -> Option<String> {
        if let Some(name) = FALLBACK.iter().find(|name| self.has(name)) {
            return Some(name.to_string());
        }
        self.families().first().cloned()
    }

    /// 小文字 x の高さの、文字の大きさ（全角 1 文字の高さ）に対する割合。描くときと同じフォントを選ぶ
    /// （求めたフォントがなければ、はじめのフォント）。フォントが読めなければ None。
    pub fn x_height_ratio(&mut self, family: &str, style: &str) -> Option<f32> {
        let used = if self.has(family) { family.to_owned() } else { self.default_family()? };
        let style = if style.is_empty() || used != family { "Regular" } else { style };
        let face = self.db().face(&used, style).or_else(|| self.db().resolve(&used, style).map(|(face, _)| face))?;
        let upem = face.units_per_em();
        (upem > 0.0 && face.x_height() > 0.0).then(|| (face.x_height() / upem) as f32)
    }

    /// 文字を描く。
    pub fn render(&mut self, spec: &TextSpec) -> Result<TextArt, String> {
        self.render_at(spec, TEXT_PX_PER_MM, MAX_PIXELS)
    }

    /// 文字を組んで、字形の輪郭と、行の高さを含めた範囲（どちらもポイント）と、実際に使ったフォントを返す。
    pub fn layout(&mut self, spec: &TextSpec) -> Result<Laid, String> {
        let font_used = if self.has(&spec.font) { spec.font.clone() } else { self.default_family().ok_or(t!("No usable font was found"))? };

        // 文字の部品で組む（単位はポイント）。
        let size_pt = spec.size as f64 * PT_PER_MM;
        let font_style = if spec.style.is_empty() || font_used != spec.font { "Regular".to_owned() } else { spec.style.clone() };
        let h_scale = if spec.scale > 0.0 { spec.scale as f64 } else { 100.0 };
        let style = CharStyle { font_family: font_used.clone(), font_style, size: size_pt, leading: Some(size_pt * spec.leading as f64), tracking: spec.spacing as f64, h_scale, ..CharStyle::default() };
        let mut object = TextObject::point(Point::ZERO, &spec.text, style);
        object.para.justify = match spec.align {
            TextAlign::Left => Justify::Left,
            TextAlign::Center => Justify::Center,
            TextAlign::Right => Justify::Right,
            TextAlign::Justify => Justify::JustifyLeft,
        };
        // 折り返す幅があれば、その幅の枠の中に流す（高さは十分にとり、実際の行の高さで切る）。禁則は、部品の標準（強い禁則）。
        if spec.width > 0.0 {
            let width_pt = spec.width as f64 * PT_PER_MM;
            object.kind = TextKind::Area { frame: rectangle(Rect::new(0.0, 0.0, width_pt, 1.0e6)) };
        }
        let laid = vectorcraft_text::layout(self.db(), &object);

        // 字形の輪郭と、行の高さの合わさった範囲（ポイント）。空の行や空白だけでも、高さは取る。
        let mut area: Option<Rect> = None;
        let mut join = |r: Rect| area = Some(area.map_or(r, |a| a.union(r)));
        for line in &laid.lines {
            join(Rect::new(line.x0.min(line.x1), line.baseline - line.ascent, line.x0.max(line.x1), line.baseline + line.descent));
        }
        let outlines: Vec<BezPath> = laid.glyphs.into_iter().map(|g| g.outline).filter(|o| !o.elements().is_empty()).collect();
        for outline in &outlines {
            join(outline.bounding_box());
        }
        // 折り返す文字の絵は、枠の幅いっぱいにとる（揃えが枠に対して効き、打ち替えても幅が変わらない）。
        if spec.width > 0.0 {
            let width_pt = spec.width as f64 * PT_PER_MM;
            area = area.map(|a| Rect::new(a.x0.min(0.0), a.y0, a.x1.max(width_pt), a.y1));
        }
        let area = area.filter(|a| a.width() > 0.0 || a.height() > 0.0).unwrap_or(Rect::new(0.0, -size_pt * 0.88, size_pt * 0.5, size_pt * 0.12));
        let area = Rect::new(area.x0, area.y0, area.x1.max(area.x0 + size_pt * 0.5), area.y1);
        Ok(Laid { font_used, outlines, area })
    }

    /// 細かさ（1 mm あたりの画素）を決めて描く（書き出し用）。絵が `max_pixels` を超えるときは、細かさを落とす。
    pub fn render_at(&mut self, spec: &TextSpec, fine: f32, max_pixels: f32) -> Result<TextArt, String> {
        let Laid { font_used, outlines, area } = self.layout(spec)?;

        // 画素の細かさ。大きすぎる絵は、細かさを落とす。
        let mm = |pt: f64| (pt / PT_PER_MM) as f32;
        let (w_mm, h_mm) = (mm(area.width()), mm(area.height()));
        let pad_mm = spec.size * 0.08;
        let pixels = |ppm: f32| (w_mm + pad_mm * 2.0) * ppm * (h_mm + pad_mm * 2.0) * ppm;
        let px_per_mm = if pixels(fine) > max_pixels { fine * (max_pixels / pixels(fine)).sqrt() } else { fine };
        let pad = (pad_mm * px_per_mm).ceil();
        let (w, h) = (((w_mm * px_per_mm) + pad * 2.0).ceil() as usize, ((h_mm * px_per_mm) + pad * 2.0).ceil() as usize);
        if w == 0 || h == 0 || w > u16::MAX as usize || h > u16::MAX as usize {
            return Err(t!("The text is too large").to_owned());
        }

        // ポイントの座標を、絵の画素へ。
        let k = px_per_mm as f64 / PT_PER_MM;
        let place = Affine::translate((pad as f64, pad as f64)) * Affine::scale(k) * Affine::translate((-area.x0, -area.y0));
        let mut ctx = RenderContext::new(w as u16, h as u16);
        ctx.set_paint(color::OpaqueColor::<color::Srgb>::from_rgb8(spec.color[0], spec.color[1], spec.color[2]));
        ctx.set_transform(place);
        for outline in &outlines {
            ctx.fill_path(outline);
        }
        let mut pixmap = Pixmap::new(w as u16, h as u16);
        ctx.render(&mut pixmap, &mut Resources::new());
        // 乗算済みを、乗算なしに直す。
        let rgba: Vec<u8> = pixmap
            .data_as_u8_slice()
            .chunks_exact(4)
            .flat_map(|p| {
                let a = p[3];
                if a == 0 {
                    [0, 0, 0, 0]
                } else {
                    let un = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                    [un(p[0]), un(p[1]), un(p[2]), a]
                }
            })
            .collect();
        Ok(TextArt { spec: spec.clone(), font_used, w, h, rgba: Arc::new(rgba), size_mm: [w as f32 / px_per_mm, h as f32 / px_per_mm] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(text: &str) -> TextSpec {
        TextSpec { text: text.to_owned(), font: "ないフォント".to_owned(), style: String::new(), size: 10.0, color: [200, 30, 40], align: TextAlign::Left, spacing: 0.0, leading: 1.5, width: 0.0, scale: 100.0 }
    }

    #[test]
    fn 文字を描くと_色が乗り_行が増えると高くなる() {
        let mut fonts = Fonts::default();
        if fonts.families().is_empty() {
            eprintln!("フォントがない環境なので、確かめない");
            return;
        }
        let one = fonts.render(&spec("箱 Box")).unwrap();
        assert_ne!(one.font_used, "ないフォント", "ないフォントは、別のフォントで描く");
        let ink: Vec<&[u8]> = one.rgba.chunks_exact(4).filter(|p| p[3] > 200).collect();
        assert!(ink.len() > 100, "文字が描かれていない");
        assert!(ink.iter().all(|p| p[0] > 150 && p[1] < 90), "色が違う: {:?}", ink[0]);
        // 大きさは、文字の大きさにだいたい比例する（mm）。
        assert!(one.size_mm[1] > 10.0 && one.size_mm[1] < 18.0, "{:?}", one.size_mm);
        let two = fonts.render(&spec("箱 Box\n二行目")).unwrap();
        assert!((two.size_mm[1] - one.size_mm[1] - 15.0).abs() < 1.0, "行送り 1.5 倍ぶん高くなる: {:?} {:?}", one.size_mm, two.size_mm);
        // 字間を広げると、幅が増える。
        let wide = fonts.render(&TextSpec { spacing: 500.0, ..spec("箱 Box") }).unwrap();
        assert!(wide.size_mm[0] > one.size_mm[0] + 10.0);
        // 右揃えでは、短い行が右に寄る。
        let right = fonts.render(&TextSpec { align: TextAlign::Right, ..spec("長い一行目です\n短") }).unwrap();
        let col = |art: &TextArt, x: usize| (0..art.h).any(|y| art.rgba[(y * art.w + x) * 4 + 3] > 128);
        let lower_left = (right.h * 2 / 3..right.h).any(|y| (0..right.w / 3).any(|x| right.rgba[(y * right.w + x) * 4 + 3] > 128));
        assert!(!lower_left && col(&right, right.w - right.w / 10), "右揃えになっていない");
    }

    #[test]
    fn 幅を決めると_その幅で折り返し_長体にすると行が減る() {
        let mut fonts = Fonts::default();
        if fonts.families().is_empty() {
            eprintln!("フォントがない環境なので、確かめない");
            return;
        }
        let text = "原材料名：小麦粉（国内製造）、砂糖、バター、鶏卵、アーモンド、食塩、香料。保存方法は、直射日光、高温多湿を避けて保存してください。";
        let wrapped = fonts.render(&TextSpec { width: 40.0, align: TextAlign::Justify, ..spec(text) }).unwrap();
        // 絵の幅は、折り返す幅（と、まわりのわずかな余白）。
        assert!((wrapped.size_mm[0] - 40.0).abs() < 3.0, "{:?}", wrapped.size_mm);
        let one_line = fonts.render(&spec(text)).unwrap();
        assert!(wrapped.size_mm[1] > one_line.size_mm[1] * 3.0, "折り返して、行が増える: {:?} {:?}", wrapped.size_mm, one_line.size_mm);
        let condensed = fonts.render(&TextSpec { width: 40.0, scale: 70.0, ..spec(text) }).unwrap();
        assert!(condensed.size_mm[1] < wrapped.size_mm[1] - 5.0, "長体では 1 行に多く入る: {:?} {:?}", condensed.size_mm, wrapped.size_mm);
    }
}
