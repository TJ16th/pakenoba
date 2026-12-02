//! 表示枠の絵。表示データの項目を、枠の大きさに合わせて、表の形（左に見出し、右に値）に組んで描く。
//!
//! - 値は、右の列の幅で折り返す（禁則は文字の柄と同じ）。
//! - 枠に入らなければ、文字を縮める。表示枠の「いちばん小さい文字」まで縮めても入らなければ、はみ出しとして知らせる
//!   （勝手にそれより小さくはしない。法定の表示の文字の大きさには、下限があるため）。
//! - バーコードは、右の列の幅に収まる大きさで、ベクターで描く。100 % の 80 % を下回ったら知らせる。

use std::collections::HashMap;
use std::sync::Arc;

use pakenoba_core::info::{Barcode, FieldKind, InfoField, InfoSlot, MODULE_MM, barcode, code_ink, ink_on, symbology_label};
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
    /// 組んだ見出しの列の幅（mm。区切りの線まで）。見出しがなければ 0。
    pub label_width_used: f32,
}

impl InfoArt {
    /// まだ描いていない表示枠（開いたときなど。次の描き直しで描く）。
    pub fn waiting(slot: &InfoSlot) -> InfoArt {
        InfoArt { slot: slot.clone(), rows: Vec::new(), size_mm: [0.0, 0.0], w: 1, h: 1, rgba: Arc::new(vec![0; 4]), used_size: slot.size, overflow: false, notes: Vec::new(), label_width_used: 0.0 }
    }

    /// いまの設定と項目と大きさで描いたものか。
    pub fn current(&self, slot: &InfoSlot, rows: &[&InfoField], size: [f32; 2]) -> bool {
        self.slot == *slot && self.rows.len() == rows.len() && self.rows.iter().zip(rows).all(|(a, b)| a == *b) && (self.size_mm[0] - size[0]).abs() < 0.05 && (self.size_mm[1] - size[1]).abs() < 0.05
    }
}

/// 置くもの（mm の座標、左上が原点、下が正）。
enum Draw {
    /// 組んだ文字。左上を (x, y) に置く。
    Text { outlines: Vec<BezPath>, area: Rect, x: f32, y: f32, color: [u8; 3] },
    /// 地の塗り（枠全体、見出しの列、見出しの帯）。ほかのものより先に塗る。
    Area(Rect, [u8; 3]),
    /// 塗りつぶす四角（線とバー）。
    Fill(Rect),
    /// 白く塗る四角（バーコードの下地。紙に色があっても読めるように）。
    White(Rect),
    /// 塗る形（mm。隣り合う四角を 1 つの形にして、つなぎ目に隙間が出ないように）。QR コードのモジュール。コードの色で塗る。
    Path(BezPath),
    /// バーコードのバー。コードの色で塗る。
    Bar(Rect),
    /// 絵（表示マーク）。RGBA（アルファは乗算なし）を、四角（mm）に収める。
    Image { w: usize, h: usize, rgba: Arc<Vec<u8>>, rect: Rect },
}

/// 表示マークの絵（名前から引いたもの。ないものは None）。
pub type MarkArt = Option<(usize, usize, Arc<Vec<u8>>)>;
/// 表示マークの名前から絵を引く（2 つめは、ほしい長い辺の画素の数）。
pub type MarkLookup<'a> = &'a mut dyn FnMut(&str, f32) -> MarkArt;

