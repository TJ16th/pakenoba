//! 確かめるための紙（校正紙）と、バリエーションを並べた絵の、ページの組み方。
//!
//! ページは、白地の絵（画素）に、展開図や箱の絵を縮めて貼り、その上に、文字、線、印を、ベクターで描いて重ねる。
//! 文字は、文字の柄と同じ部品で組む（どのフォントでも、PDF に字形を埋め込まずに済む）。
//! PDF は、ページごとに 1 枚の絵を、紙いっぱいに置く。

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use pakenoba_core::project::{TextAlign, TextSpec};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect as PdfRect, Ref, TextStr};
use vello_cpu::kurbo::{Affine, BezPath, Rect, Stroke};
use vello_cpu::{Pixmap, RenderContext, Resources, color};

use crate::text::{Fonts, PT_PER_MM};

/// 組んでいるページ（座標は mm、左上が原点、下が正）。
pub struct Page {
    /// 1 mm あたりの画素。
    ppm: f32,
    pub w: usize,
    pub h: usize,
    /// 下地（白、不透明の RGBA）。
    base: Vec<u8>,
    /// 上に重ねる、ベクターの絵。
    over: RenderContext,
    /// 文字のフォント（ファミリー名）。
    font: String,
}

impl Page {
    pub fn new(size: [f32; 2], ppm: f32, fonts: &mut Fonts) -> Page {
        let (w, h) = ((size[0] * ppm).round().max(1.0) as usize, (size[1] * ppm).round().max(1.0) as usize);
        Page { ppm, w, h, base: vec![255; w * h * 4], over: RenderContext::new(w as u16, h as u16), font: fonts.default_family().unwrap_or_default() }
    }

    /// RGBA（アルファは乗算なし）の絵を、`at`（左上、mm）から `size`（mm）に縮めて（広げて）貼る。
    pub fn image(&mut self, rgba: &[u8], sw: usize, sh: usize, at: [f32; 2], size: [f32; 2]) {
        if sw == 0 || sh == 0 || rgba.len() < sw * sh * 4 {
            return;
        }
        let k = self.ppm;
        let (x0, y0) = ((at[0] * k).round() as i64, (at[1] * k).round() as i64);
        let (dw, dh) = (((size[0] * k).round() as i64).max(1), ((size[1] * k).round() as i64).max(1));
        for dy in 0..dh {
            let py = y0 + dy;
            if py < 0 || py >= self.h as i64 {
                continue;
            }
            // この画素に入る、元の絵の範囲（縮めるときは、範囲の平均をとる）。
            let sy0 = (dy as f32 * sh as f32 / dh as f32) as usize;
            let sy1 = (((dy + 1) as f32 * sh as f32 / dh as f32).ceil() as usize).clamp(sy0 + 1, sh);
            for dx in 0..dw {
                let px = x0 + dx;
                if px < 0 || px >= self.w as i64 {
                    continue;
                }
                let sx0 = (dx as f32 * sw as f32 / dw as f32) as usize;
                let sx1 = (((dx + 1) as f32 * sw as f32 / dw as f32).ceil() as usize).clamp(sx0 + 1, sw);
                let (mut sum, mut n) = ([0u32; 4], 0u32);
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let p = &rgba[(sy * sw + sx) * 4..][..4];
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
                let alpha = sum[3] / n;
                let dst = &mut self.base[(py as usize * self.w + px as usize) * 4..][..4];
                for c in 0..3 {
                    let src = sum[c] / sum[3];
                    dst[c] = ((src * alpha + dst[c] as u32 * (255 - alpha)) / 255) as u8;
                }
            }
        }
    }

    fn paint(&mut self, rgb: [u8; 3]) {
        self.over.set_paint(color::OpaqueColor::<color::Srgb>::from_rgb8(rgb[0], rgb[1], rgb[2]));
        self.over.set_transform(Affine::scale(self.ppm as f64));
    }

    /// 四角を塗る（`rect` は左、上、右、下。mm）。
    pub fn fill(&mut self, rect: [f32; 4], rgb: [u8; 3]) {
        self.paint(rgb);
        self.over.fill_rect(&Rect::new(rect[0] as f64, rect[1] as f64, rect[2] as f64, rect[3] as f64));
    }

    /// 線（`width` は mm）。`dash` は破線の長さ（mm。0 なら実線）。
    pub fn polyline(&mut self, points: &[[f32; 2]], closed: bool, width: f32, rgb: [u8; 3], dash: f32) {
        if points.len() < 2 {
            return;
        }
        let mut path = BezPath::new();
        path.move_to((points[0][0] as f64, points[0][1] as f64));
        for p in &points[1..] {
            path.line_to((p[0] as f64, p[1] as f64));
        }
        if closed {
            path.close_path();
        }
        self.paint(rgb);
        let mut stroke = Stroke::new(width as f64);
        if dash > 0.0 {
            stroke = stroke.with_dashes(0.0, [dash as f64, dash as f64 * 0.7]);
        }
        self.over.set_stroke(stroke);
        self.over.stroke_path(&path);
    }

    /// 四角の線。
    pub fn frame(&mut self, rect: [f32; 4], width: f32, rgb: [u8; 3]) {
        self.polyline(&[[rect[0], rect[1]], [rect[2], rect[1]], [rect[2], rect[3]], [rect[0], rect[3]]], true, width, rgb, 0.0);
    }

    fn spec(&self, text: &str, size: f32, width: f32, align: TextAlign) -> TextSpec {
        TextSpec { text: text.to_owned(), font: self.font.clone(), style: String::new(), size, color: [0, 0, 0], align, spacing: 0.0, leading: 1.35, width, scale: 100.0 }
    }

