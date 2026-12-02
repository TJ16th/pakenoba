//! 画像生成 AI（GPT Image、Nano Banana など）で描いた絵を、面へ貼る流れ。
//!
//! パケノバは形と面の場所を知っているので、AI には「描く場所」が分かる下絵を渡し、描いた絵を面へ戻す。
//! AI を呼ぶのは、MCP でつないだエージェントか、パケノバ自身（GPT Image。imagegen.rs。キーはエージェントの欄と同じ OpenAI のキー）。
//!
//! 1. 平らな並べ絵（おすすめ）: 箱の外側の面を、組み立てたときの向きで 1 枚に並べた下絵（組み立て向きの PSD と同じ並び）。
//!    画像の編集が得意なモデルは、平らな並びの位置をよく守るので、戻すのも確実。画像の縦横比は、
//!    GPT Image と Nano Banana が出せる 1:1、3:2、2:3 のうち近いものに、余白でそろえる（大きさが違っても、縮めて戻せる）。
//! 2. 斜めの箱の絵: 生成AI用の画像（viewgen.rs）と同じ。見栄えは良いが、AI が形を少しずらすことがあるので、
//!    貼る前に、描かれた箱の形とマスクの重なりを測り、ずれが大きければ止める。

use std::path::{Path, PathBuf};

use pakenoba_core::template::P2;
use pakenoba_i18n::t;
use serde_json::{Value, json};

use super::App;
use super::atlas::{from_atlas, to_atlas};
use crate::art::{Frame, alpha_over, bleed_zone, build_psd, make_sheet_art_at};
use crate::paint::{Canvas, Marks, Picture, paint};

/// 並べ絵の、面のまわりの余白の下限（mm）。AI が面の端まで描けるように、少し取る。
const LAYOUT_PAD: f32 = 4.0;
/// 選べる縦横比（幅 / 高さ）。GPT Image（1024 x 1024、1536 x 1024、1024 x 1536）と、Nano Banana の比に合わせる。
const ASPECTS: [(f32, &str); 3] = [(1.0, "1:1"), (1.5, "3:2"), (2.0 / 3.0, "2:3")];
/// 斜めの絵で、描かれた箱の形とマスクの重なり（IoU）が、これより小さければ止める。
const MIN_OVERLAP: f32 = 0.85;

/// 書き出した並べ絵の決まり（layout.json）。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LayoutSpec {
    pub canvas: Frame,
    /// 書き出したときの並びの範囲と、展開図の範囲（いまの箱と合うかを確かめる）。
    pub lo: P2,
    pub hi: P2,
    pub min: P2,
    pub max: P2,
}

impl LayoutSpec {
    fn to_json(&self, faces: &[Value], aspect: &str) -> Value {
        let f = &self.canvas;
        json!({
            "kind": "pakenoba-ai-layout",
            "version": 1,
            "canvas": { "left": f.left, "top": f.top, "ppm": f.ppm, "w": f.w, "h": f.h },
            "aspect": aspect,
            "layout_lo": self.lo, "layout_hi": self.hi,
            "dieline_min": self.min, "dieline_max": self.max,
            "faces": faces,
        })
    }

    fn from_json(v: &Value) -> Result<LayoutSpec, String> {
        let bad = || t!("This is not a layout.json written by PAKENOBA").to_owned();
        if v["kind"] != "pakenoba-ai-layout" {
            return Err(bad());
        }
        let num = |v: &Value| v.as_f64().map(|x| x as f32).ok_or_else(bad);
        let pair = |v: &Value| -> Result<P2, String> { Ok([num(&v[0])?, num(&v[1])?]) };
        let c = &v["canvas"];
        let canvas = Frame { left: num(&c["left"])?, top: num(&c["top"])?, ppm: num(&c["ppm"])?, w: c["w"].as_u64().ok_or_else(bad)? as usize, h: c["h"].as_u64().ok_or_else(bad)? as usize };
        Ok(LayoutSpec { canvas, lo: pair(&v["layout_lo"])?, hi: pair(&v["layout_hi"])?, min: pair(&v["dieline_min"])?, max: pair(&v["dieline_max"])? })
    }
}

