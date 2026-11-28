//! 表示枠の絵。表示データの項目を、枠の大きさに合わせて、表の形（左に見出し、右に値）に組んで描く。
//!
//! - 値は、右の列の幅で折り返す（禁則は文字の柄と同じ）。
//! - 枠に入らなければ、文字を縮める。表示枠の「いちばん小さい文字」まで縮めても入らなければ、はみ出しとして知らせる
//!   （勝手にそれより小さくはしない。法定の表示の文字の大きさには、下限があるため）。
//! - バーコードは、右の列の幅に収まる大きさで、ベクターで描く。100 % の 80 % を下回ったら知らせる。

use std::sync::Arc;

use pakenoba_core::info::{Barcode, FieldKind, InfoField, InfoSlot, MODULE_MM, barcode, symbology_label};
use pakenoba_core::project::{TextAlign, TextSpec};
use pakenoba_i18n::t;
use vello_cpu::kurbo::{Affine, BezPath, Rect};
use vello_cpu::{Pixmap, RenderContext, Resources, color};

use crate::text::{Fonts, PT_PER_MM};

/// 描いた表示枠。
pub struct InfoArt {
    pub slot: InfoSlot,
    /// 描いたときの項目（見出し、値、種類）。どれかが変わったら描き直す。
    pub rows: Vec<InfoField>,
    /// 描いたときの枠の大きさ（mm）。
    pub size_mm: [f32; 2],
    pub w: usize,
    pub h: usize,
    /// RGBA（アルファは乗算なし）。
    pub rgba: Arc<Vec<u8>>,
    /// 実際に使った文字の大きさ（mm）。
    pub used_size: f32,
    /// いちばん小さい文字にしても、枠に入らない。
    pub overflow: bool,
    /// 知らせること（バーコードの番号の誤り、小さすぎるバーコード、フォントがない など）。
    pub notes: Vec<String>,
}

impl InfoArt {
    /// まだ描いていない表示枠（開いたときなど。次の描き直しで描く）。
    pub fn waiting(slot: &InfoSlot) -> InfoArt {
        InfoArt { slot: slot.clone(), rows: Vec::new(), size_mm: [0.0, 0.0], w: 1, h: 1, rgba: Arc::new(vec![0; 4]), used_size: slot.size, overflow: false, notes: Vec::new() }
    }

    /// いまの設定と項目と大きさで描いたものか。
    pub fn current(&self, slot: &InfoSlot, rows: &[&InfoField], size: [f32; 2]) -> bool {
        self.slot == *slot && self.rows.len() == rows.len() && self.rows.iter().zip(rows).all(|(a, b)| a == *b) && (self.size_mm[0] - size[0]).abs() < 0.05 && (self.size_mm[1] - size[1]).abs() < 0.05
    }
}

/// 置くもの（mm の座標、左上が原点、下が正）。
enum Draw {
    /// 組んだ文字。左上を (x, y) に置く。
    Text { outlines: Vec<BezPath>, area: Rect, x: f32, y: f32 },
    /// 塗りつぶす四角（線とバー）。
    Fill(Rect),
    /// 白く塗る四角（バーコードの下地。紙に色があっても読めるように）。
    White(Rect),
}

/// 組んだ結果。
struct Plan {
    height: f32,
    draws: Vec<Draw>,
    notes: Vec<String>,
}

/// 線の太さ（mm。約 0.3 ポイント）。
const LINE: f64 = 0.1;

fn spec(slot: &InfoSlot, text: &str, size: f32, width: f32, align: TextAlign) -> TextSpec {
    TextSpec { text: text.to_owned(), font: slot.font.clone(), style: slot.style.clone(), size, color: slot.color, align, spacing: 0.0, leading: 1.3, width, scale: 100.0 }
}