    /// 文字の大きさ（幅と高さ、mm）。`width` が 0 より大きければ、その幅で折り返す。
    pub fn measure(&self, fonts: &mut Fonts, text: &str, size: f32, width: f32) -> [f32; 2] {
        match fonts.layout(&self.spec(text, size, width, TextAlign::Left)) {
            Ok(laid) => [(laid.area.width() / PT_PER_MM) as f32, (laid.area.height() / PT_PER_MM) as f32],
            Err(_) => [0.0, size],
        }
    }

    /// 文字を、左上を `at`（mm）にして描き、高さ（mm）を返す。
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, fonts: &mut Fonts, text: &str, size: f32, at: [f32; 2], width: f32, align: TextAlign, rgb: [u8; 3]) -> f32 {
        if text.trim().is_empty() {
            return 0.0;
        }
        let Ok(laid) = fonts.layout(&self.spec(text, size, width, align)) else { return size };
        self.paint(rgb);
        self.over.set_transform(Affine::scale(self.ppm as f64) * Affine::translate((at[0] as f64, at[1] as f64)) * Affine::scale(1.0 / PT_PER_MM) * Affine::translate((-laid.area.x0, -laid.area.y0)));
        for outline in &laid.outlines {
            self.over.fill_path(outline);
        }
        (laid.area.height() / PT_PER_MM) as f32
    }

    /// 仕上げて、RGBA（不透明）を返す。
    pub fn finish(mut self) -> (usize, usize, Vec<u8>) {
        let mut pixmap = Pixmap::new(self.w as u16, self.h as u16);
        self.over.render(&mut pixmap, &mut Resources::new());
        for (dst, src) in self.base.chunks_exact_mut(4).zip(pixmap.data_as_u8_slice().chunks_exact(4)) {
            // 重ねる絵は、アルファを乗算した値。
            let a = src[3] as u32;
            for c in 0..3 {
                dst[c] = (src[c] as u32 + dst[c] as u32 * (255 - a) / 255).min(255) as u8;
            }
        }
        (self.w, self.h, self.base)
    }
}

/// ページの絵を並べた PDF。`size` は紙の大きさ（mm）。
pub fn pages_pdf(pages: &[(usize, usize, Vec<u8>)], size: [f32; 2], title: &str) -> Result<Vec<u8>, String> {
    let mut pdf = Pdf::new();
    let catalog = Ref::new(1);
    let tree = Ref::new(2);
    let info = Ref::new(3);
    let mut next = 4;
    let mut alloc = || {
        let r = Ref::new(next);
        next += 1;
        r
    };
    let k = 72.0 / 25.4;
    let (pw, ph) = (size[0] * k, size[1] * k);
    let mut page_ids = Vec::new();
    for (w, h, rgba) in pages {
        let (page_id, content_id, image_id) = (alloc(), alloc(), alloc());
        page_ids.push(page_id);
        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut zip = ZlibEncoder::new(Vec::new(), Compression::default());
        zip.write_all(&rgb).map_err(|e| e.to_string())?;
        let compressed = zip.finish().map_err(|e| e.to_string())?;
        let mut xobject = pdf.image_xobject(image_id, &compressed);
        xobject.filter(Filter::FlateDecode);
        xobject.width(*w as i32);
        xobject.height(*h as i32);
        xobject.color_space().device_rgb();
        xobject.bits_per_component(8);
        xobject.finish();
        let mut content = Content::new();
        content.save_state();
        content.transform([pw, 0.0, 0.0, ph, 0.0, 0.0]);
        content.x_object(Name(b"Im0"));
        content.restore_state();
        pdf.stream(content_id, &content.finish());
        let mut page = pdf.page(page_id);
        page.parent(tree);
        page.media_box(PdfRect::new(0.0, 0.0, pw, ph));
        page.contents(content_id);
        page.resources().x_objects().pair(Name(b"Im0"), image_id);
        page.finish();
    }
    pdf.catalog(catalog).pages(tree);
    let count = page_ids.len() as i32;
    pdf.pages(tree).kids(page_ids).count(count);
    let mut doc = pdf.document_info(info);
    doc.title(TextStr(title));
    doc.creator(TextStr("PAKENOBA"));
    doc.finish();
    Ok(pdf.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ページに絵と線と文字を描き_pdfにする() {
        let mut fonts = Fonts::default();
        let mut page = Page::new([100.0, 50.0], 4.0, &mut fonts);
        // 赤い 2 x 2 の絵を、10 mm 四方に広げて貼る。
        page.image(&[255, 0, 0, 255].repeat(4), 2, 2, [10.0, 10.0], [10.0, 10.0]);
        page.frame([50.0, 10.0, 90.0, 40.0], 0.5, [0, 0, 255]);
        let height = page.text(&mut fonts, "校正紙 Proof", 5.0, [50.0, 20.0], 0.0, TextAlign::Left, [0, 0, 0]);
        let (w, h, rgba) = page.finish();
        assert_eq!((w, h), (400, 200));
        let px = |x: usize, y: usize| &rgba[(y * w + x) * 4..][..4];
        assert_eq!(px(60, 60), &[255, 0, 0, 255]);
        assert_eq!(px(5, 5), &[255, 255, 255, 255]);
        assert!(px(200, 40)[2] > 200 && px(200, 40)[0] < 100, "青い線 {:?}", px(200, 40));
        if !fonts.families().is_empty() {
            assert!(height > 4.0);
        }
        let pdf = pages_pdf(&[(w, h, rgba.clone()), (w, h, rgba)], [100.0, 50.0], "校正紙").unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        assert!(String::from_utf8_lossy(&pdf).contains("/Count 2"));
    }
}