/// 書き出した結果（エージェントへ返すもの）。
pub(super) struct Exported {
    pub files: Vec<PathBuf>,
    pub size: [usize; 2],
    pub faces: Vec<Value>,
    pub prompt: String,
}

/// 画像を読む（PNG、JPEG、PSD。WebP は読めないので、PNG にしてもらう）。
pub(super) fn read_image(path: &Path) -> Result<(usize, usize, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| t!("Could not read {}: {e}", path.display()))?;
    match super::decode_image(&bytes)? {
        Picture::Image { w, h, rgba, .. } => Ok((w, h, rgba.to_vec())),
        _ => Err(t!("Could not read this as an image (PNG, JPEG, PSD and SVG are supported)").to_owned()),
    }
}

/// 画像の隣（なければ一つ上の階層）にある `name`。
fn beside(image: &Path, name: &str) -> Option<PathBuf> {
    let dir = image.parent()?;
    [dir.join(name), dir.parent()?.join(name)].into_iter().find(|p| p.exists())
}

/// 生成した絵に描かれた箱の形と、マスク（白が箱）の重なり（IoU）。背景の色は四隅から見る。
/// 四隅の色がそろっていなければ（背景を描き込まれたなど）、測れないので None。
pub(super) fn silhouette_overlap(img: &[u8], iw: usize, ih: usize, mask: &[u8], mw: usize, mh: usize) -> Option<f32> {
    let px = |x: usize, y: usize| -> [f32; 3] {
        let o = (y * iw + x) * 4;
        let a = img[o + 3] as f32 / 255.0;
        // 透明な所は白とみなす。
        [0, 1, 2].map(|c| img[o + c] as f32 * a + 255.0 * (1.0 - a))
    };
    let k = iw.min(ih) / 100;
    let corners = [px(k, k), px(iw - 1 - k, k), px(k, ih - 1 - k), px(iw - 1 - k, ih - 1 - k)];
    let mean: [f32; 3] = [0, 1, 2].map(|c| corners.iter().map(|p| p[c]).sum::<f32>() / 4.0);
    let spread = corners.iter().map(|p| (0..3).map(|c| (p[c] - mean[c]).abs()).fold(0.0f32, f32::max)).fold(0.0f32, f32::max);
    if spread > 24.0 {
        return None;
    }
    let (mut both, mut either) = (0u64, 0u64);
    for y in 0..ih {
        let my = (y * mh / ih).min(mh - 1);
        for x in 0..iw {
            let mx = (x * mw / iw).min(mw - 1);
            let inside = mask[(my * mw + mx) * 4] > 127;
            let p = px(x, y);
            let drawn = (0..3).map(|c| (p[c] - mean[c]).abs()).fold(0.0f32, f32::max) > 28.0;
            if inside && drawn {
                both += 1;
            }
            if inside || drawn {
                either += 1;
            }
        }
    }
    (either > 0).then(|| both as f32 / either as f32)
}

impl App {
    /// 平らな並べ絵の、キャンバス（画像）の決まり。長い辺が `long` 画素。
    pub(super) fn layout_spec(&self, long: usize) -> (LayoutSpec, &'static str) {
        let atlas = self.atlas();
        let span = [atlas.hi[0] - atlas.lo[0], atlas.hi[1] - atlas.lo[1]];
        // 余白は、少なくとも 4 mm、箱の大きさの 4 %。
        let pad = LAYOUT_PAD.max(span[0].max(span[1]) * 0.04);
        let content = [span[0] + 2.0 * pad, span[1] + 2.0 * pad];
        let ratio = content[0] / content[1];
        let &(aspect, name) = ASPECTS.iter().min_by(|a, b| (a.0 / ratio).ln().abs().total_cmp(&(b.0 / ratio).ln().abs())).expect("aspects");
        // 中身が収まるように、短い方を足して比をそろえる。
        let size_mm = if ratio > aspect { [content[0], content[0] / aspect] } else { [content[1] * aspect, content[1]] };
        let (w, h) = if aspect >= 1.0 { (long, (long as f32 / aspect).round() as usize) } else { ((long as f32 * aspect).round() as usize, long) };
        let ppm = w as f32 / size_mm[0];
        let center = [(atlas.lo[0] + atlas.hi[0]) * 0.5, (atlas.lo[1] + atlas.hi[1]) * 0.5];
        let canvas = Frame { left: center[0] - size_mm[0] * 0.5, top: center[1] + size_mm[1] * 0.5, ppm, w, h };
        (LayoutSpec { canvas, lo: atlas.lo, hi: atlas.hi, min: self.template.min, max: self.template.max }, name)
    }

