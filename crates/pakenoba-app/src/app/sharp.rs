//! 画面の絵を、手を止めたあとで細かく描き直す。
//!
//! 柄を動かしている間は、展開図まるごとを 1 mm 4 画素（約 100 dpi）で描く（軽いので、ドラッグに付いてくる）。
//! 手を止めて少し待つと、1 mm 8 画素（約 200 dpi）で描き直し、立体と展開図の表示をそれに替える。
//! 細かく描くのは別のスレッドで、その間も画面は動く。描いている途中で柄が変わったら、その結果は使わない。
//! 細かい絵は表示のためだけのもので、柄の当たり判定や書き出しは、これまでどおり。

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui_wgpu;
use pakenoba_core::surface::Surface;
use pakenoba_core::template::Template;

use super::App;
use crate::art::{Frame, compose_split, fit_frame, make_sheet_art_at};
use crate::gpu::BoxRenderer;
use crate::paint::{Canvas, Marks, Placed, paint};

/// 細かい絵の、1 mm あたりの画素。
const SHARP_PPM: f32 = 8.0;
/// 手を止めてから、細かく描き直すまでの間。
const WAIT: Duration = Duration::from_millis(400);
/// 細かい絵の、画素の上限（大きな展開図は、細かさを落とす）。
const MAX_PIXELS: f32 = 40_000_000.0;

/// 細かく描き直すのを待っているか、描いているか。
#[derive(Default)]
pub(super) struct SharpState {
    /// 画面の細かさで最後に描いた時刻。描き始めたら None。
    pending: Option<Instant>,
    /// 描いているスレッドの受け口。
    pub job: Option<Receiver<Vec<SharpSide>>>,
}

impl SharpState {
    /// 画面の細かさで描き直した（細かい絵は古くなった）。描いている途中のものは捨てる。
    pub fn changed(&mut self) {
        self.pending = Some(Instant::now());
        self.job = None;
    }

    /// いま細かく描き始めるときか。まだなら、その時刻に画面を描き直すよう頼む。
    /// マウスのボタンを押している間（ドラッグの途中）は待つ。
    pub fn due(&mut self, ctx: &egui::Context) -> bool {
        let Some(at) = self.pending else { return false };
        let waited = at.elapsed();
        if waited < WAIT || ctx.input(|i| i.pointer.any_down()) {
            ctx.request_repaint_after(WAIT.saturating_sub(waited).max(Duration::from_millis(50)));
            return false;
        }
        self.pending = None;
        true
    }

    /// 描き終わっていれば、その結果。
    fn finished(&mut self, ctx: &egui::Context) -> Option<Vec<SharpSide>> {
        let job = self.job.as_ref()?;
        match job.try_recv() {
            Ok(sides) => {
                self.job = None;
                Some(sides)
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(60));
                None
            }
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                None
            }
        }
    }
}

/// 細かく描いた 1 面（表か裏）。
pub(super) struct SharpSide {
    back: bool,
    frame: Frame,
    /// 展開図の表示に出す絵（紙の地とガイド線入り）。
    flat: Vec<u8>,
    /// 箱に貼る絵。
    solid: Option<Vec<u8>>,
    /// 展開図の表示に出す絵（加工の版を重ね、間引きと色覚の模擬をかけたもの）。
    image: egui::ColorImage,
}

/// 読み込んだ展開図の絵（元の絵、大きさ、まわりの幅）。
type BaseCopy = (Arc<Vec<u8>>, [usize; 2], f32);

/// 1 面ぶんの材料（裏か、読み込んだ展開図の絵、加工の版）。
type SideJob = (bool, Option<BaseCopy>, Option<Arc<[Vec<u8>; 2]>>);

/// 別のスレッドへ渡すもの（描くのに要るものの写し）。
struct Job {
    tpl: Template,
    surface: Surface,
    decals: Vec<Placed>,
    selected: Vec<usize>,
    show_guides: bool,
    sides: Vec<SideJob>,
    frame: Frame,
    /// 画面の展開図の絵の大きさ（加工の版の大きさ）。
    sheet_size: [usize; 2],
    /// 画面に出せる絵の一辺の上限と、色覚の見え方。
    limit: usize,
    vision: crate::vision::Vision,
}