/// 文字を組み、(輪郭, 範囲, 幅 mm, 高さ mm)。
fn lay(fonts: &mut Fonts, spec: &TextSpec) -> Result<(Vec<BezPath>, Rect, f32, f32), String> {
    let laid = fonts.layout(spec)?;
    let mm = |pt: f64| (pt / PT_PER_MM) as f32;
    Ok((laid.outlines, laid.area, mm(laid.area.width()), mm(laid.area.height())))
}

/// 文字の大きさ `s` で組む。
fn plan(fonts: &mut Fonts, slot: &InfoSlot, rows: &[&InfoField], size: [f32; 2], s: f32) -> Result<Plan, String> {
    let pad = s * 0.35;
    let gap = s * 0.8;
    let inner = (size[0] - pad * 2.0).max(s);
    let mut draws = Vec::new();
    let mut notes = Vec::new();
    let mut y = 0.0;
    let hline = |draws: &mut Vec<Draw>, y: f32| draws.push(Draw::Fill(Rect::new(0.0, y as f64 - LINE / 2.0, size[0] as f64, y as f64 + LINE / 2.0)));

    if !slot.title.trim().is_empty() {
        let (outlines, area, _, h) = lay(fonts, &spec(slot, slot.title.trim(), s * 1.15, inner, TextAlign::Center))?;
        draws.push(Draw::Text { outlines, area, x: pad, y: y + pad });
        y += h + pad * 2.0;
        if slot.frame && !rows.is_empty() {
            hline(&mut draws, y);
        }
    }

    // 見出しの列の幅: いちばん長い見出し（折り返さない）。枠の幅の 45 % まで。
    let cap = inner * 0.45;
    let mut label_w: f32 = 0.0;
    for row in rows {
        if !row.label.trim().is_empty() {
            label_w = label_w.max(lay(fonts, &spec(slot, row.label.trim(), s, 0.0, TextAlign::Left))?.2);
        }
    }
    let label_w = label_w.min(cap);
    let has_labels = label_w > 0.0;
    let value_x = if has_labels { pad + label_w + gap } else { pad };
    let value_w = (inner - (value_x - pad)).max(s * 3.0);
    let first_row = y;

    for (i, row) in rows.iter().enumerate() {
        let top = y;
        let mut content: f32 = 0.0;
        if has_labels && !row.label.trim().is_empty() {
            let wrap = if lay_width_needed(fonts, slot, row, s, label_w)? { label_w } else { 0.0 };
            let (outlines, area, _, h) = lay(fonts, &spec(slot, row.label.trim(), s, wrap, TextAlign::Left))?;
            draws.push(Draw::Text { outlines, area, x: pad, y: top + pad });
            content = content.max(h);
        }
        match row.kind {
            FieldKind::Barcode(symbology) if !row.value.trim().is_empty() => match barcode(symbology, &row.value) {
                Ok(code) => {
                    let h = bars(&mut draws, &mut notes, fonts, slot, &code, value_x, top + pad, value_w)?;
                    content = content.max(h);
                }
                Err(e) => {
                    notes.push(format!("{}: {e}", row.label.trim()));
                    let (outlines, area, _, h) = lay(fonts, &spec(slot, row.value.trim(), s, value_w, TextAlign::Left))?;
                    draws.push(Draw::Text { outlines, area, x: value_x, y: top + pad });
                    content = content.max(h);
                }
            },
            _ if !row.value.trim().is_empty() => {
                let (outlines, area, _, h) = lay(fonts, &spec(slot, row.value.trim_end(), s, value_w, TextAlign::Left))?;
                draws.push(Draw::Text { outlines, area, x: value_x, y: top + pad });
                content = content.max(h);
            }
            _ => {}
        }
        if content == 0.0 {
            content = s;
        }
        y = top + content + pad * 2.0;
        if slot.frame && i + 1 < rows.len() {
            hline(&mut draws, y);
        }
    }
    if slot.frame && has_labels && !rows.is_empty() {
        let x = (pad + label_w + gap / 2.0) as f64;
        draws.push(Draw::Fill(Rect::new(x - LINE / 2.0, first_row as f64, x + LINE / 2.0, y as f64)));
    }
    Ok(Plan { height: y, draws, notes })
}