    /// 平らな並べ絵を、フォルダ `dir` に書く。layout.png（いまの絵）、guide.png（面の輪郭）、
    /// mask.png（GPT Image の編集用。面の中が透明＝描いてよい所）、layout.json。`design` は、描いてほしい中身（指示文の下書きに入れる）。
    pub(super) fn export_ai_layout(&mut self, dir: &Path, long: usize, design: &str) -> Result<Exported, String> {
        std::fs::create_dir_all(dir).map_err(|e| t!("Could not make the folder {}: {e}", dir.display()))?;
        let (spec, aspect) = self.layout_spec(long);
        let tpl = &self.template;
        let atlas = self.atlas();
        let c = spec.canvas;
        // いまの絵（紙の色、読み込んだ展開図の絵、置いた柄）を、少し細かめの展開図に描いてから並べる。
        let frame = Frame::of(tpl, (c.ppm * 1.5).clamp(2.0, 12.0), 3.0);
        let sheet = make_sheet_art_at(tpl, frame);
        let mut art = sheet.art.clone();
        if let Some(base) = &self.bases[0] {
            alpha_over(&mut art, &base.fitted(tpl, frame));
        }
        let mut decals = vec![0u8; frame.w * frame.h * 4];
        paint(&self.surface, tpl, &self.decals, Marks::default(), false, Canvas::at(frame, &mut decals));
        alpha_over(&mut art, &decals);
        let placed = to_atlas(&art, &frame, &atlas, tpl, &c);
        let mut layout = [255u8, 255, 255, 255].repeat(c.w * c.h);
        alpha_over(&mut layout, &placed);
        // 面の場所（並びに入った所）。
        let inside: Vec<bool> = (0..c.w * c.h).map(|i| placed[i * 4 + 3] > 0 || atlas_has(&atlas, tpl, c.at(i % c.w, i / c.w))).collect();
        // 下絵: 白地に、面を薄い灰色で塗り、輪郭を黒で。
        let mut guide = [255u8, 255, 255, 255].repeat(c.w * c.h);
        for (i, &on) in inside.iter().enumerate() {
            if on {
                guide[i * 4..i * 4 + 3].copy_from_slice(&[236, 236, 236]);
            }
        }
        let width = (0.35 * c.ppm).max(1.5);
        for &(panel, place) in &atlas.places {
            let back = place.inverse();
            let outline: Vec<P2> = tpl.panels[panel].outline.iter().map(|&p| back.point(p)).collect();
            for i in 0..outline.len() {
                crate::art::draw_line(&mut guide, c.w, c.h, c.to_px(outline[i]), c.to_px(outline[(i + 1) % outline.len()]), width, [0, 0, 0, 255]);
            }
        }
        // GPT Image の編集用のマスク: 描いてよい所（面）が透明。
        let mut mask = [255u8, 255, 255, 255].repeat(c.w * c.h);
        for (i, &on) in inside.iter().enumerate() {
            if on {
                mask[i * 4 + 3] = 0;
            }
        }
        // 面の名前と場所（画素）。
        let faces: Vec<Value> = atlas
            .places
            .iter()
            .map(|&(panel, place)| {
                let back = place.inverse();
                let px: Vec<[f32; 2]> = tpl.panels[panel].outline.iter().map(|&p| c.to_px(back.point(p))).collect();
                let (x0, y0) = (px.iter().map(|p| p[0]).fold(f32::MAX, f32::min), px.iter().map(|p| p[1]).fold(f32::MAX, f32::min));
                let (x1, y1) = (px.iter().map(|p| p[0]).fold(f32::MIN, f32::max), px.iter().map(|p| p[1]).fold(f32::MIN, f32::max));
                json!({ "name": tpl.panels[panel].name, "x": x0.round(), "y": y0.round(), "w": (x1 - x0).round(), "h": (y1 - y0).round() })
            })
            .collect();
        let mut files = Vec::new();
        for (name, rgba) in [("layout", &layout), ("guide", &guide), ("mask", &mask)] {
            let path = dir.join(format!("{name}.png"));
            std::fs::write(&path, super::outputs::png_bytes(c.w as u32, c.h as u32, rgba)?).map_err(|e| e.to_string())?;
            files.push(path);
        }
        let path = dir.join("layout.json");
        std::fs::write(&path, serde_json::to_string_pretty(&spec.to_json(&faces, aspect)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        files.push(path);
        self.last_layout = Some((dir.to_owned(), spec.clone()));
        let prompt = layout_prompt(design, &faces, [c.w, c.h]);
        let _ = std::fs::write(dir.join("prompt.txt"), &prompt);
        Ok(Exported { files, size: [c.w, c.h], faces, prompt })
    }

    /// 平らな並べ絵に描いた絵（`image`）を、面へ戻す（紙の表の展開図の絵に重ねる。元に戻せる）。戻した面の数を返す。
    pub(super) fn apply_ai_layout(&mut self, image: &Path, layout: Option<&Path>) -> Result<usize, String> {
        let work = self.prepare_ai_layout(image, layout)?;
        let (base, faces) = work()?;
        self.set_base(0, Some(base), true);
        Ok(faces)
    }

    /// `apply_ai_layout` と同じことを、別のスレッドで行う（大きな絵を読み、展開図へ移して PSD にするので、数秒かかる）。
    /// 終わったら `layout_frame` が貼り、`then` に従って知らせる。
    pub(super) fn apply_ai_layout_later(&mut self, image: &Path, layout: Option<&Path>, then: LayoutThen) {
        let work = match self.prepare_ai_layout(image, layout) {
            Ok(work) => work,
            Err(e) => return self.layout_failed(then, e),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("ai-layout".into()).spawn(move || drop(tx.send(work()))).is_err() {
            return self.layout_failed(then, t!("Could not start the work").to_owned());
        }
        self.layout_job = Some(PendingLayout { rx, then });
        self.say(t!("Putting the image on the faces…"));
    }

    /// 別のスレッドで貼る絵ができていれば、貼って知らせる。毎回の描画で呼ぶ。
    pub(super) fn layout_frame(&mut self, ctx: &eframe::egui::Context) {
        let Some(job) = &self.layout_job else { return };
        let done = match job.rx.try_recv() {
            Ok(done) => done,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(t!("Could not put the image on the faces").to_owned()),
        };
        let then = self.layout_job.take().expect("貼る作業").then;
        match done {
            Ok((base, faces)) => {
                self.set_base(0, Some(base), true);
                match then {
                    LayoutThen::Say => self.say(t!("Put the image on {faces} face(s). Press Ctrl+Z to undo.")),
                    LayoutThen::Candidate(index) => {
                        self.imagegen.applied = Some(index);
                        self.say(t!("Put image {} on {faces} face(s). Press Ctrl+Z to undo.", index + 1));
                    }
                }
            }
            Err(e) => self.layout_failed(then, e),
        }
    }

    fn layout_failed(&mut self, then: LayoutThen, e: String) {
        match then {
            LayoutThen::Say => self.say(e),
            LayoutThen::Candidate(_) => self.imagegen.error = Some(e),
        }
    }

    /// 並べ絵を貼る作業の、画面のスレッドでの下ごしらえ（並びが今の箱と合うかを確かめ、材料を集める）。
    /// 返すのは、重い作業（絵を読み、面へ移し、PSD にして読み直す）。どのスレッドでも行える。
    fn prepare_ai_layout(&self, image: &Path, layout: Option<&Path>) -> Result<impl FnOnce() -> LayoutDone + Send + 'static, String> {
        let spec = match layout.map(Path::to_owned).or_else(|| beside(image, "layout.json")) {
            Some(json) => {
                let text = std::fs::read_to_string(&json).map_err(|e| t!("Could not read {}: {e}", json.display()))?;
                LayoutSpec::from_json(&serde_json::from_str(&text).map_err(|e| t!("Could not read {}: {e}", json.display()))?)?
            }
            None => self.last_layout.as_ref().map(|(_, s)| s.clone()).ok_or_else(|| t!("No layout.json was found beside the image. Save the flat layout first, and keep layout.json in the same folder as the generated image.").to_owned())?,
        };
        let atlas = self.atlas();
        let same = |a: P2, b: P2| (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5;
        if !same(spec.lo, atlas.lo) || !same(spec.hi, atlas.hi) || !same(spec.min, self.template.min) || !same(spec.max, self.template.max) {
            return Err(t!("The layout does not match the current box (the shape or the dimensions have changed since it was saved).").to_owned());
        }
        let tpl = (*self.template).clone();
        let export = self.export_frame();
        let bleed = self.output.bleed;
        let base = self.bases[0].clone();
        let sheet_size = [self.sheet.w, self.sheet.h];
        let image = image.to_owned();
        Ok(move || {
        let (iw, ih, rgba) = read_image(&image)?;
        let (want, got) = (spec.canvas.w as f32 / spec.canvas.h as f32, iw as f32 / ih as f32);
        if (want / got - 1.0).abs() > 0.02 {
            return Err(t!("The image is {iw} x {ih}, but the layout was {} x {}. Use an image with the same width-to-height ratio.", spec.canvas.w, spec.canvas.h));
        }
        // 同じ範囲を、絵の画素の数で。
        let img_frame = Frame { ppm: spec.canvas.ppm * iw as f32 / spec.canvas.w as f32, w: iw, h: ih, ..spec.canvas };
        let tpl = &tpl;
        // 生成した絵は、箱全体で 1000〜4000 画素ほど。展開図へは 300 dpi までで貼れば足りる。
        let frame = if export.dpi_value() > 300.0 { Frame::dpi(tpl, 300.0, bleed.max(0.0)) } else { export };
        let sheet = make_sheet_art_at(tpl, frame);
        let zone = (bleed > 0.0).then(|| bleed_zone(tpl, &sheet, bleed));
        let placed = from_atlas(&rgba, &img_frame, &atlas, tpl, &frame, zone.as_ref());
        let mut art = base.as_ref().map_or_else(|| vec![0u8; frame.w * frame.h * 4], |base| base.fitted(tpl, frame));
        alpha_over(&mut art, &placed);
        let guides = t!("{guides} (cut lines, fold lines)", guides = pakenoba_i18n::tr(crate::art::GUIDE_LAYER_PREFIX));
        let psd = build_psd(frame.w, frame.h, frame.dpi_value(), (pakenoba_i18n::tr("Artwork"), art), Vec::new(), (guides, sheet.lines), None)?;
        let stem = image.file_stem().map_or_else(|| t!("Generated").to_owned(), |s| s.to_string_lossy().into_owned());
        let faces = atlas.places.len();
        let name = t!("{stem} (on the faces).psd");
        let file = pakenoba_core::project::Asset::new(name.clone(), psd, [0.0, 0.0], super::file::now_local());
        let base = super::base::BaseArt::read(file, false, sheet_size).map_err(|e| t!("Could not read {name}: {e}"))?;
        Ok((base, faces))
        })
    }

    /// 斜めの箱の絵を書き出す（生成AI用の画像と同じもの）。指示文の下書きも返す。
    pub(super) fn export_ai_view(&mut self, dir: &Path, size: [u32; 2], design: &str) -> Result<Exported, String> {
        let spec = self.view_spec(size);
        let files = self.write_view(dir, &spec)?;
        self.last_view = Some((dir.to_owned(), spec));
        let prompt = view_prompt(design);
        let _ = std::fs::write(dir.join("prompt.txt"), &prompt);
        Ok(Exported { files, size: [size[0] as usize, size[1] as usize], faces: Vec::new(), prompt })
    }

    /// 斜めの箱の絵に描いた絵を、面へ貼る。描かれた箱の形がマスクとずれていれば（`force` でなければ）止める。
    /// (貼った面の数, 重なり) を返す。
    pub(super) fn apply_ai_view(&mut self, image: &Path, force: bool) -> Result<(usize, Option<f32>), String> {
        let json = super::viewgen::find_view_json(image);
        let spec = match &json {
            Some(json) => {
                let text = std::fs::read_to_string(json).map_err(|e| t!("Could not read {}: {e}", json.display()))?;
                let value: Value = serde_json::from_str(&text).map_err(|e| t!("Could not read {}: {e}", json.display()))?;
                super::viewgen::ViewSpec::from_json(&value)?
            }
            None => self.last_view.as_ref().map(|(_, s)| s.clone()).ok_or_else(|| t!("No view.json was found beside the image. Save the images for generative AI first, and keep view.json in the same folder as the generated image.").to_owned())?,
        };
        // 描かれた箱の形と、書き出したマスクの重なり。
        let mask_path = json.as_deref().and_then(Path::parent).map(|d| d.join("mask.png")).or_else(|| self.last_view.as_ref().map(|(d, _)| d.join("mask.png")));
        let overlap = match mask_path.filter(|p| p.exists()) {
            Some(mask) => {
                let (mw, mh, m) = read_image(&mask)?;
                let (iw, ih, img) = read_image(image)?;
                silhouette_overlap(&img, iw, ih, &m, mw, mh)
            }
            None => None,
        };
        if let Some(o) = overlap
            && o < MIN_OVERLAP
            && !force
        {
            return Err(t!("The box in the generated image is out of place ({:.0}% overlap with the mask; {:.0}% or more is needed). Generate again keeping the box exactly where it is, or use the flat layout. To put it on anyway, pass force.", o * 100.0, MIN_OVERLAP * 100.0));
        }
        let even = self.output.even_faces;
        let faces = self.apply_view_image(image, &spec, even)?;
        Ok((faces, overlap))
    }
}

impl App {
    /// 画面から: 平らな並べ絵を、選んだフォルダの中に新しいフォルダを作って書く。
    pub(super) fn export_layout_ui(&mut self) {
        let project = self.file.path.as_deref().and_then(Path::file_stem).map_or_else(|| t!("PAKENOBA").to_owned(), |s| s.to_string_lossy().into_owned());
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let dir = match self.answer_export.take() {
            Some(answer) => answer,
            None => {
                let mut dialog = rfd::FileDialog::new().set_title(t!("Choose a folder for the flat layout"));
                if let Some(dir) = self.file.path.as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(folder) = dialog.pick_folder() else { return };
                folder.join(format!("{project}_layout_{stamp}"))
            }
        };
        match self.export_ai_layout(&dir, 1536, "") {
            Ok(out) => self.say(t!("Saved the flat layout ({} x {}) and a prompt draft in {}.", out.size[0], out.size[1], dir.display())),
            Err(e) => self.say(e),
        }
    }

    /// 画面から: 平らな並べ絵に描いた絵を選び、面へ戻す。
    pub(super) fn import_layout_ui(&mut self) {
        let image = match self.answer_replace.take() {
            Some(answer) => answer,
            None => {
                let mut dialog = rfd::FileDialog::new().set_title(t!("Choose the generated image")).add_filter(t!("Images"), &["png", "jpg", "jpeg", "psd"]);
                if let Some((dir, _)) = &self.last_layout {
                    dialog = dialog.set_directory(dir);
                }
                let Some(path) = dialog.pick_file() else { return };
                path
            }
        };
        self.apply_ai_layout_later(&image, None, LayoutThen::Say);
    }
}

/// 並べ絵を貼り終えたら、どう知らせるか。
pub(super) enum LayoutThen {
    /// 下の帯で知らせる。
    Say,
    /// 画像の生成の窓の、候補 `n` を貼った。
    Candidate(usize),
}

/// 別のスレッドで並べ絵を貼っている途中のもの。
pub(super) struct PendingLayout {
    rx: std::sync::mpsc::Receiver<LayoutDone>,
    then: LayoutThen,
}

/// 貼る展開図の絵と、貼った面の数。
type LayoutDone = Result<(super::base::BaseArt, usize), String>;

/// 並びの上の点が、どれかの面の中か。
fn atlas_has(atlas: &super::atlas::Atlas, tpl: &pakenoba_core::template::Template, q: P2) -> bool {
    atlas.places.iter().any(|&(panel, place)| pakenoba_core::template::inside(&tpl.panels[panel].outline, place.point(q)))
}

/// 平らな並べ絵に描かせる指示文の下書き（英語。画像生成モデルは英語の指示がいちばん効く）。
fn layout_prompt(design: &str, faces: &[Value], size: [usize; 2]) -> String {
    let list: Vec<String> = faces.iter().map(|f| format!("- \"{}\": x {}, y {}, {} x {} px", f["name"].as_str().unwrap_or_default(), f["x"], f["y"], f["w"], f["h"])).collect();
    let design = if design.trim().is_empty() { "<describe the package design here>" } else { design.trim() };
    format!(
        "Edit this image. It shows the outside faces of a paper box unfolded flat (a {w} x {h} px layout): each grey area with a black outline in guide.png is one face, seen straight on and upright, exactly as it looks when the box is assembled. \
Paint packaging artwork onto the faces: {design}\n\n\
Rules:\n\
- Keep the canvas size, and keep every face exactly where it is, with the same size and shape. Do not move, rotate, crop or resize anything.\n\
- Paint only inside the faces. Keep everything outside the faces plain white.\n\
- Treat each face as flat printed artwork: no 3D box, no perspective, no shadows, no mockup, no table or background.\n\
- Do not draw the outlines, fold lines or the grey of the guide. Artwork may continue across a shared edge between neighbouring faces.\n\
- Keep any text short and readable, and upright on its face.\n\n\
Faces (pixel boxes):\n{list}",
        w = size[0],
        h = size[1],
        list = list.join("\n"),
    )
}

/// 斜めの箱の絵に描かせる指示文の下書き。
fn view_prompt(design: &str) -> String {
    let design = if design.trim().is_empty() { "<describe the package design here>" } else { design.trim() };
    format!(
        "Edit reference.png. It is a plain paper box seen from an angle. Paint packaging artwork onto its faces: {design}\n\n\
Rules:\n\
- Keep the box exactly where it is: the same size, angle, position and outline (see mask.png and lineart.png). Do not move, rotate or crop it.\n\
- Keep the background plain white. No table, no shadow on the ground, no props.\n\
- Light the faces evenly, without strong shadows or reflections, so the artwork can be taken back onto the box.\n\
- Keep the canvas size."
    )
}

#[cfg(test)]
mod tests {
    use super::super::Initial;
    use super::*;

    fn sample() -> App {
        let mut app = App::new(&Initial::default());
        let (_, text) = super::super::samples::SAMPLES[3];
        let opened = pakenoba_core::project::Project::from_text(text).unwrap();
        assert!(app.apply_project(opened.project).is_empty());
        app.output.dpi = 100;
        app
    }

    #[test]
    fn 並べ絵を書き出し_大きさの違う絵でも面へ戻せる() {
        let mut app = sample();
        let dir = std::env::temp_dir().join(format!("pakenoba-ai-layout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        if std::env::var_os("PAKENOBA_SAMPLE").is_some() {
            app.export_ai_layout(Path::new("/tmp/ai-layout"), 1536, "a red box").unwrap();
        }
        let out = app.export_ai_layout(&dir, 1536, "a red box").unwrap();
        assert!(out.size == [1536, 1024] || out.size == [1024, 1536] || out.size == [1536, 1536], "{:?}", out.size);
        assert_eq!(out.faces.len(), 6);
        assert!(out.prompt.contains("a red box") && out.prompt.contains("正面"));
        for name in ["layout.png", "guide.png", "mask.png", "layout.json", "prompt.txt"] {
            assert!(dir.join(name).exists(), "{name}");
        }
        // 生成された絵のかわり: 下絵の面の中を赤に塗り、半分の大きさにしたもの。
        let (gw, gh, guide) = read_image(&dir.join("guide.png")).unwrap();
        let (hw, hh) = (gw / 2, gh / 2);
        let mut half = vec![0u8; hw * hh * 4];
        for y in 0..hh {
            for x in 0..hw {
                let g = &guide[((y * 2) * gw + x * 2) * 4..][..4];
                let red = g[0] == 236 && g[1] == 236;
                half[(y * hw + x) * 4..][..4].copy_from_slice(if red { &[220, 30, 30, 255] } else { &[255, 255, 255, 255] });
            }
        }
        let image = dir.join("generated.png");
        std::fs::write(&image, super::super::outputs::png_bytes(hw as u32, hh as u32, &half).unwrap()).unwrap();
        let faces = app.apply_ai_layout(&image, None).unwrap();
        assert_eq!(faces, 6);
        let base = app.bases[0].as_ref().expect("展開図の絵になる");
        let frame = Frame::of(&app.template, 2.0, 0.0);
        let fitted = base.fitted(&app.template, frame);
        // 正面の中ほどは赤。
        let front = app.template.panels.iter().position(|p| p.name == "正面").unwrap();
        let o = &app.template.panels[front].outline;
        let mid = [o.iter().map(|p| p[0]).sum::<f32>() / o.len() as f32, o.iter().map(|p| p[1]).sum::<f32>() / o.len() as f32];
        let [x, y] = frame.to_px(mid);
        let p = &fitted[(y as usize * frame.w + x as usize) * 4..][..4];
        assert!(p[0] > 200 && p[1] < 60 && p[3] > 200, "{p:?}");
        // 違う型では戻さない。
        app.dims.w += 20.0;
        let (tpl, surface, problems) = app.dims.build();
        (app.template, app.surface, app.problems) = (tpl, surface, problems);
        assert!(app.apply_ai_layout(&image, None).unwrap_err().contains("match"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 描かれた箱の形のずれを測る() {
        // 8 x 8 のマスク: まん中の 4 x 4 が箱。
        let mut mask = vec![0u8; 8 * 8 * 4];
        let mut img = [255u8, 255, 255, 255].repeat(64);
        for y in 2..6 {
            for x in 2..6 {
                mask[(y * 8 + x) * 4] = 255;
                img[(y * 8 + x) * 4..][..3].copy_from_slice(&[200, 40, 40]);
            }
        }
        assert_eq!(silhouette_overlap(&img, 8, 8, &mask, 8, 8), Some(1.0));
        // 1 画素右へずれた絵。
        let mut shifted = [255u8, 255, 255, 255].repeat(64);
        for y in 2..6 {
            for x in 3..7 {
                shifted[(y * 8 + x) * 4..][..3].copy_from_slice(&[200, 40, 40]);
            }
        }
        let o = silhouette_overlap(&shifted, 8, 8, &mask, 8, 8).unwrap();
        assert!((o - 12.0 / 20.0).abs() < 1e-3, "{o}");
        // 背景を描き込まれた絵は測れない。
        let mut busy = img.clone();
        busy[..4].copy_from_slice(&[0, 0, 0, 255]);
        assert_eq!(silhouette_overlap(&busy, 8, 8, &mask, 8, 8), None);
    }

    #[test]
    fn コマンドで並べ絵を書き出し_戻す() {
        use serde_json::json;
        let mut app = sample();
        let dir = std::env::temp_dir().join(format!("pakenoba-ai-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out = app.run_command("person", "export.ai_layout", json!({ "path": dir, "long": 1024, "design": "kraft paper with a green leaf" })).unwrap();
        assert_eq!(out["files"].as_array().unwrap().len(), 4);
        assert!(out["prompt"].as_str().unwrap().contains("green leaf"));
        let w = out["size"][0].as_u64().unwrap();
        assert_eq!(w.max(out["size"][1].as_u64().unwrap()), 1024);
        // 書き出した今の絵を、そのまま「生成した絵」として戻す。
        std::fs::copy(dir.join("layout.png"), dir.join("generated.png")).unwrap();
        let back = app.run_command("person", "ai.apply_layout", json!({ "path": dir.join("generated.png") })).unwrap();
        assert_eq!(back["faces"], 6);
        assert!(app.run_command("person", "export.ai_layout", json!({ "path": dir, "long": 999 })).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