impl Job {
    fn run(self) -> Vec<SharpSide> {
        let Job { tpl, surface, decals, selected, show_guides, sides, frame, sheet_size, limit, vision } = self;
        let sheet = make_sheet_art_at(&tpl, frame);
        let marks = Marks { selected: &selected, hover: None };
        sides
            .into_iter()
            .map(|(back, base, maps)| {
                let custom = base.map(|(source, size, pad)| fit_frame(&source, size, &tpl, pad, frame));
                let (mut flat, solid) = compose_split(&sheet, back, custom.as_deref(), show_guides, |art| {
                    paint(&surface, &tpl, &decals, marks, back, Canvas { w: frame.w, h: frame.h, rgba: art, wait: false, frame: Some(frame), zone: None, cache: false })
                });
                // 加工の版を重ね、画面に出す絵まで、ここで作る（画面のスレッドを止めない）。
                if let Some(maps) = maps {
                    let [w, h] = sheet_size;
                    let up = [upsample(&maps[0], w, h, frame.w, frame.h), upsample(&maps[1], w, h, frame.w, frame.h)];
                    super::finishes::overlay_finishes(&mut flat, &up);
                }
                let image = super::views::color_image(if back { "sheet-back" } else { "sheet-front" }, frame.w, frame.h, &flat, limit, vision);
                SharpSide { back, frame, flat, solid, image }
            })
            .collect()
    }
}

impl App {
    /// 細かい絵を、別のスレッドで描き始める。描き終わりの受け口を返す（描かなくてよいときは None）。
    pub(super) fn start_sharp(&self, decals: &[Placed], marks: Marks, limit: usize) -> Option<Receiver<Vec<SharpSide>>> {
        let tpl = &self.template;
        let mut ppm = SHARP_PPM;
        let area = (tpl.max[0] - tpl.min[0]) * (tpl.max[1] - tpl.min[1]);
        if area * ppm * ppm > MAX_PIXELS {
            ppm = (MAX_PIXELS / area).sqrt();
        }
        if ppm <= crate::art::PX_PER_MM * 1.2 {
            return None;
        }
        let faces: &[bool] = if self.back_has_decals { &[false, true] } else { &[false] };
        let sides = faces.iter().map(|&back| (back, self.bases[usize::from(back)].as_ref().map(|base| (base.source.clone(), base.size, base.pad)), self.finish_maps_live(back, true))).collect();
        let job = Job {
            tpl: (**tpl).clone(),
            surface: self.surface.clone(),
            decals: decals.to_vec(),
            selected: marks.selected.to_vec(),
            show_guides: self.show_guides,
            sides,
            frame: Frame::of(tpl, ppm, 0.0),
            sheet_size: [self.sheet.w, self.sheet.h],
            limit,
            vision: crate::vision::current(),
        };
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name("sharp-art".into()).spawn(move || {
            let _ = tx.send(job.run());
        });
        spawned.ok().map(|_| rx)
    }

    /// 描き終わった細かい絵を、立体と展開図の表示に使う。加工の版は、ここで重ねる。
    pub(super) fn finish_sharp(&mut self, ctx: &egui::Context, rs: Option<&egui_wgpu::RenderState>) {
        let Some(sides) = self.sharp.finished(ctx) else { return };
        for side in sides {
            let frame = side.frame;
            let t = Instant::now();
            if let Some(rs) = rs {
                let renderer = self.renderer.get_or_insert_with(|| BoxRenderer::new(rs));
                renderer.set_art_gradual(rs, side.back, frame.w, frame.h, side.solid.unwrap_or(side.flat));
            }
            crate::app::profile::lap("s.set_art", t);
            let t = Instant::now();
            let name = if side.back { "sheet-back" } else { "sheet-front" };
            let texture = Some(ctx.load_texture(name, side.image, egui::TextureOptions::LINEAR));
            crate::app::profile::lap("s.load_tex", t);
            if side.back {
                (self.back_tex, self.back_tex_dirty) = (texture, false);
            } else {
                (self.front_tex, self.front_tex_dirty) = (texture, false);
            }
        }
        ctx.request_repaint();
    }
}

/// RGBA の絵を、大きさ (dw, dh) へ引き伸ばす（いちばん近い画素）。加工の版を、細かい絵に重ねるため。
fn upsample(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 4];
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
        return out;
    }
    for y in 0..dh {
        let sy = (y * sh / dh).min(sh - 1);
        for x in 0..dw {
            let sx = (x * sw / dw).min(sw - 1);
            let (d, s) = ((y * dw + x) * 4, (sy * sw + sx) * 4);
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 引き伸ばすと_同じ色が倍の大きさに並ぶ() {
        let src = [255, 0, 0, 255, 0, 0, 255, 255];
        let out = upsample(&src, 2, 1, 4, 2);
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
        assert_eq!(&out[4..8], &[255, 0, 0, 255]);
        assert_eq!(&out[8..12], &[0, 0, 255, 255]);
        assert_eq!(&out[(4 + 3) * 4..], &[0, 0, 255, 255]);
    }
}