/// 組んだ結果。
struct Plan {
    height: f32,
    label_col: f32,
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
fn plan(fonts: &mut Fonts, slot: &InfoSlot, rows: &[&InfoField], marks: &HashMap<String, MarkArt>, size: [f32; 2], s: f32) -> Result<Plan, String> {
    let pad = s * 0.35;
    let gap = s * 0.8;
    let inner = (size[0] - pad * 2.0).max(s);
    let mut draws = Vec::new();
    let mut notes = Vec::new();
    let mut y = 0.0;
    let hline = |draws: &mut Vec<Draw>, y: f32| draws.push(Draw::Fill(Rect::new(0.0, y as f64 - LINE / 2.0, size[0] as f64, y as f64 + LINE / 2.0)));

    if !slot.title.trim().is_empty() {
        let (outlines, area, _, h) = lay(fonts, &spec(slot, slot.title.trim(), s * 1.15, inner, TextAlign::Center))?;
        draws.push(Draw::Text { outlines, area, x: pad, y: y + pad, color: ink_on(slot.title_fill.or(slot.fill), slot.color) });
        y += h + pad * 2.0;
        if let Some(c) = slot.title_fill {
            draws.push(Draw::Area(Rect::new(0.0, 0.0, size[0] as f64, y as f64), c));
        }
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
    // 幅を決めてあれば、その幅（列の区切りの線まで）。長い見出しは折り返す。
    let label_w = match slot.label_width {
        Some(w) => (w - pad - gap / 2.0).clamp(s, inner * 0.9),
        None => label_w.min(cap),
    };
    // バーコードと QR コードだけの枠（裏面の右下に分けて置くもの）は、見出しを出さない。
    let codes_only = !rows.is_empty() && rows.iter().all(|r| matches!(r.kind, FieldKind::Barcode(_) | FieldKind::Qr));
    let label_w = if codes_only { 0.0 } else { label_w };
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
            draws.push(Draw::Text { outlines, area, x: pad, y: top + pad, color: ink_on(slot.head_fill.or(slot.fill), slot.color) });
            content = content.max(h);
        }
        let value_ink = ink_on(slot.fill, slot.color);
        match row.kind {
            FieldKind::Barcode(symbology) if !row.value.trim().is_empty() => match barcode(symbology, &row.value) {
                Ok(code) => {
                    let h = bars(&mut draws, &mut notes, fonts, slot, &code, value_x, top + pad, value_w)?;
                    content = content.max(h);
                }
                Err(e) => {
                    notes.push(format!("{}: {e}", row.label.trim()));
                    let (outlines, area, _, h) = lay(fonts, &spec(slot, row.value.trim(), s, value_w, TextAlign::Left))?;
                    draws.push(Draw::Text { outlines, area, x: value_x, y: top + pad, color: value_ink });
                    content = content.max(h);
                }
            },
            FieldKind::Qr if !row.value.trim().is_empty() => match pakenoba_core::info::qr_with(&row.value, &slot.qr) {
                Ok(code) => {
                    let h = qr_modules(&mut draws, &mut notes, &code, &slot.qr, value_x, top + pad, value_w);
                    content = content.max(h);
                }
                Err(e) => notes.push(format!("{}: {e}", row.label.trim())),
            },
            FieldKind::Marks => {
                let h = mark_row(&mut draws, &mut notes, marks, &row.value, slot.mark_size, value_x, top + pad, value_w);
                content = content.max(h);
            }
            _ if !row.value.trim().is_empty() => {
                let (outlines, area, _, h) = lay(fonts, &spec(slot, row.value.trim_end(), s, value_w, TextAlign::Left))?;
                draws.push(Draw::Text { outlines, area, x: value_x, y: top + pad, color: value_ink });
                content = content.max(h);
            }
            _ => {}
        }
        if content == 0.0 {
            content = s;
        }
        y = top + content + pad * 2.0;
        if let Some(c) = slot.head_fill
            && has_labels
        {
            draws.push(Draw::Area(Rect::new(0.0, top as f64, (pad + label_w + gap / 2.0) as f64, y as f64), c));
        }
        if slot.frame && i + 1 < rows.len() {
            hline(&mut draws, y);
        }
    }
    if slot.frame && has_labels && !rows.is_empty() {
        let x = (pad + label_w + gap / 2.0) as f64;
        draws.push(Draw::Fill(Rect::new(x - LINE / 2.0, first_row as f64, x + LINE / 2.0, y as f64)));
    }
    Ok(Plan { height: y, label_col: if has_labels { pad + label_w + gap / 2.0 } else { 0.0 }, draws, notes })
}