/// 見出しが列の幅より長く、折り返しが要るか。
fn lay_width_needed(fonts: &mut Fonts, slot: &InfoSlot, row: &InfoField, s: f32, label_w: f32) -> Result<bool, String> {
    Ok(lay(fonts, &spec(slot, row.label.trim(), s, 0.0, TextAlign::Left))?.2 > label_w + 0.01)
}

/// バーコードを (x, y) から、幅 `width` に収めて置き、高さ（mm）を返す。
#[allow(clippy::too_many_arguments)]
fn bars(draws: &mut Vec<Draw>, notes: &mut Vec<String>, fonts: &mut Fonts, slot: &InfoSlot, code: &Barcode, x: f32, y: f32, width: f32) -> Result<f32, String> {
    let quiet = code.symbology.quiet();
    let total = (code.modules.len() + quiet[0] + quiet[1]) as f32;
    // モジュールの幅: 幅に収まる大きさ。大きくても 100 %。
    let module = (width / total).min(MODULE_MM);
    if module < MODULE_MM * 0.8 - 1e-4 {
        notes.push(t!("The {} barcode is {:.0}% of its normal size (the smallest allowed is 80%). Make the info block wider.", symbology_label(code.symbology), module / MODULE_MM * 100.0));
    }
    let bar_h = code.symbology.bar_height() * module / MODULE_MM;
    let guard_h = bar_h + module * 5.0;
    let left = x + quiet[0] as f32 * module;
    let digits_h = module * 8.0 * 1.3;
    // 白地（余白を含む）。
    draws.push(Draw::White(Rect::new(x as f64, (y - module) as f64, (x + total * module) as f64, (y + bar_h + module * 2.0 + digits_h) as f64)));
    for (i, (&on, &guard)) in code.modules.iter().zip(&code.guard).enumerate() {
        if on {
            let x0 = (left + i as f32 * module) as f64;
            let h = if guard { guard_h } else { bar_h };
            draws.push(Draw::Fill(Rect::new(x0, y as f64, x0 + module as f64, (y + h) as f64)));
        }
    }
    // 人が読む数字（バーの下）。決まりの並べ方: EAN-13 は 1 桁目を左の余白に、残りを左右の半分の下に 6 桁ずつ。
    // UPC-A は、はじめと終わりの桁を左右の余白に、残りを 5 桁ずつ。EAN-8 は 4 桁ずつ。
    let size = module * 8.0;
    let d = &code.digits;
    let n = code.modules.len();
    // (文字, 置く範囲の左のモジュール, 右のモジュール)。負や n より大きいモジュールは余白。
    let groups: Vec<(&str, f32, f32)> = match code.symbology {
        pakenoba_core::info::Symbology::Ean13 => vec![(&d[..1], -(quiet[0] as f32), -1.0), (&d[1..7], 3.0, 45.0), (&d[7..], 50.0, 92.0)],
        pakenoba_core::info::Symbology::Ean8 => vec![(&d[..4], 3.0, 31.0), (&d[4..], 36.0, 64.0)],
        pakenoba_core::info::Symbology::UpcA => vec![(&d[..1], -(quiet[0] as f32), -1.0), (&d[1..6], 10.0, 45.0), (&d[6..11], 50.0, 85.0), (&d[11..], n as f32 + 1.0, (n + quiet[1]) as f32)],
    };
    let mut h: f32 = 0.0;
    for (text, from, to) in groups {
        // 端の 1 桁は、少し小さく（決まりの見本と同じ）。
        let small = text.len() == 1 && code.symbology == pakenoba_core::info::Symbology::UpcA;
        let (outlines, area, w, th) = lay(fonts, &TextSpec { spacing: 80.0, ..spec(slot, text, if small { size * 0.8 } else { size }, 0.0, TextAlign::Left) })?;
        let (x0, x1) = (left + from * module, left + to * module);
        // 余白の 1 桁は、バーに寄せて右揃え（左の余白）か左揃え（右の余白）。
        let x = if to < 0.0 { x1 - w } else if from > n as f32 { x0 } else { (x0 + x1 - w) / 2.0 };
        draws.push(Draw::Text { outlines, area, x, y: y + bar_h + module });
        h = h.max(th);
    }
    Ok((bar_h + module + h).max(guard_h))
}