/// QR コードを (x, y) から置き、高さ（mm）を返す。大きさが自動なら、幅 `width` に収め、モジュールは 0.5 mm まで、全体は 25 mm まで。
/// 決めた大きさなら、その大きさ（列からはみ出すときは知らせる）。`style.clear` なら、地を白く塗らない。
fn qr_modules(draws: &mut Vec<Draw>, notes: &mut Vec<String>, code: &pakenoba_core::info::Qr, style: &pakenoba_core::info::QrStyle, x: f32, y: f32, width: f32) -> f32 {
    let total = (code.size + 2 * pakenoba_core::info::QR_QUIET) as f32;
    let module = match style.size {
        Some(side) => {
            if side > width + 0.01 {
                notes.push(t!("The QR code ({:.1} mm) is wider than the value column ({:.1} mm). Make the block wider or the code smaller.", side, width));
            }
            side / total
        }
        None => (width / total).min(0.5).min(25.0 / total),
    };
    if module < 0.25 {
        notes.push(t!("The QR code modules are {:.2} mm; 0.25 mm or more scans more reliably. Make the info block wider or shorten the text.", module));
    }
    let side = total * module;
    if !style.clear {
        draws.push(Draw::White(Rect::new(x as f64, y as f64, (x + side) as f64, (y + side) as f64)));
    }
    let origin = [x + pakenoba_core::info::QR_QUIET as f32 * module, y + pakenoba_core::info::QR_QUIET as f32 * module];
    // 行ごとに、続いた黒いモジュールを 1 つの四角にまとめ、全体を 1 つの形として塗る（行のつなぎ目に隙間が出ないように）。
    let mut path = BezPath::new();
    for row in 0..code.size {
        let mut col = 0;
        while col < code.size {
            if !code.modules[row * code.size + col] {
                col += 1;
                continue;
            }
            let start = col;
            while col < code.size && code.modules[row * code.size + col] {
                col += 1;
            }
            let (x0, y0) = (origin[0] + start as f32 * module, origin[1] + row as f32 * module);
            let x1 = origin[0] + col as f32 * module;
            let y1 = y0 + module;
            path.move_to((x0 as f64, y0 as f64));
            path.line_to((x1 as f64, y0 as f64));
            path.line_to((x1 as f64, y1 as f64));
            path.line_to((x0 as f64, y1 as f64));
            path.close_path();
        }
    }
    draws.push(Draw::Path(path));
    side
}

/// 表示マークを (x, y) から、幅 `width` で折り返して並べ、高さ（mm）を返す。
#[allow(clippy::too_many_arguments)]
fn mark_row(draws: &mut Vec<Draw>, notes: &mut Vec<String>, marks: &HashMap<String, MarkArt>, value: &str, height: f32, x: f32, y: f32, width: f32) -> f32 {
    let gap = height * 0.35;
    let (mut cx, mut cy) = (x, y);
    let mut used = 0.0f32;
    for name in pakenoba_core::info::mark_names(value) {
        let Some(Some((w, h, rgba))) = marks.get(&name) else {
            notes.push(t!("The mark \"{}\" is not in the assets. Add the official artwork to the assets with this name.", name));
            continue;
        };
        let mark_w = height * *w as f32 / (*h).max(1) as f32;
        if cx > x && cx + mark_w > x + width {
            cx = x;
            cy += height + gap;
        }
        draws.push(Draw::Image { w: *w, h: *h, rgba: rgba.clone(), rect: Rect::new(cx as f64, cy as f64, (cx + mark_w) as f64, (cy + height) as f64) });
        cx += mark_w + gap;
        used = cy - y + height;
    }
    used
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
            draws.push(Draw::Bar(Rect::new(x0, y as f64, x0 + module as f64, (y + h) as f64)));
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
        draws.push(Draw::Text { outlines, area, x, y: y + bar_h + module, color: code_ink(slot.color) });
        h = h.max(th);
    }
    Ok((bar_h + module + h).max(guard_h))
}

/// 表示枠を描く。`ppm` は 1 mm あたりの画素。絵が `max_pixels` を超えるときは、細かさを落とす。
pub fn render(fonts: &mut Fonts, slot: &InfoSlot, rows: &[&InfoField], lookup: MarkLookup, size: [f32; 2], ppm: f32, max_pixels: f32) -> InfoArt {
    // 表示マークの絵は、先に 1 回だけ引いておく（大きさを探す間に、何度も描き直さないように）。
    let mut marks: HashMap<String, MarkArt> = HashMap::new();
    for row in rows.iter().filter(|r| r.kind == FieldKind::Marks) {
        for name in pakenoba_core::info::mark_names(&row.value) {
            if let std::collections::hash_map::Entry::Vacant(slot_for) = marks.entry(name) {
                let art = lookup(slot_for.key(), slot.mark_size * ppm * 3.0);
                slot_for.insert(art);
            }
        }
    }
    let size = [size[0].max(1.0), size[1].max(1.0)];
    let mut notes = Vec::new();
    // 番号の入っていないバーコードと QR コードは、描かずに知らせる（空の白地だけが出ないように）。
    let all_rows = rows;
    let kept: Vec<&InfoField> = rows.iter().copied().filter(|r| !(matches!(r.kind, FieldKind::Barcode(_) | FieldKind::Qr) && r.value.trim().is_empty())).collect();
    for r in rows.iter().filter(|r| !kept.iter().any(|k| std::ptr::eq(*k, **r))) {
        let label = if r.label.trim().is_empty() { r.key.as_str() } else { r.label.trim() };
        notes.push(t!("\"{label}\" is empty, so it is not drawn. Enter the number in Product information."));
    }
    let rows: &[&InfoField] = &kept;
    // 入る、いちばん大きい文字の大きさを探す（大きさの上限から、下限まで）。
    let top = slot.size.max(slot.min_size);
    let low = slot.min_size.min(top);
    let mut chosen: Option<(f32, Plan)> = None;
    let mut overflow = false;
    match plan(fonts, slot, rows, &marks, size, top) {
        Ok(p) if p.height <= size[1] + 1e-3 => chosen = Some((top, p)),
        Ok(_) => {
            let (mut lo, mut hi) = (low, top);
            match plan(fonts, slot, rows, &marks, size, low) {
                Ok(p) if p.height <= size[1] + 1e-3 => {
                    chosen = Some((low, p));
                    for _ in 0..10 {
                        let mid = (lo + hi) / 2.0;
                        match plan(fonts, slot, rows, &marks, size, mid) {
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
    // 枠線と地の塗りは、中身の高さまで（枠が中身より高くても、下に空いた箱を描かない）。
    let mut used_h = size[1];
    let mut label_width_used = 0.0;
    if let Some(plan) = plan {
        label_width_used = plan.label_col;
        notes.extend(plan.notes);
        draws = plan.draws;
        used_h = plan.height.min(size[1]);
    }
    // 入れる項目がなければ、枠線も塗りも描かない（空の帯が出ないように）。
    let empty = rows.is_empty() && slot.title.trim().is_empty();
    if slot.frame && !empty {
        let (fw, fh) = (size[0] as f64, used_h as f64);
        draws.push(Draw::Fill(Rect::new(0.0, 0.0, fw, LINE)));
        draws.push(Draw::Fill(Rect::new(0.0, fh - LINE, fw, fh)));
        draws.push(Draw::Fill(Rect::new(0.0, 0.0, LINE, fh)));
        draws.push(Draw::Fill(Rect::new(fw - LINE, 0.0, fw, fh)));
    }
    // 地の塗りを先に（枠全体、見出しの帯と列の順）。
    if let Some(c) = slot.fill.filter(|_| !empty) {
        draws.insert(0, Draw::Area(Rect::new(0.0, 0.0, size[0] as f64, used_h as f64), c));
    }
    ctx.set_transform(Affine::scale(k));
    for draw in &draws {
        if let Draw::Area(rect, c) = draw {
            ctx.set_paint(color::OpaqueColor::<color::Srgb>::from_rgb8(c[0], c[1], c[2]));
            ctx.fill_rect(rect);
        }
    }
    // 白地を先に塗る。
    ctx.set_paint(color::OpaqueColor::<color::Srgb>::from_rgb8(255, 255, 255));
    ctx.set_transform(Affine::scale(k));
    for draw in &draws {
        if let Draw::White(rect) = draw {
            ctx.fill_rect(rect);
        }
    }
    let ink = color::OpaqueColor::<color::Srgb>::from_rgb8(slot.color[0], slot.color[1], slot.color[2]);
    let code = code_ink(slot.color);
    let code = color::OpaqueColor::<color::Srgb>::from_rgb8(code[0], code[1], code[2]);
    for draw in &draws {
        match draw {
            Draw::White(_) | Draw::Image { .. } | Draw::Area(..) => {}
            Draw::Bar(rect) => {
                ctx.set_paint(code);
                ctx.set_transform(Affine::scale(k));
                ctx.fill_rect(rect);
            }
            Draw::Path(path) => {
                ctx.set_paint(code);
                ctx.set_transform(Affine::scale(k));
                ctx.fill_path(path);
            }
            Draw::Fill(rect) => {
                ctx.set_paint(ink);
                ctx.set_transform(Affine::scale(k));
                ctx.fill_rect(rect);
            }
            Draw::Text { outlines, area, x, y, color: c } => {
                ctx.set_paint(color::OpaqueColor::<color::Srgb>::from_rgb8(c[0], c[1], c[2]));
                ctx.set_transform(Affine::scale(k) * Affine::translate((*x as f64, *y as f64)) * Affine::scale(1.0 / PT_PER_MM) * Affine::translate((-area.x0, -area.y0)));
                for outline in outlines {
                    ctx.fill_path(outline);
                }
            }
        }
    }
    let mut pixmap = Pixmap::new(w as u16, h as u16);
    ctx.render(&mut pixmap, &mut Resources::new());
    let mut rgba: Vec<u8> = pixmap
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
    // 表示マークの絵を重ねる。
    for draw in &draws {
        if let Draw::Image { w: sw, h: sh, rgba: src, rect } = draw {
            over(&mut rgba, w, h, src, *sw, *sh, [rect.x0 as f32 * ppm, rect.y0 as f32 * ppm, rect.x1 as f32 * ppm, rect.y1 as f32 * ppm]);
        }
    }
    InfoArt { slot: slot.clone(), rows: all_rows.iter().map(|r| (*r).clone()).collect(), size_mm: size, w, h, rgba: Arc::new(rgba), used_size, overflow, notes, label_width_used }
}

/// 絵 `src` を、`dst` の四角（画素。左、上、右、下）に縮めて（広げて）重ねる。どちらも、アルファは乗算なし。
#[allow(clippy::too_many_arguments)]
fn over(dst: &mut [u8], dw: usize, dh: usize, src: &[u8], sw: usize, sh: usize, rect: [f32; 4]) {
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
        return;
    }
    let (x0, y0) = (rect[0].round() as i64, rect[1].round() as i64);
    let (tw, th) = (((rect[2] - rect[0]).round() as i64).max(1), ((rect[3] - rect[1]).round() as i64).max(1));
    for ty in 0..th {
        let py = y0 + ty;
        if py < 0 || py >= dh as i64 {
            continue;
        }
        let sy0 = (ty as f32 * sh as f32 / th as f32) as usize;
        let sy1 = (((ty + 1) as f32 * sh as f32 / th as f32).ceil() as usize).clamp(sy0 + 1, sh);
        for tx in 0..tw {
            let px = x0 + tx;
            if px < 0 || px >= dw as i64 {
                continue;
            }
            let sx0 = (tx as f32 * sw as f32 / tw as f32) as usize;
            let sx1 = (((tx + 1) as f32 * sw as f32 / tw as f32).ceil() as usize).clamp(sx0 + 1, sw);
            let (mut sum, mut n) = ([0u32; 4], 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let p = &src[(sy * sw + sx) * 4..][..4];
                    let a = p[3] as u32;
                    for c in 0..3 {
                        sum[c] += p[c] as u32 * a;
                    }
                    sum[3] += a;
                    n += 1;
                }
            }
            if sum[3] == 0 {
                continue;
            }
            let sa = sum[3] as f32 / n as f32 / 255.0;
            let d = &mut dst[(py as usize * dw + px as usize) * 4..][..4];
            let da = d[3] as f32 / 255.0;
            let oa = sa + da * (1.0 - sa);
            for c in 0..3 {
                let sc = sum[c] as f32 / sum[3] as f32;
                d[c] = ((sc * sa + d[c] as f32 * da * (1.0 - sa)) / oa.max(1e-6)).round().clamp(0.0, 255.0) as u8;
            }
            d[3] = (oa * 255.0).round() as u8;
        }
    }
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
        let roomy = render(&mut fonts, &slot, &rows, &mut |_, _| None, [90.0, 90.0], 8.0, 1e8);
        assert!(!roomy.overflow && (roomy.used_size - 3.0).abs() < 1e-3, "{} {:?}", roomy.used_size, roomy.notes);
        assert_eq!((roomy.w, roomy.h), (720, 720));
        assert!(roomy.rgba.chunks_exact(4).filter(|p| p[3] > 128).count() > 2000, "何か描かれている");
        // バーコードの行は 29 mm ほどあるので、文字の行だけが縮む。
        let tight = render(&mut fonts, &slot, &rows, &mut |_, _| None, [90.0, 60.0], 8.0, 1e8);
        assert!(!tight.overflow && tight.used_size < 3.0 && tight.used_size >= 1.5, "{} {:?}", tight.used_size, tight.notes);
        let tiny = render(&mut fonts, &slot, &rows, &mut |_, _| None, [40.0, 15.0], 8.0, 1e8);
        assert!(tiny.overflow && (tiny.used_size - 1.5).abs() < 1e-3 && !tiny.notes.is_empty());
        // 狭い枠のバーコードは、80 % を下回るので知らせる。
        assert!(tiny.notes.iter().any(|n| n.contains("80%")), "{:?}", tiny.notes);
        assert!(roomy.current(&slot, &rows, [90.0, 90.0]) && !roomy.current(&slot, &rows, [90.0, 80.0]));
    }

    #[test]
    fn 見出しの列の幅と塗り_空のバーコードは描かない() {
        let mut fonts = Fonts::default();
        if fonts.families().is_empty() {
            return;
        }
        let mut data = data();
        let auto = InfoSlot { fields: vec!["product".into(), "model".into()], ..InfoSlot::default() };
        let rows = auto.pick(&data);
        let a = render(&mut fonts, &auto, &rows, &mut |_, _| None, [90.0, 40.0], 8.0, 1e8);
        assert!(a.label_width_used > 0.0 && a.label_width_used < 30.0, "{}", a.label_width_used);
        let wide = InfoSlot { label_width: Some(40.0), head_fill: Some([20, 20, 20]), ..auto.clone() };
        let b = render(&mut fonts, &wide, &rows, &mut |_, _| None, [90.0, 40.0], 8.0, 1e8);
        assert!((b.label_width_used - 40.0).abs() < 0.01, "{}", b.label_width_used);
        // 見出しの列は暗く塗られる（左上のあたり）。
        let p = &b.rgba[((8 * b.w) + 8) * 4..][..4];
        assert!(p[3] > 200 && p[0] < 60, "{p:?}");
        // 番号のない JAN だけの枠は、何も描かず、知らせる。
        data.field_mut("jan").unwrap().value.clear();
        let codes = InfoSlot { fields: vec!["jan".into()], frame: false, fill: Some([255, 255, 255]), ..InfoSlot::default() };
        let rows = codes.pick(&data);
        let c = render(&mut fonts, &codes, &rows, &mut |_, _| None, [40.0, 30.0], 8.0, 1e8);
        assert!(c.rgba.chunks_exact(4).all(|p| p[3] == 0), "空の枠は透明");
        assert_eq!(c.notes.len(), 1, "{:?}", c.notes);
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
        let art = render(&mut fonts, &slot, &slot.pick(&data), &mut |_, _| None, [60.0, 40.0], 8.0, 1e8);
        assert!(art.notes.iter().any(|n| n.contains('4')), "{:?}", art.notes);
    }

    #[test]
    fn qrコードとマークを描き_ないマークを知らせる() {
        let mut fonts = Fonts::default();
        if fonts.families().is_empty() {
            return;
        }
        let mut data = pakenoba_core::info::InfoData::default();
        data.fields.push(InfoField { key: "support".into(), label: "Support".into(), value: "https://example.com/support".into(), kind: FieldKind::Qr, required: false });
        data.fields.push(InfoField { key: "marks".into(), label: "Marks".into(), value: "CE\nNothing".into(), kind: FieldKind::Marks, required: false });
        let slot = InfoSlot { mark_size: 6.0, frame: false, ..InfoSlot::default() };
        // 赤い 2:1 の絵を「CE」として渡す。
        let mut asked = Vec::new();
        let mut lookup = |name: &str, _long: f32| {
            asked.push(name.to_owned());
            (name == "CE").then(|| (20, 10, Arc::new([220, 0, 0, 255].repeat(200))))
        };
        let art = render(&mut fonts, &slot, &slot.pick(&data), &mut lookup, [60.0, 50.0], 8.0, 1e8);
        assert_eq!(asked, ["CE", "Nothing"], "名前ごとに 1 回だけ引く");
        assert!(art.notes.iter().any(|n| n.contains("Nothing")), "{:?}", art.notes);
        let red = art.rgba.chunks_exact(4).filter(|p| p[0] > 200 && p[1] < 30 && p[3] > 200).count();
        // 6 mm x 12 mm を 8 px/mm で描くと、48 x 96 画素ほど。
        assert!((3500..=5500).contains(&red), "{red}");
        let dark = art.rgba.chunks_exact(4).filter(|p| p[0] < 40 && p[3] > 200).count();
        assert!(dark > 3000, "QR コードの黒いモジュール {dark}");
    }
}