/// 表示枠を描く。`ppm` は 1 mm あたりの画素。絵が `max_pixels` を超えるときは、細かさを落とす。
pub fn render(fonts: &mut Fonts, slot: &InfoSlot, rows: &[&InfoField], size: [f32; 2], ppm: f32, max_pixels: f32) -> InfoArt {
    let size = [size[0].max(1.0), size[1].max(1.0)];
    let mut notes = Vec::new();
    // 入る、いちばん大きい文字の大きさを探す（大きさの上限から、下限まで）。
    let top = slot.size.max(slot.min_size);
    let low = slot.min_size.min(top);
    let mut chosen: Option<(f32, Plan)> = None;
    let mut overflow = false;
    match plan(fonts, slot, rows, size, top) {
        Ok(p) if p.height <= size[1] + 1e-3 => chosen = Some((top, p)),
        Ok(_) => {
            let (mut lo, mut hi) = (low, top);
            match plan(fonts, slot, rows, size, low) {
                Ok(p) if p.height <= size[1] + 1e-3 => {
                    chosen = Some((low, p));
                    for _ in 0..10 {
                        let mid = (lo + hi) / 2.0;
                        match plan(fonts, slot, rows, size, mid) {
                            Ok(p) if p.height <= size[1] + 1e-3 => {
                                lo = mid;
                                chosen = Some((mid, p));
                            }
                            _ => hi = mid,
                        }
                        if hi - lo < 0.02 {
                            break;
                        }
                    }
                }
                Ok(p) => {
                    overflow = true;
                    chosen = Some((low, p));
                }
                Err(e) => notes.push(e),
            }
        }
        Err(e) => notes.push(e),
    }
    let (used_size, plan) = chosen.map_or((top, None), |(s, p)| (s, Some(p)));
    if overflow {
        notes.insert(0, t!("The contents do not fit even at the smallest text size ({:.2} mm). Make the info block larger or shorten the contents.", low));
    }

    // 画素の細かさ。
    let pixels = |k: f32| size[0] * k * size[1] * k;
    let ppm = if pixels(ppm) > max_pixels { ppm * (max_pixels / pixels(ppm)).sqrt() } else { ppm };
    let (w, h) = ((size[0] * ppm).ceil().clamp(1.0, u16::MAX as f32) as usize, (size[1] * ppm).ceil().clamp(1.0, u16::MAX as f32) as usize);
    let mut ctx = RenderContext::new(w as u16, h as u16);
    let k = ppm as f64;
    let mut draws = Vec::new();
    if let Some(plan) = plan {
        notes.extend(plan.notes);
        draws = plan.draws;
    }
    if slot.frame {
        let (fw, fh) = (size[0] as f64, size[1] as f64);
        draws.push(Draw::Fill(Rect::new(0.0, 0.0, fw, LINE)));
        draws.push(Draw::Fill(Rect::new(0.0, fh - LINE, fw, fh)));
        draws.push(Draw::Fill(Rect::new(0.0, 0.0, LINE, fh)));
        draws.push(Draw::Fill(Rect::new(fw - LINE, 0.0, fw, fh)));
    }
    // 白地を先に塗る。
    ctx.set_paint(color::OpaqueColor::<color::Srgb>::from_rgb8(255, 255, 255));
    ctx.set_transform(Affine::scale(k));
    for draw in &draws {
        if let Draw::White(rect) = draw {
            ctx.fill_rect(rect);
        }
    }
    ctx.set_paint(color::OpaqueColor::<color::Srgb>::from_rgb8(slot.color[0], slot.color[1], slot.color[2]));
    for draw in &draws {
        match draw {
            Draw::White(_) => {}
            Draw::Fill(rect) => {
                ctx.set_transform(Affine::scale(k));
                ctx.fill_rect(rect);
            }
            Draw::Text { outlines, area, x, y } => {
                ctx.set_transform(Affine::scale(k) * Affine::translate((*x as f64, *y as f64)) * Affine::scale(1.0 / PT_PER_MM) * Affine::translate((-area.x0, -area.y0)));
                for outline in outlines {
                    ctx.fill_path(outline);
                }
            }
        }
    }
    let mut pixmap = Pixmap::new(w as u16, h as u16);
    ctx.render(&mut pixmap, &mut Resources::new());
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
    InfoArt { slot: slot.clone(), rows: rows.iter().map(|r| (*r).clone()).collect(), size_mm: size, w, h, rgba: Arc::new(rgba), used_size, overflow, notes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pakenoba_core::info::{InfoData, InfoPreset};

    fn data() -> InfoData {
        let mut data = InfoData::default();
        data.add_preset(InfoPreset::ApplianceJapan);
        for (k, v) in [("product", "USB スピーカー"), ("model", "USP-01/BK"), ("rating", "DC 5 V 2 A（USB 給電）"), ("origin", "中国"), ("maker", "株式会社パケノバ"), ("address", "〒100-0001 東京都千代田区千代田 1-1"), ("contact", "support@example.com"), ("jan", "490123456789")] {
            data.field_mut(k).unwrap().value = v.to_owned();
        }
        data
    }

    #[test]
    fn 枠に入るように縮め_入らなければ知らせる() {
        let mut fonts = Fonts::default();
        if fonts.families().is_empty() {
            eprintln!("フォントがない環境なので、確かめない");
            return;
        }
        let data = data();
        let slot = InfoSlot { size: 3.0, min_size: 1.5, ..InfoSlot::default() };
        let rows = slot.pick(&data);
        let roomy = render(&mut fonts, &slot, &rows, [90.0, 90.0], 8.0, 1e8);
        assert!(!roomy.overflow && (roomy.used_size - 3.0).abs() < 1e-3, "{} {:?}", roomy.used_size, roomy.notes);
        assert_eq!((roomy.w, roomy.h), (720, 720));
        assert!(roomy.rgba.chunks_exact(4).filter(|p| p[3] > 128).count() > 2000, "何か描かれている");
        // バーコードの行は 29 mm ほどあるので、文字の行だけが縮む。
        let tight = render(&mut fonts, &slot, &rows, [90.0, 60.0], 8.0, 1e8);
        assert!(!tight.overflow && tight.used_size < 3.0 && tight.used_size >= 1.5, "{} {:?}", tight.used_size, tight.notes);
        let tiny = render(&mut fonts, &slot, &rows, [40.0, 15.0], 8.0, 1e8);
        assert!(tiny.overflow && (tiny.used_size - 1.5).abs() < 1e-3 && !tiny.notes.is_empty());
        // 狭い枠のバーコードは、80 % を下回るので知らせる。
        assert!(tiny.notes.iter().any(|n| n.contains("80%")), "{:?}", tiny.notes);
        assert!(roomy.current(&slot, &rows, [90.0, 90.0]) && !roomy.current(&slot, &rows, [90.0, 80.0]));
    }

    #[test]
    fn バーコードの番号の誤りを知らせる() {
        let mut fonts = Fonts::default();
        if fonts.families().is_empty() {
            return;
        }
        let mut data = data();
        data.field_mut("jan").unwrap().value = "4901234567890".to_owned();
        let slot = InfoSlot { fields: vec!["jan".into()], ..InfoSlot::default() };
        let art = render(&mut fonts, &slot, &slot.pick(&data), [60.0, 40.0], 8.0, 1e8);
        assert!(art.notes.iter().any(|n| n.contains('4')), "{:?}", art.notes);
    }
}
