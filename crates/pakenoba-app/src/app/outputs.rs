//! 出力の工程の、型紙の PSD 以外の書き出し。
//!
//! - 16:9 の画像（スライド用）: いまの視点の箱を、PNG で。背景は、明るい灰色、白、透明から選ぶ。
//! - 箱開けの動画: 閉じた箱が開く動きを、MP4（Windows。H.264、30 コマ）か GIF（20 コマ）で。少しずつ回り込む動きも付けられる。
//!   1 回の画面の更新で 1 コマずつ描き、別のスレッドで動画にまとめる（書き出しの間も、画面は止まらない）。
//! - 実寸の型紙: 展開図を実寸で、A4 か A3 に分けた PDF に（print.rs）。
//!
//! どれも、選んでいる柄の枠、カーソルの下の枠、ガイドの線を消した絵で描く。

use pakenoba_i18n::t;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

use eframe::egui;
use eframe::egui_wgpu;

use pakenoba_core::math::{Mat4, look_at, mat4_mul};
use pakenoba_core::scene::Scene;
use pakenoba_core::template::bounding_sphere;

use super::{App, Shown};
use crate::art::{compose, mirror, mirror_gray, sheet_lines};
use crate::gpu::{BoxRenderer, Look};
use crate::paint::{Canvas, Marks, paint};
use crate::print::{Paper, PrintSettings, ReadyColor, ReadySide, SheetPrint, print_pdf, print_ready_pdf, tile};

/// 出力の種類（左の一覧の順）。
pub(super) const OUTPUTS: [(&str, bool); 12] = [("Dieline (PSD)", true), ("16:9 image (for slides)", true), ("Box-opening video", true), ("Scene picture (shelf, table, 3D objects)", true), ("Full-size dieline (printed on A4 or A3 sheets)", true), ("Peek-in view (webcam)", true), ("Print-ready PDF (full size, with finish plates)", true), ("Images for generative AI (ControlNet, Firefly)", true), ("3D model (GLB, OBJ)", true), ("Variants side by side", true), ("Proof sheets (PDF)", true), ("Color vision check", true)];
/// バリエーションを並べた絵の出力の番号。
pub(super) const COMPARE_OUTPUT: usize = 9;
/// 校正紙の出力の番号。
pub(super) const PROOF_OUTPUT: usize = 10;
/// 色覚の見え方を並べる出力の番号。
pub(super) const VISION_OUTPUT: usize = 11;
/// 入稿用の PDF の出力の番号。
pub(super) const READY_OUTPUT: usize = 6;
/// 生成AI用の画像の出力の番号。
pub(super) const VIEW_OUTPUT: usize = 7;
/// 3D の書き出しの番号。
pub(super) const MODEL_OUTPUT: usize = 8;
/// 店の棚に並べた絵の番号。
pub(super) const SHELF_OUTPUT: usize = 3;

/// 画像の大きさ（16:9）。
pub(super) const SHOT_SIZES: [(&str, [u32; 2]); 2] = [("1920 x 1080", [1920, 1080]), ("3840 x 2160 (4K)", [3840, 2160])];
/// 背景の色。最後は透明。
const BACKGROUNDS: [(&str, [f32; 4]); 3] = [("Light gray", [0.93, 0.93, 0.92, 1.0]), ("White", [1.0, 1.0, 1.0, 1.0]), ("Transparent", [0.0, 0.0, 0.0, 0.0])];
/// 動画の大きさと、1 秒のコマ数。
const MOVIE_SIZES: [(&str, [u32; 2]); 3] = [("960 x 540", [960, 540]), ("1280 x 720", [1280, 720]), ("1920 x 1080", [1920, 1080])];
/// GIF の 1 秒のコマ数（プレビューもこれで動かす）。
const MOVIE_FPS: u32 = 20;
/// MP4 の 1 秒のコマ数。
const MP4_FPS: u32 = 30;

/// 動画の形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum MovieFormat {
    /// GIF（スライドにそのまま貼れる。色は 256 色まで）。
    #[default]
    Gif,
    /// MP4（H.264。色がきれいで小さい。Windows だけ）。
    Mp4,
}

impl MovieFormat {
    fn fps(self) -> u32 {
        match self {
            MovieFormat::Gif => MOVIE_FPS,
            MovieFormat::Mp4 => MP4_FPS,
        }
    }
}

/// 出力の設定。
#[derive(Clone)]
pub(super) struct OutputSettings {
    pub shot_size: usize,
    pub background: usize,
    pub movie_size: usize,
    pub movie_seconds: f32,
    /// 開けながら、少し回り込む。
    pub movie_turn: bool,
    /// 動画の形式。
    pub movie_format: MovieFormat,
    /// 店の棚に並べるときの、並べる数。
    /// 箱開けの動画を、店の棚に並べて描く。
    /// 動画も、場面（棚、テーブル、物）の中で描くか。
    pub movie_scene: bool,
    /// 3D の書き出しの絵の細かさ（`model3d::MODEL_DETAILS` の番号）。
    pub model_detail: usize,
    pub print: PrintSettings,
    /// 型紙の PSD と入稿用の PDF の細かさ（dpi。100 は画面と同じ）。
    pub dpi: u32,
    /// 塗り足しの幅（mm。0 なら付けない）。型紙の PSD と入稿用の PDF。
    pub bleed: f32,
    /// 生成AI用の画像の大きさ（`viewgen::VIEW_SIZES` の番号）。
    pub view_size: usize,
    /// 生成した絵を面へ貼るとき、面ごとの明るさをそろえる。
    pub even_faces: bool,
    /// 入稿用の PDF の絵の色（RGB のままか、CMYK にするか）。
    pub color: ReadyColorChoice,
    /// 型紙の PSD を、組み立て向き（外側の面を、箱の上での向きに並べたもの）で保存する。
    pub assembled: bool,
    /// バリエーションがあるとき、型紙の PSD と入稿用の PDF を、すべてのバリエーションぶん書き出す（1 つに 1 ファイル）。
    pub all_variants: bool,
    /// バリエーションを並べた絵を、箱（3D）で描く。偽なら展開図。
    pub compare_3d: bool,
    /// 並べた展開図に、共通と違うところの印を付ける。
    pub compare_marks: bool,
    /// 校正紙の紙（横長に使う）。
    pub proof_paper: Paper,
    /// バリエーションを並べた絵を、この色覚の見え方で描く。
    pub compare_vision: crate::vision::Vision,
}

/// 入稿用の PDF の絵の色の選び方。
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum ReadyColorChoice {
    /// RGB のまま（sRGB）。
    #[default]
    Rgb,
    /// CMYK。内蔵のコート紙のプロファイル（FOGRA39 の測定値に合わせたもの。CC0）。
    Fogra39,
    /// CMYK。使う人が選んだ ICC プロファイルのファイル（Japan Color 2001 Coated など）。
    Icc(PathBuf),
}

impl ReadyColorChoice {
    /// 画面に出す名前。
    pub fn label(&self) -> String {
        match self {
            ReadyColorChoice::Rgb => t!("RGB (as on screen)").to_owned(),
            ReadyColorChoice::Fogra39 => t!("CMYK: coated paper (built in, FOGRA39)").to_owned(),
            ReadyColorChoice::Icc(path) => t!("CMYK: {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
        }
    }

    /// CMYK のプロファイルを用意する（RGB なら `None`）。ファイルは、ここで読んで確かめる。
    pub fn profile(&self) -> Result<Option<std::borrow::Cow<'static, craft_cms::Profile>>, String> {
        match self {
            ReadyColorChoice::Rgb => Ok(None),
            ReadyColorChoice::Fogra39 => Ok(Some(std::borrow::Cow::Borrowed(craft_cms::builtin::Builtin::CoatedFogra39.profile()))),
            ReadyColorChoice::Icc(path) => {
                let bytes = std::fs::read(path).map_err(|e| t!("Could not read the ICC profile {}: {e}", path.display()))?;
                let profile = craft_cms::Profile::parse(&bytes).map_err(|e| t!("{} is not an ICC profile PAKENOBA can read: {e:?}", path.display()))?;
                if profile.color_space.channels() != 4 || !profile.can_be_destination() {
                    return Err(t!("{} is not a CMYK output profile", path.display()));
                }
                Ok(Some(std::borrow::Cow::Owned(profile)))
            }
        }
    }
}

impl Default for OutputSettings {
    fn default() -> Self {
        OutputSettings { shot_size: 0, background: 0, movie_size: 0, movie_seconds: 3.0, movie_turn: true, movie_format: if super::mp4::available() { MovieFormat::Mp4 } else { MovieFormat::Gif }, movie_scene: false, model_detail: 2, print: PrintSettings::default(), dpi: 350, bleed: 3.0, view_size: 0, even_faces: true, color: ReadyColorChoice::Rgb, assembled: false, all_variants: false, compare_3d: true, compare_marks: true, proof_paper: Paper::A4, compare_vision: crate::vision::Vision::Normal }
    }
}

/// 画面で再生している、箱開け動画のプレビュー。
pub(super) struct MoviePreview {
    start: std::time::Instant,
    /// はじめの視点（いまの視点）。
    yaw: f32,
    /// 隠している、選んだ柄の枠とガイド（終わったら戻す）。
    kept: Option<(Option<usize>, Vec<usize>, bool)>,
    pub(super) texture: Option<egui::TextureHandle>,
    /// 書き出す絵（止まった絵）のプレビュー。いまの開き具合と視点のまま描く。
    still: bool,
}

/// プレビューの絵の大きさ（動画と同じ 16:9）。
const PREVIEW_SIZE: [u32; 2] = [640, 360];

/// 書き出している途中の動画。
pub(super) struct MovieJob {
    frame: u32,
    total: u32,
    yaw: f32,
    /// 書き出しのあいだ隠している、選んだ柄の枠とガイド（終わったら戻す）。
    kept: Option<(Option<usize>, Vec<usize>, bool)>,
    /// 描いたが、まだ渡せていないコマ（渡し口が詰まっているとき。画面を止めないよう、待たずに次の画面で渡す）。
    pending: Option<(u32, Vec<u8>)>,
    send: Option<mpsc::SyncSender<(u32, Vec<u8>)>>,
    writer: Option<JoinHandle<Result<(), String>>>,
    path: PathBuf,
}

/// 動画のコマ `frame` の、開け具合（0〜1）と、回り込む角度（ラジアン）。
/// はじめの 1 割は閉じたまま、そのあと 6 割で開け、残りは開けたまま。
pub(super) fn movie_pose(frame: u32, total: u32, turn: bool) -> (f32, f32) {
    let t = frame as f32 / (total.max(2) - 1) as f32;
    let open = ((t - 0.1) / 0.6).clamp(0.0, 1.0);
    let eased = open * open * (3.0 - 2.0 * open);
    let swing = if turn { (t - 0.5) * 30f32.to_radians() } else { 0.0 };
    (eased, swing)
}

/// 箱の視点（立体の表示と同じ計算）。返すのは、投影と視点をかけたもの。
/// `view_aspect` は立体の表示の縦横比。画像は、立体の表示の中央を `aspect` の縦横比で切り抜いた範囲にする
/// （出力の工程で、立体の表示の上に描いた枠の中と同じになる）。
/// `whole` は描くもののすべて（視点は `mesh` に合わせ、遠くの場面まで描けるように、奥の限りは `whole` まで広げる）。
#[allow(clippy::too_many_arguments)]
fn camera(mesh: &[pakenoba_core::template::Vertex], whole: impl Iterator<Item = [f32; 3]>, aspect: f32, view_aspect: f32, yaw: f32, pitch: f32, zoom: f32, ortho: bool) -> Mat4 {
    let (center, radius) = bounding_sphere(mesh);
    let reach = whole.map(|p| ((p[0] - center[0]).powi(2) + (p[1] - center[1]).powi(2) + (p[2] - center[2]).powi(2)).sqrt()).fold(radius, f32::max);
    let fov = 30f32.to_radians();
    let dist = radius / (fov * 0.5).sin() * 1.1 / zoom / view_aspect.min(1.0);
    // 枠の高さが、立体の表示の高さのどれだけか。そのぶん、縦の画角を狭める。
    let share = if view_aspect > aspect { 1.0 } else { view_aspect / aspect };
    let fov_out = 2.0 * ((fov * 0.5).tan() * share).atan();
    let (dir, up) = super::views::orbit(yaw, pitch);
    let eye = [center[0] + dir[0] * dist, center[1] + dir[1] * dist, center[2] + dir[2] * dist];
    let view = look_at(eye, center, up);
    // 平行投影の表示なら、画像も平行投影にする。
    let proj = super::views::projection(ortho, fov_out, aspect, dist, reach);
    mat4_mul(&proj, &view)
}

/// 名前の拡張子をそろえる。
fn with_extension(path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        return path;
    }
    let mut name = path.file_name().map(|n| n.to_owned()).unwrap_or_default();
    name.push(format!(".{ext}"));
    path.with_file_name(name)
}

/// RGBA を PNG にする。
pub(super) fn png_bytes(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

impl App {
    /// 保存先を選んでもらう。`what` はダイアログの題、`ext` は拡張子、`suffix` ははじめの名前に足す言葉。
    pub(super) fn ask_output(&mut self, what: &str, filter: &str, ext: &str, suffix: &str) -> Option<PathBuf> {
        if let Some(answer) = self.answer_export.take() {
            return Some(with_extension(answer, ext));
        }
        self.track("export", serde_json::json!({ "format": ext }));
        let project = self.file.path.as_deref().and_then(Path::file_stem).map_or_else(|| t!("PAKENOBA").to_owned(), |s| s.to_string_lossy().into_owned());
        let mut dialog = rfd::FileDialog::new().set_title(what).add_filter(filter, &[ext]).set_file_name(format!("{project}_{suffix}.{ext}"));
        if let Some(dir) = self.file.path.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(dir);
        }
        dialog.save_file().map(|p| with_extension(p, ext))
    }

    /// 書き出し用に、枠とガイドのない絵を、箱に貼り直す。戻すときは `restore_marks`。
    pub(super) fn clean_art(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState) -> (Option<usize>, Vec<usize>, bool) {
        let kept = (self.selected.take(), std::mem::take(&mut self.extra), self.show_guides);
        self.show_guides = false;
        self.hover_decal = None;
        (self.art_dirty, self.back_dirty) = (true, true);
        self.refresh_art(ctx, Some(rs), Shown::SOLID_ONLY);
        kept
    }

    pub(super) fn restore_marks(&mut self, kept: (Option<usize>, Vec<usize>, bool)) {
        (self.selected, self.extra, self.show_guides) = kept;
        (self.art_dirty, self.back_dirty) = (true, true);
    }

    /// 場面の棚の上の段に、別のバリエーションを並べるなら、その絵を作って GPU に覚えさせる（絵が変わったときだけ）。
    /// 柄の並びを一時そのバリエーションに替えて絵を作り、元に戻す（いまの絵も作り直す）。
    pub(super) fn prepare_scene_art(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState, scene: &Scene) {
        let pakenoba_core::scene::Backdrop::Shelf(shelf) = scene.backdrop else { return };
        let Some(id) = shelf.upper_variant.filter(|&v| shelf.upper_across > 0 && Some(v) != self.variants.active) else { return };
        let Some(index) = self.variants.list.iter().position(|v| v.id == id) else { return };
        let key = self.variant_art_key(id);
        if self.renderer.as_ref().is_some_and(|r| r.has_variant_art(id, key)) {
            return;
        }
        let Some(view) = self.variant_views().into_iter().nth(index) else { return };
        let kept = std::mem::replace(&mut self.decals, view.decals);
        let kept_info = std::mem::replace(&mut self.info, view.info);
        let kept_finishes = std::mem::replace(&mut self.finishes, view.finishes);
        let marks = self.clean_art(ctx, rs);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.keep_variant_art(id, key);
        }
        self.restore_marks(marks);
        self.decals = kept;
        self.info = kept_info;
        self.finishes = kept_finishes;
        let marks = self.clean_art(ctx, rs);
        self.restore_marks(marks);
        self.refresh_info();
    }

    /// バリエーション `id` の絵の印（案件の中身と、紙の大きさが変わると変わる）。
    pub(super) fn variant_art_key(&self, id: u32) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.fingerprint(), id, self.sheet.w, self.sheet.h).hash(&mut h);
        h.finish()
    }

    /// いまの視点の箱を、`size` の画像に描く。`frame` が真なら、開けきった箱が収まる視点にする（動画で、コマごとに大きさが変わらないように）。
    /// `scene` があれば、その場面（棚やテーブル、いっしょに置く物）の中に描く。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_box(&mut self, rs: &egui_wgpu::RenderState, size: [u32; 2], open: [f32; 2], yaw: f32, background: [f32; 4], frame: bool, scene: Option<&Scene>) -> Result<Vec<u8>, String> {
        let mut mesh = self.template.build_mesh_at(self.fold, [1.0 - open[0], 1.0 - open[1]]);
        let mut fit = if frame { self.template.build_mesh_at(self.fold, [0.0, 1.0 - open[1]]) } else { mesh.clone() };
        let mut placed = Vec::new();
        let mut mesh_extra = Vec::new();
        let (mut upper_boxes, mut upper_variant) = (Vec::new(), None);
        // 場面では、真ん中の手前にこの箱、棚のほかの場所に閉じた箱。視点は、並べた箱と物に合わせる。
        if let Some(scene) = scene.filter(|s| !s.is_empty()) {
            let closed = self.template.build_mesh_at(self.fold, [1.0, 1.0]);
            // 場面の手前は、箱の正面の向き。分からなければ、見ている側。
            let (front, _) = self.dims.front_and_around(&self.template);
            let t = &self.template;
            let uv_of = |p: [f32; 2]| [(p[0] - t.min[0]) / (t.max[0] - t.min[0]), (t.max[1] - p[1]) / (t.max[1] - t.min[1])];
            let toward = super::scene::facing(&closed, &t.panels[front].outline, uv_of).unwrap_or([yaw.sin(), 0.0, yaw.cos()]);
            let axes = super::scene::frame_of(&closed, toward);
            // 棚の上の段に置く物は、上の段の棚板の上から測る。
            let lift = super::scene::upper_lift(&closed, &scene.backdrop);
            let mut bounds = Vec::new();
            for object in scene.objects.iter().filter(|o| !o.hidden) {
                if let Some(thing) = super::objects::loaded(object) {
                    let mut frame = axes;
                    if object.upper {
                        frame.origin[1] += lift;
                    }
                    let (parts, b) = super::objects::place(&thing, object, &frame, object.file.id());
                    placed.extend(parts);
                    bounds.push(b);
                }
            }
            let built = super::scene::build(&mesh, &closed, toward, &scene.backdrop, &bounds);
            let (all, mut upper) = (built.all, built.upper);
            // 上の段の箱: 別のバリエーションなら、その絵（覚えてあれば）で描く。なければ、いまの絵で。
            let variant = match scene.backdrop {
                pakenoba_core::scene::Backdrop::Shelf(shelf) => shelf.upper_variant.filter(|&v| Some(v) != self.variants.active && self.renderer.as_ref().is_some_and(|r| r.has_variant_art(v, self.variant_art_key(v)))),
                _ => None,
            };
            if variant.is_none() {
                mesh_extra.append(&mut upper);
            } else {
                upper_boxes = upper;
                upper_variant = variant;
            }
            let mut seen = built.fit;
            if seen.is_empty() {
                seen = if frame { Vec::new() } else { mesh.clone() };
            }
            // 物も、絵に収まるように（外接する箱の角を足す）。
            for (lo, hi) in &bounds {
                for k in 0..8 {
                    let pos = [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }];
                    seen.push(pakenoba_core::template::Vertex { pos, normal: [0.0, 1.0, 0.0], uv: [0.0; 2], kind: 0.0 });
                }
            }
            if frame {
                // 動画は、開けきった真ん中の箱も入るように。
                fit.extend(seen);
            } else {
                fit = seen;
            }
            mesh = all;
            mesh.append(&mut mesh_extra);
        }
        let aspect = size[0] as f32 / size[1] as f32;
        // 動画は、開けきった箱が画面いっぱいに収まる視点（向きだけ、いまの視点から取る）。
        // 場面の絵は、並べた箱が絵の中に収まるように（立体の表示の枠の形には合わせない）。
        let (view_aspect, zoom) = if frame { (aspect, 1.25) } else if scene.is_some() { (aspect, self.zoom) } else { (self.solid_aspect, self.zoom) };
        let whole = mesh.iter().chain(&upper_boxes).chain(placed.iter().flat_map(|p| &p.vertices)).map(|v| v.pos);
        let view_proj = camera(&fit, whole, aspect, view_aspect, yaw, self.pitch, zoom, self.ortho);
        let holes = self.holes();
        // 書き出す絵は、画面の見え方の模擬にかかわらず、そのままの色で描く。
        let look = Look { vision: crate::vision::Vision::Normal, ..self.look(yaw, self.pitch) };
        let mut extras: Vec<crate::gpu::Extra> = placed.iter().map(|p| crate::gpu::Extra { art: crate::gpu::ExtraArt::Image { key: p.key, image: (p.image.w as u32, p.image.h as u32, &p.image.rgba) }, vertices: &p.vertices }).collect();
        if let Some(v) = upper_variant {
            extras.push(crate::gpu::Extra { art: crate::gpu::ExtraArt::Variant(v), vertices: &upper_boxes });
        }
        self.renderer.get_or_insert_with(|| BoxRenderer::new(rs)).capture(rs, size, &mesh, &extras, view_proj, &look, holes, background)
    }

    /// 抜き穴を、絵柄の座標（0〜1）に直したもの。
    pub(super) fn holes(&self) -> [[f32; 4]; 2] {
        let t = &self.template;
        let (sheet_w, sheet_h) = (t.max[0] - t.min[0], t.max[1] - t.min[1]);
        let mut holes = [[0.0f32; 4]; 2];
        for (slot, h) in holes.iter_mut().zip(&t.holes) {
            *slot = [(h[0] - t.min[0]) / sheet_w, (t.max[1] - h[1]) / sheet_h, h[2] / sheet_w, h[3] / sheet_h];
        }
        holes
    }

    /// 16:9 の画像を書き出す。
    pub(super) fn export_image(&mut self, ctx: &egui::Context) {
        let Some(rs) = self.render_state.clone() else { return self.say(t!("This PC cannot draw the box, so the image cannot be exported.")) };
        let Some(path) = self.ask_output(t!("Save the 16:9 image"), "PNG", "png", t!("Image")) else { return };
        let size = SHOT_SIZES[self.output.shot_size].1;
        let background = BACKGROUNDS[self.output.background].1;
        let kept = self.clean_art(ctx, &rs);
        let scene = (self.output_kind == SHELF_OUTPUT).then(|| self.scene.clone());
        if let Some(scene) = &scene {
            self.prepare_scene_art(ctx, &rs, scene);
        }
        let result = self.render_box(&rs, size, self.open, self.yaw, background, false, scene.as_ref()).and_then(|rgba| png_bytes(size[0], size[1], &rgba));
        self.restore_marks(kept);
        match result.and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string())) {
            Ok(()) => self.say(t!("Saved {} ({} x {} px)", path.display(), size[0], size[1])),
            Err(e) => self.say(t!("Could not save the image: {e}")),
        }
    }

    /// 箱開けの動画を書き出しはじめる。コマは `movie_frame` で 1 つずつ描く。
    pub(super) fn export_movie(&mut self) {
        if self.movie.is_some() {
            return;
        }
        if self.render_state.is_none() {
            return self.say(t!("This PC cannot draw the box, so the video cannot be exported."));
        }
        if !self.template.can_open_at(0) {
            return self.say(t!("This box type has no opening motion."));
        }
        let format = if super::mp4::available() { self.output.movie_format } else { MovieFormat::Gif };
        let (kind, ext) = match format {
            MovieFormat::Gif => (t!("GIF animation"), "gif"),
            MovieFormat::Mp4 => (t!("MP4 video"), "mp4"),
        };
        let Some(path) = self.ask_output(t!("Save the box-opening video"), kind, ext, t!("box-opening")) else { return };
        let size = MOVIE_SIZES[self.output.movie_size].1;
        let total = ((self.output.movie_seconds * format.fps() as f32).round() as u32).max(10);
        if format == MovieFormat::Mp4 {
            // コマは番号の順に届く。届いた順に、MP4 に書く（エンコードは Media Foundation が手分けする）。
            let (send, receive) = mpsc::sync_channel::<(u32, Vec<u8>)>(4);
            let file_path = path.clone();
            let writer = std::thread::Builder::new()
                .name("pakenoba-movie".to_owned())
                .spawn(move || -> Result<(), String> {
                    let mut writer = super::mp4::Writer::create(&file_path, size[0], size[1], MP4_FPS)?;
                    for (_, rgba) in receive {
                        writer.push(&rgba)?;
                    }
                    writer.finish()
                })
                .map_err(|e| e.to_string());
            match writer {
                Ok(writer) => {
                    self.movie = Some(MovieJob { frame: 0, total, yaw: self.yaw, kept: None, pending: None, send: Some(send), writer: Some(writer), path });
                    self.say(t!("Exporting the video…"));
                }
                Err(e) => self.say(t!("Could not export the video: {e}")),
            }
            return;
        }
        // コマを受け取って GIF にまとめる。色を 256 色に絞るのが重いので、何人かで手分けして絞り、書く係が順に並べて書く。
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(1).clamp(1, 6);
        let (send, receive) = mpsc::sync_channel::<(u32, Vec<u8>)>(workers * 2);
        let file_path = path.clone();
        let writer = std::thread::Builder::new()
            .name("pakenoba-movie".to_owned())
            .spawn(move || -> Result<(), String> {
                let file = std::fs::File::create(&file_path).map_err(|e| e.to_string())?;
                let mut encoder = gif::Encoder::new(std::io::BufWriter::new(file), size[0] as u16, size[1] as u16, &[]).map_err(|e| e.to_string())?;
                encoder.set_repeat(gif::Repeat::Infinite).map_err(|e| e.to_string())?;
                let receive = std::sync::Arc::new(std::sync::Mutex::new(receive));
                let (done_send, done) = mpsc::channel::<(u32, gif::Frame<'static>)>();
                let mut pool = Vec::new();
                for _ in 0..workers {
                    let (receive, done_send) = (receive.clone(), done_send.clone());
                    pool.push(std::thread::spawn(move || {
                        loop {
                            let next = receive.lock().unwrap_or_else(|e| e.into_inner()).recv();
                            let Ok((index, mut rgba)) = next else { return };
                            let mut frame = gif::Frame::from_rgba_speed(size[0] as u16, size[1] as u16, &mut rgba, 10);
                            frame.delay = (100 / MOVIE_FPS) as u16;
                            if done_send.send((index, frame)).is_err() {
                                return;
                            }
                        }
                    }));
                }
                drop(done_send);
                // 手分けした結果は、終わった順に届く。番号の順に並べて書く。
                let mut waiting = std::collections::BTreeMap::new();
                let mut next = 0u32;
                for (index, frame) in done {
                    waiting.insert(index, frame);
                    while let Some(frame) = waiting.remove(&next) {
                        encoder.write_frame(&frame).map_err(|e| e.to_string())?;
                        next += 1;
                    }
                }
                for worker in pool {
                    let _ = worker.join();
                }
                Ok(())
            })
            .map_err(|e| e.to_string());
        match writer {
            Ok(writer) => {
                self.movie = Some(MovieJob { frame: 0, total, yaw: self.yaw, kept: None, pending: None, send: Some(send), writer: Some(writer), path });
                self.say(t!("Exporting the video…"));
            }
            Err(e) => self.say(t!("Could not export the video: {e}")),
        }
    }

    /// 箱開け動画のプレビューを始める（もう一度押すと止める）。
    pub(super) fn toggle_movie_preview(&mut self) {
        if self.movie_preview.is_some() {
            return self.stop_movie_preview();
        }
        if self.render_state.is_none() || !self.template.can_open_at(0) {
            return;
        }
        self.movie_preview = Some(MoviePreview { start: std::time::Instant::now(), yaw: self.yaw, kept: None, texture: None, still: false });
    }

    /// 書き出す絵のプレビューを始める（もう一度押すと止める）。棚に並べたときに、どう写るかを見る。
    pub(super) fn toggle_still_preview(&mut self) {
        if self.movie_preview.is_some() {
            return self.stop_movie_preview();
        }
        if self.render_state.is_none() {
            return;
        }
        self.movie_preview = Some(MoviePreview { start: std::time::Instant::now(), yaw: self.yaw, kept: None, texture: None, still: true });
    }

    fn stop_movie_preview(&mut self) {
        if let Some(kept) = self.movie_preview.take().and_then(|p| p.kept) {
            self.restore_marks(kept);
        }
    }

    /// プレビューの 1 コマを描く（画面の更新ごと）。書き出すときと同じ視点と背景で、小さく描く。
    pub(super) fn movie_preview_frame(&mut self, ctx: &egui::Context) {
        let Some(preview) = &self.movie_preview else { return };
        if self.workspace != super::Workspace::Output || self.movie.is_some() {
            return self.stop_movie_preview();
        }
        let Some(rs) = self.render_state.clone() else { return };
        let total = ((self.output.movie_seconds * MOVIE_FPS as f32).round() as u32).max(10);
        // 最後のコマのあと 0.8 秒止めてから、はじめに戻ってくり返す。
        let cycle = total as f32 / MOVIE_FPS as f32 + 0.8;
        let t = preview.start.elapsed().as_secs_f32() % cycle;
        let frame = ((t * MOVIE_FPS as f32) as u32).min(total - 1);
        let yaw0 = preview.yaw;
        let still = preview.still;
        if preview.kept.is_none() {
            let kept = self.clean_art(ctx, &rs);
            if let Some(preview) = self.movie_preview.as_mut() {
                preview.kept = Some(kept);
            }
        }
        let (open, swing) = movie_pose(frame, total, self.output.movie_turn);
        let background = BACKGROUNDS[self.output.background.min(1)].1;
        // 止まった絵のプレビューは、いまの視点と開き具合で、書き出す絵と同じように描く（視点を回すと付いてくる）。
        let scene = (still || self.output.movie_scene).then(|| self.scene.clone());
        if let Some(scene) = &scene {
            self.prepare_scene_art(ctx, &rs, scene);
        }
        let drawn = if still { self.render_box(&rs, PREVIEW_SIZE, self.open, self.yaw, background, false, scene.as_ref()) } else { self.render_box(&rs, PREVIEW_SIZE, [open, 0.0], yaw0 + swing, background, true, scene.as_ref()) };
        if let Ok(rgba) = drawn {
            let image = egui::ColorImage::from_rgba_unmultiplied([PREVIEW_SIZE[0] as usize, PREVIEW_SIZE[1] as usize], &rgba);
            if let Some(preview) = self.movie_preview.as_mut() {
                match &mut preview.texture {
                    Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                    None => preview.texture = Some(ctx.load_texture("movie-preview", image, egui::TextureOptions::LINEAR)),
                }
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(1000 / MOVIE_FPS as u64));
    }

    /// 立体の表示の上に、プレビューを重ねる（書き出す動画と同じ 16:9 の枠に）。押すと止める。
    pub(super) fn movie_preview_overlay(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(texture) = self.movie_preview.as_ref().and_then(|p| p.texture.clone()) else { return };
        let target = PREVIEW_SIZE[0] as f32 / PREVIEW_SIZE[1] as f32;
        let aspect = rect.width() / rect.height();
        let frame = if aspect > target { egui::Rect::from_center_size(rect.center(), egui::vec2(rect.height() * target, rect.height())) } else { egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), rect.width() / target)) };
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(200));
        painter.image(texture.id(), frame, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        let label = painter.layout_no_wrap(t!("Preview (click to stop)").to_owned(), egui::FontId::proportional(13.0), egui::Color32::WHITE);
        let at = frame.left_top() + egui::vec2(10.0, 8.0);
        painter.rect_filled(egui::Rect::from_min_size(at - egui::vec2(6.0, 3.0), label.size() + egui::vec2(12.0, 6.0)), 4.0, egui::Color32::from_black_alpha(160));
        painter.galley(at, label, egui::Color32::WHITE);
        let response = ui.interact(rect, ui.scope_id().with("movie-preview"), egui::Sense::click());
        if response.clicked() {
            self.stop_movie_preview();
        }
    }

    /// いまの動きの設定を、名前を付けてプリセットに残す（同じ名前があれば上書き）。
    fn save_motion(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let preset = super::settings::MotionPreset { name: name.to_owned(), seconds: self.output.movie_seconds, turn: self.output.movie_turn, yaw: self.yaw, pitch: self.pitch, size: self.output.movie_size, background: self.output.background };
        match self.settings.motions.iter_mut().find(|m| m.name == name) {
            Some(old) => *old = preset,
            None => self.settings.motions.push(preset),
        }
        if let Err(e) = self.settings.save() {
            self.say(e);
        } else {
            self.say(t!("Saved the motion preset \"{name}\". It can be used in any project."));
        }
    }

    /// プリセットの動きにする（視点も、その向きへ回す）。
    fn use_motion(&mut self, index: usize) {
        let Some(m) = self.settings.motions.get(index).cloned() else { return };
        self.output.movie_seconds = m.seconds;
        self.output.movie_turn = m.turn;
        self.output.movie_size = m.size.min(MOVIE_SIZES.len() - 1);
        self.output.background = m.background.min(1);
        self.look_from(m.yaw, m.pitch);
        if let Some(preview) = self.movie_preview.as_mut() {
            preview.yaw = m.yaw;
            preview.start = std::time::Instant::now();
        }
    }

    /// 動画のコマを 1 つ描いて渡す。描き終わったら、書き終わるのを待って知らせる。画面の更新ごとに呼ぶ。
    pub(super) fn movie_frame(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.movie else { return };
        ctx.request_repaint();
        // 前の画面で渡せなかったコマがあれば、待たずに渡してみる（詰まっていれば、次の画面でまた）。
        if let Some((index, rgba)) = job.pending.take() {
            match job.send.as_ref().map(|send| send.try_send((index, rgba))) {
                Some(Err(mpsc::TrySendError::Full(back))) => {
                    job.pending = Some(back);
                    return;
                }
                Some(Err(mpsc::TrySendError::Disconnected(_))) | None => job.frame = job.total,
                Some(Ok(())) => {}
            }
        }
        if job.frame < job.total {
            let (frame, total, yaw0) = (job.frame, job.total, job.yaw);
            let Some(rs) = self.render_state.clone() else { return };
            // 柄の絵は、はじめに 1 回だけ、選んだ枠とガイドを消して作り直す（コマごとに作り直さない）。
            if self.movie.as_ref().is_some_and(|job| job.kept.is_none()) {
                let kept = self.clean_art(ctx, &rs);
                if let Some(job) = self.movie.as_mut() {
                    job.kept = Some(kept);
                }
            }
            let (open, swing) = movie_pose(frame, total, self.output.movie_turn);
            let size = MOVIE_SIZES[self.output.movie_size].1;
            let background = BACKGROUNDS[self.output.background.min(1)].1;
            let scene = self.output.movie_scene.then(|| self.scene.clone());
            if let Some(scene) = &scene {
                self.prepare_scene_art(ctx, &rs, scene);
            }
            let rendered = self.render_box(&rs, size, [open, 0.0], yaw0 + swing, background, true, scene.as_ref());
            let job = self.movie.as_mut().expect("movie job present");
            match rendered {
                Ok(rgba) => {
                    match job.send.as_ref().map(|send| send.try_send((frame, rgba))) {
                        Some(Ok(())) => {}
                        Some(Err(mpsc::TrySendError::Full(back))) => job.pending = Some(back),
                        _ => job.frame = job.total,
                    }
                    job.frame = (job.frame + 1).min(job.total);
                    let progress = t!("Exporting the video… frame {} of {}", job.frame, job.total);
                    self.say(progress);
                }
                Err(e) => {
                    let kept = self.movie.take().and_then(|job| job.kept);
                    if let Some(kept) = kept {
                        self.restore_marks(kept);
                    }
                    return self.say(t!("Could not export the video: {e}"));
                }
            }
            return;
        }
        // 描き終わった。渡し口を閉じて、書き終わるのを待つ（待つあいだも、画面は止めない）。
        if job.pending.is_some() {
            return;
        }
        job.send = None;
        if job.writer.as_ref().is_some_and(|w| !w.is_finished()) {
            self.say(t!("Finishing the video…"));
            return;
        }
        let job = self.movie.take().expect("movie job present");
        if let Some(kept) = job.kept {
            self.restore_marks(kept);
        }
        let result = job.writer.map_or(Ok(()), |w| w.join().unwrap_or_else(|_| Err(t!("Exporting stopped partway").to_owned())));
        match result {
            Ok(()) => self.say(t!("Saved {} ({} frames)", job.path.display(), job.total)),
            Err(e) => self.say(t!("Could not save the video: {e}")),
        }
    }

    /// 実寸の型紙の PDF を書き出す。
    pub(super) fn export_print(&mut self) {
        let Some(path) = self.ask_output(t!("Save the full-size dieline"), "PDF", "pdf", t!("full-size dieline")) else { return };
        match self.print_file(&path) {
            Ok(pages) => self.say(t!("Saved {} ({} {pages} sheet(s)). Print at \"Actual size\" (100%).", path.display(), self.output.print.paper.name())),
            Err(e) => self.say(t!("Could not save the full-size dieline: {e}")),
        }
    }

    /// 実寸の型紙の PDF を書き、紙の枚数を返す。
    pub(super) fn print_file(&self, path: &std::path::Path) -> Result<usize, String> {
        let (w, h) = (self.sheet.w, self.sheet.h);
        // 柄と紙の色だけの絵（ガイドの線は、PDF に線で描く）。
        let art = compose(&self.sheet, self.custom[0].as_deref(), false, |rgba| paint(&self.surface, &self.template, &self.decals, Marks::default(), false, Canvas::output(w, h, rgba)));
        let (cuts, folds) = sheet_lines(&self.template);
        let title = self.project_name();
        let sheet = SheetPrint { min: self.template.min, max: self.template.max, w, h, rgba: &art, cuts: &cuts, folds: &folds, title: &title };
        print_pdf(&sheet, &self.output.print).and_then(|bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))?;
        let size = [self.template.max[0] - self.template.min[0], self.template.max[1] - self.template.min[1]];
        Ok(self.used_tiles(size, &tile(size, &self.output.print)).len())
    }

    /// 入稿用の PDF を保存する（ダイアログで場所を選ぶ）。
    pub(super) fn export_ready(&mut self) {
        let Some(path) = self.ask_output(t!("Save the print-ready PDF"), "PDF", "pdf", t!("print-ready")) else { return };
        let color = match self.output.color {
            ReadyColorChoice::Rgb => "rgb",
            ReadyColorChoice::Fogra39 => "cmyk_builtin",
            ReadyColorChoice::Icc(_) => "cmyk_icc",
        };
        self.track("print_ready_color", serde_json::json!({ "color": color }));
        self.start_export(super::export::ExportKind::Ready, path);
    }

    /// 入稿用の PDF を書き、知らせる文を返す（書き出しのスレッドから呼ぶ）。
    pub(super) fn ready_message(&self, path: &Path) -> Result<String, String> {
        match self.ready_file(path) {
            Ok(pages) => {
                let note = self.coarse_note();
                Ok(format!("{}{note}", t!("Saved {} ({pages} page(s), with the finishing instructions on the last page).", path.display())))
            }
            Err(e) => Err(t!("Could not save the print-ready PDF: {e}")),
        }
    }

    /// 入稿用に刷る絵（紙の色は入れない。読み込んだ絵柄があれば、それごと）。展開図の表の向き。
    pub(super) fn ready_art(&self, out: &super::export::OutSheet, back: bool) -> Vec<u8> {
        let frame = out.sheet.frame;
        let zone = out.zone.as_ref();
        // 紙の色は入れず、読み込んだ絵柄（あれば）の上に、柄を描く。
        let mut art = out.custom()[usize::from(back)].map_or_else(|| vec![0u8; frame.w * frame.h * 4], <[u8]>::to_vec);
        paint(&self.surface, &self.template, &self.decals, Marks::default(), back, Canvas::bled(frame, zone, &mut art));
        if let Some(zone) = zone {
            crate::art::extend_edges(&mut art, frame, zone, None);
        }
        art
    }

    /// 入稿用の PDF を書き、ページの数を返す。表と、裏に柄があれば裏（裏から見た向き、左右を裏返す）。最後に指示のページ。
    pub(super) fn ready_file(&self, path: &Path) -> Result<usize, String> {
        let out = self.out_sheet();
        let frame = out.sheet.frame;
        let (w, h) = (frame.w, frame.h);
        let (min, max) = (self.template.min, self.template.max);
        let (cuts, folds) = sheet_lines(&self.template);
        let flip = |lines: &[(pakenoba_core::template::P2, pakenoba_core::template::P2)]| lines.iter().map(|&(a, b)| ([min[0] + max[0] - a[0], a[1]], [min[0] + max[0] - b[0], b[1]])).collect::<Vec<_>>();
        let front = (self.ready_art(&out, false), self.finish_plates(false, frame));
        let back = self.has_back_decals().then(|| {
            let plates = self.finish_plates(true, frame).into_iter().map(|p| crate::art::Plate { ink: mirror_gray(&p.ink, w), ..p }).collect::<Vec<_>>();
            (mirror(&self.ready_art(&out, true), w, h), plates, flip(&cuts), flip(&folds))
        });
        let mut sides = vec![ReadySide { label: "Front", rgba: &front.0, plates: &front.1, cuts: &cuts, folds: &folds }];
        if let Some((art, plates, cuts, folds)) = &back {
            sides.push(ReadySide { label: "Back (seen from the back)", rgba: art, plates, cuts, folds });
        }
        let pages = sides.len() + 1;
        let title = self.project_name();
        let profile = self.output.color.profile()?;
        let color = match &profile {
            Some(profile) => ReadyColor::Cmyk { profile },
            None => ReadyColor::Rgb,
        };
        print_ready_pdf(min, max, frame, &sides, &title, &self.finish_notes_ascii(), &color).and_then(|bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))?;
        Ok(pages)
    }

    /// 生成AI用の画像の設定（保存と、生成した絵を面へ貼る操作は、欄の下のボタン）。
    fn view_settings(&mut self, ui: &mut egui::Ui) {
        settings_section(ui, |ui| {
            form_row(ui, t!("Size"), |ui| {
                let label = |i: usize| format!("{} x {}", super::viewgen::VIEW_SIZES[i][0], super::viewgen::VIEW_SIZES[i][1]);
                egui::ComboBox::from_id_salt("view-size").width(ui.available_width()).selected_text(label(self.output.view_size)).show_ui(ui, |ui| {
                    for i in 0..super::viewgen::VIEW_SIZES.len() {
                        ui.selectable_value(&mut self.output.view_size, i, label(i));
                    }
                });
            });
        });
        info(ui, t!("Then generate with ComfyUI (ControlNet), Firefly (composition reference) or another tool, at the same width-to-height ratio, and put the result back on the faces you can see. The camera is read from view.json in the same folder as the image (or the images saved last)."));
        ui.checkbox(&mut self.output.even_faces, t!("Even out the brightness of the faces"));
        details(ui, "view", |ui| {
            ui.label(t!("It goes onto the front of the sheet as dieline artwork (Ctrl+Z to undo). Faces that cannot be seen in the image stay as they are."));
        });
    }

    /// 生成AI用の画像を、選んだフォルダの中に、新しいフォルダを作って書く。
    pub(super) fn export_view(&mut self) {
        let project = self.file.path.as_deref().and_then(Path::file_stem).map_or_else(|| t!("PAKENOBA").to_owned(), |s| s.to_string_lossy().into_owned());
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let dir = match self.answer_export.take() {
            Some(answer) => answer,
            None => {
                let mut dialog = rfd::FileDialog::new().set_title(t!("Choose a folder for the images for generative AI"));
                if let Some(dir) = self.file.path.as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(dir);
                }
                let Some(folder) = dialog.pick_folder() else { return };
                folder.join(format!("{project}_view_{stamp}"))
            }
        };
        let spec = self.view_spec(super::viewgen::VIEW_SIZES[self.output.view_size]);
        match self.write_view(&dir, &spec) {
            Ok(files) => {
                self.last_view = Some((dir.clone(), spec));
                self.say(t!("Saved {} files in {}.", files.len(), dir.display()));
            }
            Err(e) => self.say(t!("Could not save the images for generative AI: {e}")),
        }
    }

    /// 生成した絵を選んでもらい、面へ貼る。カメラは、絵の隣の view.json か、最後に書き出したもの。
    pub(super) fn import_view_image(&mut self) {
        let image = match self.answer_replace.take() {
            Some(answer) => answer,
            None => {
                let mut dialog = rfd::FileDialog::new().set_title(t!("Choose the generated image")).add_filter(t!("Images"), &["png", "jpg", "jpeg", "psd"]);
                if let Some((dir, _)) = &self.last_view {
                    dialog = dialog.set_directory(dir);
                }
                let Some(path) = dialog.pick_file() else { return };
                path
            }
        };
        let spec = match super::viewgen::find_view_json(&image) {
            Some(json) => match std::fs::read_to_string(&json).map_err(|e| e.to_string()).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).map_err(|e| e.to_string())).and_then(|v| super::viewgen::ViewSpec::from_json(&v)) {
                Ok(spec) => spec,
                Err(e) => return self.say(t!("Could not read {}: {e}", json.display())),
            },
            None => match &self.last_view {
                Some((_, spec)) => spec.clone(),
                None => return self.say(t!("No view.json was found beside the image. Save the images for generative AI first, and keep view.json in the same folder as the generated image.")),
            },
        };
        let even = self.output.even_faces;
        match self.apply_view_image(&image, &spec, even) {
            Ok(faces) => self.say(t!("Put the image on {faces} face(s). Press Ctrl+Z to undo.")),
            Err(e) => self.say(e),
        }
    }

    /// 入稿用の PDF の絵の色。RGB のまま、内蔵のコート紙の CMYK、または ICC のファイル。
    fn ready_color_choice(&mut self, ui: &mut egui::Ui) {
        let mut pick_file = false;
        form_row(ui, t!("Color mode"), |ui| {
            egui::ComboBox::from_id_salt("ready-color").width(ui.available_width()).selected_text(self.output.color.label()).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.output.color, ReadyColorChoice::Rgb, ReadyColorChoice::Rgb.label());
                ui.selectable_value(&mut self.output.color, ReadyColorChoice::Fogra39, ReadyColorChoice::Fogra39.label());
                if let Some(path) = self.settings.cmyk_icc.clone() {
                    let choice = ReadyColorChoice::Icc(path);
                    let label = choice.label();
                    ui.selectable_value(&mut self.output.color, choice, label);
                }
                if ui.button(t!("Choose an ICC profile…")).clicked() {
                    pick_file = true;
                    ui.close();
                }
            });
        });
        if pick_file && let Some(path) = rfd::FileDialog::new().set_title(t!("Choose a CMYK ICC profile")).add_filter("ICC", &["icc", "icm"]).pick_file() {
            let choice = ReadyColorChoice::Icc(path.clone());
            match choice.profile() {
                Ok(_) => {
                    self.output.color = choice;
                    self.settings.cmyk_icc = Some(path);
                    if let Err(e) = self.settings.save() {
                        self.say(e);
                    }
                }
                Err(e) => self.say(e),
            }
        }
    }

    /// 入稿用の PDF の色の、くわしい説明。
    fn ready_color_details(&self, ui: &mut egui::Ui) {
        if self.output.color != ReadyColorChoice::Rgb {
            ui.label(t!("The artwork is converted from sRGB with relative colorimetric intent and black point compensation, and the profile is embedded as the output intent. Ask your print shop which profile to use (in Japan, often Japan Color 2001 Coated). Black text becomes four-color black."));
        }
    }

    /// 塗り足しと書き出しの細かさの行（型紙の PSD と入稿用の PDF で共通）。
    fn resolution_rows(&mut self, ui: &mut egui::Ui) {
        form_row(ui, t!("Bleed"), |ui| {
            ui.add(egui::DragValue::new(&mut self.output.bleed).range(0.0..=5.0).speed(0.1).max_decimals(1).suffix(" mm"));
        });
        let label = |dpi: u32| if dpi <= 100 { t!("Same as the screen (about 100 dpi)").to_owned() } else { format!("{dpi} dpi") };
        form_row(ui, t!("Resolution"), |ui| {
            egui::ComboBox::from_id_salt("export-dpi").width(ui.available_width()).selected_text(label(self.output.dpi)).show_ui(ui, |ui| {
                for dpi in super::export::EXPORT_DPI {
                    ui.selectable_value(&mut self.output.dpi, dpi, label(dpi));
                }
            });
        });
    }

    /// 書き出す絵の画素の数と、細かさの足りない画像の注意。
    fn resolution_info(&self, ui: &mut egui::Ui) {
        let frame = self.export_frame();
        info(ui, &t!("{} x {} pixels. Text is drawn again at this resolution.", frame.w, frame.h));
        let coarse = self.coarse_images();
        if !coarse.is_empty() {
            let list: Vec<String> = coarse.iter().map(|(name, dpi)| format!("{name} ({dpi} dpi)")).collect();
            warn(ui, &t!("These images are coarse at actual size: {}", list.join(", ")));
        }
    }

    /// 右（出力）: 選んだ出力の設定。どの出力も同じ骨組み:
    /// 見出し（名前と 1 行の説明）、設定、仕上がりの大きさ、注意、くわしく（たたんだ説明）、いちばん下に保存のボタン。
    pub(super) fn output_settings(&mut self, ui: &mut egui::Ui) {
        egui::Panel::right("output-settings").resizable(false).exact_size(320.0).frame(super::theme::side_frame()).show(ui, |ui| {
            let kind = self.output_kind;
            let (title, about) = OUTPUT_NAMES[kind];
            // いちばん下: 保存のボタンと、注意書き。残りの高さを、上の中身に使う。
            let footer = egui::Frame::new().fill(super::theme::PANEL).corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 }).inner_margin(egui::Margin { left: 10, right: 10, top: 10, bottom: 10 });
            egui::Panel::bottom("output-actions").frame(footer).show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Center), |ui| {
                    self.output_actions(ui, kind);
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(t!("This output is for checking the design. It is not production data and does not guarantee die-cutting, trimming or print positions.")).size(11.0).color(super::theme::FAINT));
                });
                let r = ui.max_rect();
                ui.painter().hline(r.x_range(), r.top() - 10.0, egui::Stroke::new(1.0, super::theme::DIVIDER));
            });
            let body = egui::Frame::new().fill(super::theme::PANEL).corner_radius(egui::CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 });
            egui::CentralPanel::default().frame(body).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    super::theme::panel_body().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(pakenoba_i18n::tr(title)).size(15.0).color(super::theme::TEXT));
                        if !about.is_empty() {
                            ui.label(egui::RichText::new(pakenoba_i18n::tr(about)).size(11.5).color(super::theme::MUTED));
                        }
                        ui.add_space(6.0);
                        self.output_body(ui, kind);
                    });
                });
            });
        });
    }

    /// 出力ごとの、設定と説明（欄の上の部分）。
    fn output_body(&mut self, ui: &mut egui::Ui, kind: usize) {
        match kind {
            0 => {
                ui.label(t!("Saves the cut lines, fold lines, glue flaps and placed artwork as a PSD with separate layers."));
                settings_section(ui, |ui| {
                    form_row(ui, t!("Layout"), |ui| {
                        super::kit::segmented(ui, &mut self.output.assembled, &[(false, t!("Flat"), t!("The dieline as it is printed")), (true, t!("Assembled"), t!("The outside faces laid out as they face on the box (front in the middle, top above), so nothing comes out upside down"))]);
                    });
                    self.variant_output_row(ui);
                    self.resolution_rows(ui);
                });
                self.resolution_info(ui);
                if self.has_back_decals() {
                    info(ui, t!("There is artwork on the back of the sheet too, so the back dieline is saved in the same place with \"_back\" added to the name. The back dieline is seen from the back (flipped left to right)."));
                }
                details(ui, "psd", |ui| {
                    ui.label(t!("Artwork that crosses a cut line continues past it in the plane of its panel. Where nothing reaches, the edge colour is stretched. Finish plates get no bleed."));
                    ui.label(t!("Each PSD has a selection channel for each face: Ctrl+click a channel in Photoshop to select that face (for Generative Fill, for example). The assembled view lays the outside faces out as they face on the box (front in the middle, top above), so nothing comes out upside down; drop it back on the window to put each face back on the dieline."));
                    ui.label(t!("After painting on it in Photoshop or another app, drop the PSD on the window (or choose File > Import dieline artwork (PSD)…). It comes back as the dieline artwork in the Layers panel."));
                });
            }
            1 | SHELF_OUTPUT => {
                if kind == SHELF_OUTPUT {
                    ui.label(t!("Saves a 16:9 image (PNG) of the box in a scene: on a store shelf with copies beside and behind it, or on a table, with 3D objects such as the product itself. The scene faces the front of the box; set the angle and size on the box in the middle."));
                } else {
                    ui.label(t!("Saves the box as you see it now as a 16:9 image (PNG). Set the angle and size by dragging and scrolling on the box in the middle."));
                }
                settings_section(ui, |ui| {
                    form_row(ui, t!("Size"), |ui| {
                        egui::ComboBox::from_id_salt("shot-size").width(ui.available_width()).selected_text(pakenoba_i18n::tr(SHOT_SIZES[self.output.shot_size].0)).show_ui(ui, |ui| {
                            for (i, (label, _)) in SHOT_SIZES.iter().enumerate() {
                                ui.selectable_value(&mut self.output.shot_size, i, pakenoba_i18n::tr(label));
                            }
                        });
                    });
                    form_row(ui, t!("Background"), |ui| {
                        egui::ComboBox::from_id_salt("shot-bg").width(ui.available_width()).selected_text(pakenoba_i18n::tr(BACKGROUNDS[self.output.background].0)).show_ui(ui, |ui| {
                            for (i, (label, _)) in BACKGROUNDS.iter().enumerate() {
                                ui.selectable_value(&mut self.output.background, i, pakenoba_i18n::tr(label));
                            }
                        });
                    });
                });
                if kind == SHELF_OUTPUT {
                    settings_section(ui, |ui| self.scene_settings(ui));
                    info(ui, t!("The preview shows the picture as it will be saved; turn the box to change the angle. The scene is saved with the project."));
                } else {
                    info(ui, t!("The frame in the middle shows what goes into the image."));
                }
            }
            2 => {
                ui.label(t!("Saves the closed box opening as a video you can put on a slide. It starts from the current angle. The size is set so the fully open box fits."));
                settings_section(ui, |ui| {
                    form_row(ui, t!("Format"), |ui| {
                        if super::mp4::available() {
                            ui.radio_value(&mut self.output.movie_format, MovieFormat::Mp4, t!("MP4")).on_hover_text(t!("H.264 video at 30 frames per second. Smooth colors and a small file; plays in PowerPoint, Keynote, browsers and social media"));
                        }
                        ui.radio_value(&mut self.output.movie_format, MovieFormat::Gif, t!("GIF")).on_hover_text(t!("An animation at 20 frames per second that plays anywhere, even where video does not. Up to 256 colors, so gradients can band"));
                    });
                    form_row(ui, t!("Size"), |ui| {
                        egui::ComboBox::from_id_salt("movie-size").width(ui.available_width()).selected_text(pakenoba_i18n::tr(MOVIE_SIZES[self.output.movie_size].0)).show_ui(ui, |ui| {
                            for (i, (label, _)) in MOVIE_SIZES.iter().enumerate() {
                                ui.selectable_value(&mut self.output.movie_size, i, pakenoba_i18n::tr(label));
                            }
                        });
                    });
                    form_row(ui, t!("Length"), |ui| {
                        ui.add(egui::DragValue::new(&mut self.output.movie_seconds).range(1.5..=10.0).speed(0.1).max_decimals(1).suffix(t!(" s")));
                    });
                    form_row(ui, t!("Background"), |ui| {
                        egui::ComboBox::from_id_salt("movie-bg").width(ui.available_width()).selected_text(pakenoba_i18n::tr(BACKGROUNDS[self.output.background.min(1)].0)).show_ui(ui, |ui| {
                            for (i, (label, _)) in BACKGROUNDS.iter().take(2).enumerate() {
                                ui.selectable_value(&mut self.output.background, i, pakenoba_i18n::tr(label));
                            }
                        });
                    });
                    form_row(ui, "", |ui| {
                        ui.checkbox(&mut self.output.movie_turn, t!("Turn slightly while opening"));
                    });
                    form_row(ui, "", |ui| {
                        ui.add_enabled(!self.scene.is_empty(), egui::Checkbox::new(&mut self.output.movie_scene, t!("In the scene"))).on_hover_text(t!("Uses the scene set in Scene picture (shelf or table, and 3D objects). The box in the middle opens"));
                    });
                });
                if !self.template.can_open_at(0) {
                    warn(ui, t!("This box type has no opening motion."));
                }
                // 動きのプリセット（どの案件でも使える）。
                super::kit::section(ui, "output-motion", t!("Motion preset"), false, false, |ui| {
                    let mut chosen = None;
                    egui::ComboBox::from_id_salt("motion-preset").width(ui.available_width()).selected_text(t!("Choose…")).show_ui(ui, |ui| {
                        if self.settings.motions.is_empty() {
                            ui.weak(t!("No presets yet"));
                        }
                        for (i, m) in self.settings.motions.iter().enumerate() {
                            if ui.selectable_label(false, &m.name).clicked() {
                                chosen = Some(i);
                            }
                        }
                    });
                    if let Some(i) = chosen {
                        self.use_motion(i);
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.motion_name).hint_text(t!("Preset name")).desired_width(120.0));
                        if ui.add_enabled(!self.motion_name.trim().is_empty(), egui::Button::new(t!("Save motion"))).on_hover_text(t!("Saves the length, turning, size, background and the current viewing angle")).clicked() {
                            let name = std::mem::take(&mut self.motion_name);
                            self.save_motion(&name);
                        }
                        let named = self.settings.motions.iter().position(|m| m.name == self.motion_name.trim());
                        if ui.add_enabled(named.is_some(), egui::Button::new(t!("Delete"))).on_hover_text(t!("Deletes the preset with this name")).clicked()
                            && let Some(i) = named
                        {
                            self.settings.motions.remove(i);
                            if let Err(e) = self.settings.save() {
                                self.say(e);
                            }
                        }
                    });
                });
                details(ui, "movie", |ui| {
                    ui.label(t!("Saving as MP4 is not available yet."));
                });
            }
            4 => {
                ui.label(t!("Makes a full-size PDF of the dieline split across sheets of paper. Join them along the overlaps, stick them on card stock and assemble."));
                settings_section(ui, |ui| {
                    form_row(ui, t!("Paper"), |ui| {
                        super::kit::segmented(ui, &mut self.output.print.paper, &[(Paper::A4, "A4", ""), (Paper::A3, "A3", "")]);
                    });
                    form_row(ui, t!("Overlap"), |ui| {
                        ui.add(egui::DragValue::new(&mut self.output.print.overlap).range(0.0..=30.0).speed(0.5).max_decimals(0).suffix(" mm"));
                    });
                    form_row(ui, t!("Paper margin"), |ui| {
                        ui.add(egui::DragValue::new(&mut self.output.print.margin).range(3.0..=25.0).speed(0.5).max_decimals(0).suffix(" mm"));
                    });
                });
                let size = [self.template.max[0] - self.template.min[0], self.template.max[1] - self.template.min[1]];
                let tiling = tile(size, &self.output.print);
                let used = self.used_tiles(size, &tiling);
                self.print_preview(ui, size, &tiling, &used);
                info(ui, &t!("{} {} sheets of {} ({} across x {} down; sheets the dieline does not touch are skipped)", self.output.print.paper.name(), if tiling.landscape() { t!("landscape") } else { t!("portrait") }, used.len(), tiling.columns, tiling.rows));
                warn(ui, t!("When printing, do not scale; print at \"Actual size\" (100%). Measure the 100 mm scale on the first sheet with a ruler to check."));
            }
            super::peek::PEEK_OUTPUT => self.peek_settings(ui),
            VIEW_OUTPUT => {
                ui.label(t!("Saves the box as you see it now as images to hand to generative AI: a shaded reference, line art, depth, normals, a mask and one colour per face, plus view.json (the camera). Turn the box in the middle to choose the angle."));
                self.view_settings(ui);
            }
            MODEL_OUTPUT => {
                ui.label(t!("Saves the box as a 3D model, folded and opened as it is now on screen, with the artwork on the outside and inside."));
                settings_section(ui, |ui| {
                    form_row(ui, t!("Artwork detail"), |ui| {
                        let details = super::model3d::MODEL_DETAILS;
                        egui::ComboBox::from_id_salt("model-detail").width(ui.available_width()).selected_text(pakenoba_i18n::tr(details[self.output.model_detail.min(details.len() - 1)].0)).show_ui(ui, |ui| {
                            for (i, (label, _)) in details.iter().enumerate() {
                                ui.selectable_value(&mut self.output.model_detail, i, pakenoba_i18n::tr(label));
                            }
                        });
                    });
                });
                // 絵の大きさの目安（長いほうは上限まで）。
                let tpl = &self.template;
                let long = (tpl.max[0] - tpl.min[0]).max(tpl.max[1] - tpl.min[1]);
                let dpi = super::model3d::MODEL_DETAILS[self.output.model_detail.min(3)].1;
                let px = ((long * dpi / 25.4).ceil() as usize).min(super::model3d::MODEL_LONG);
                info(ui, &t!("The outside and inside artwork are each about {px} pixels on the long side. Higher is sharper in close-ups and renders, but the file is bigger.", px = px));
                details(ui, "model", |ui| {
                    ui.label(t!("Lengths are in meters. Foil, embossing and varnish are baked into the artwork as colors; their shine is not included."));
                    ui.label(t!("To look at it on Windows, use Blender, or open it in a browser viewer such as Babylon.js Sandbox."));
                });
            }
            COMPARE_OUTPUT => {
                ui.label(t!("Puts every variant in one picture, drawn the same way, with its name, so the differences are easy to see."));
                settings_section(ui, |ui| {
                    form_row(ui, t!("Draw as"), |ui| {
                        super::kit::segmented(ui, &mut self.output.compare_3d, &[(true, t!("Box"), t!("The box from the current viewing angle")), (false, t!("Dieline"), t!("The outside of the dieline, flat"))]);
                    });
                    form_row(ui, t!("Width"), |ui| {
                        super::kit::segmented(ui, &mut self.output.shot_size, &[(0, "1920 px", ""), (1, "3840 px", "")]);
                    });
                    ui.add_enabled_ui(!self.output.compare_3d, |ui| {
                        form_row(ui, t!("Differences"), |ui| {
                            ui.checkbox(&mut self.output.compare_marks, t!("Red frames on what differs")).on_hover_text(t!("Layers shown, hidden or replaced only in that variant"));
                        });
                    });
                    form_row(ui, t!("Color vision"), |ui| {
                        egui::ComboBox::from_id_salt("compare-vision").selected_text(self.output.compare_vision.short()).show_ui(ui, |ui| {
                            for v in crate::vision::Vision::ALL {
                                ui.selectable_value(&mut self.output.compare_vision, v, v.name());
                            }
                        });
                    });
                });
                self.compare_info(ui);
            }
            VISION_OUTPUT => {
                ui.label(t!("Shows the box as it is and as people with P, D and T type color vision and in grayscale see it, side by side, and checks text contrast and how far apart the variants' colors stay."));
                settings_section(ui, |ui| {
                    form_row(ui, t!("Draw as"), |ui| {
                        super::kit::segmented(ui, &mut self.output.compare_3d, &[(true, t!("Box"), t!("The box from the current viewing angle")), (false, t!("Dieline"), t!("The outside of the dieline, flat"))]);
                    });
                    form_row(ui, t!("Width"), |ui| {
                        super::kit::segmented(ui, &mut self.output.shot_size, &[(0, "1920 px", ""), (1, "3840 px", "")]);
                    });
                });
                ui.add_space(6.0);
                self.color_findings_ui(ui);
            }
            PROOF_OUTPUT => {
                ui.label(t!("Makes one landscape page per variant: the dieline with what differs marked in red, the product information, the list of changes and boxes to sign. Print it, or send it for checking."));
                settings_section(ui, |ui| {
                    form_row(ui, t!("Paper"), |ui| {
                        super::kit::segmented(ui, &mut self.output.proof_paper, &[(Paper::A4, "A4", ""), (Paper::A3, "A3", "")]);
                    });
                });
                self.compare_info(ui);
            }
            READY_OUTPUT => {
                ui.label(t!("Makes a PDF to hand to a print shop: one full-size page per side, with the cut and fold lines and each finish as its own spot color plate."));
                settings_section(ui, |ui| {
                    self.variant_output_row(ui);
                    self.resolution_rows(ui);
                    self.ready_color_choice(ui);
                });
                let plates = self.plate_names();
                if plates.is_empty() {
                    info(ui, t!("There are no finishes (foil, embossing, spot UV, white ink) yet. Add them from the star button in the Layers panel."));
                } else {
                    info(ui, &t!("Plates: {}", plates.join(", ")));
                }
                self.resolution_info(ui);
                details(ui, "ready", |ui| {
                    ui.label(t!("Cut lines are the spot color \"Die Cut\" and fold lines \"Crease\". Every plate is set to overprint. The last page lists the finishes, heights and edges."));
                    ui.label(t!("Artwork that crosses a cut line continues past it in the plane of its panel. Where nothing reaches, the edge colour is stretched. Finish plates get no bleed."));
                    self.ready_color_details(ui);
                });
            }
            _ => {}
        }
    }

    /// 出力ごとの、保存のボタン（欄のいちばん下）。主な 1 つを、選択の色で塗る。
    fn output_actions(&mut self, ui: &mut egui::Ui, kind: usize) {
        let ctx = ui.ctx().clone();
        match kind {
            0 => {
                if self.export_busy(ui) {
                } else if self.output.assembled {
                    if primary(ui, t!("Save the assembled view as PSD…")).clicked() {
                        self.export_atlas();
                    }
                } else if primary(ui, t!("Save the dieline as PSD…")).clicked() {
                    self.export_psd();
                }
            }
            1 | SHELF_OUTPUT => {
                if primary(ui, t!("Save image…")).clicked() {
                    self.export_image(&ctx);
                }
                if kind == SHELF_OUTPUT {
                    ui.add_space(4.0);
                    let playing = self.movie_preview.is_some();
                    if ui.add(egui::Button::new(if playing { t!("Stop preview") } else { t!("Preview") }).min_size(egui::vec2(0.0, 26.0))).on_hover_text(t!("Shows the picture on screen, the same as it will be saved. Turn the box to change the angle")).clicked() {
                        self.toggle_still_preview();
                    }
                }
            }
            2 => {
                let busy = self.movie.is_some();
                let playing = self.movie_preview.is_some();
                if ui.add_enabled(!busy && self.template.can_open_at(0), egui::Button::new(if playing { t!("Stop preview") } else { t!("Preview") }).min_size(egui::vec2(0.0, 26.0))).on_hover_text(t!("Plays the video on screen, the same as it will be saved")).clicked() {
                    self.toggle_movie_preview();
                }
                ui.add_space(4.0);
                if ui.add_enabled_ui(!busy, |ui| primary(ui, t!("Save video…"))).inner.clicked() {
                    self.stop_movie_preview();
                    self.export_movie();
                }
            }
            4 => {
                if primary(ui, t!("Save the full-size dieline as PDF…")).clicked() {
                    self.export_print();
                }
            }
            VIEW_OUTPUT => {
                if primary(ui, t!("Save the images for generative AI…")).clicked() {
                    self.export_view();
                }
                ui.add_space(8.0);
                // 生成と、生成した絵を面へ貼るのは、デザインの工程の「生成AI」パネルで。
                ui.small(egui::RichText::new(t!("Generating artwork, flat layouts and putting images back on the faces are in the Generative AI panel of Design.")).color(super::theme::FAINT));
                if ui.add(egui::Button::new(t!("Open the Generative AI panel")).min_size(egui::vec2(0.0, 26.0))).clicked() {
                    self.workspace = super::Workspace::Design;
                    self.genai_open = true;
                }
            }
            MODEL_OUTPUT => {
                if primary(ui, t!("Save as GLB…")).on_hover_text(t!("One file with the shape and artwork. Opens in Blender, browser viewers and many 3D apps")).clicked() {
                    self.export_glb();
                }
                ui.add_space(4.0);
                if ui.add(egui::Button::new(t!("Save as OBJ…")).min_size(egui::vec2(0.0, 26.0))).on_hover_text(t!("For older 3D apps. Saves the .obj, a .mtl and two PNG images; keep them together")).clicked() {
                    self.export_obj();
                }
            }
            super::peek::PEEK_OUTPUT => self.peek_actions(ui),
            COMPARE_OUTPUT => {
                if primary(ui, t!("Save image…")).clicked() {
                    self.export_compare(&ctx);
                }
            }
            VISION_OUTPUT => {
                if primary(ui, t!("Save image…")).clicked() {
                    self.export_vision(&ctx);
                }
            }
            PROOF_OUTPUT => {
                if primary(ui, t!("Save the proof sheets as PDF…")).clicked() {
                    self.export_proof();
                }
            }
            READY_OUTPUT => {
                if self.export_busy(ui) {
                } else if primary(ui, t!("Save the print-ready PDF…")).clicked() {
                    self.export_ready();
                }
            }
            _ => {}
        }
    }

    /// 並べる、校正紙の出力で、いくつ並ぶかの知らせ。
    fn compare_info(&self, ui: &mut egui::Ui) {
        let n = self.variants.list.len();
        if n == 0 {
            info(ui, t!("There are no variants, so the current design is used. Add variants from the ◇ menu at the top."));
        } else {
            info(ui, &t!("{} variant(s): {}", n, self.variants.list.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }

    /// 紙の分け方の見本。展開図の絵の上に、紙の区切り（刷れる範囲）と番号を描く。
    /// 刷る紙（展開図の紙がかかるもの）。
    fn used_tiles(&self, size: [f32; 2], tiling: &crate::print::Tiling) -> Vec<(usize, usize)> {
        let (w, art) = (self.sheet.w, &self.sheet.art);
        crate::print::used_tiles(tiling, size, self.output.print.margin, w, self.sheet.h, |x, y| art[(y * w + x) * 4 + 3])
    }

    fn print_preview(&mut self, ui: &mut egui::Ui, size: [f32; 2], tiling: &crate::print::Tiling, used: &[(usize, usize)]) {
        // 展開図の絵（出力の工程では、展開図の表示を出さないので、ここで用意する）。
        if self.front_tex.is_none() || self.front_tex_dirty {
            self.front_tex = Some(super::views::texture(ui.ctx(), "sheet-front", self.sheet.w, self.sheet.h, &self.front_rgba));
            self.front_tex_dirty = false;
        }
        let margin = self.output.print.margin;
        let usable = [tiling.page[0] - 2.0 * margin, tiling.page[1] - 2.0 * margin];
        let extent = [((tiling.columns - 1) as f32 * tiling.step[0] + usable[0]).max(size[0]), ((tiling.rows - 1) as f32 * tiling.step[1] + usable[1]).max(size[1])];
        let width = ui.available_width();
        let scale = (width / extent[0]).min(240.0 / extent[1]);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, extent[1] * scale + 4.0), egui::Sense::hover());
        let origin = rect.left_top() + egui::vec2((width - extent[0] * scale) * 0.5, 2.0);
        let painter = ui.painter_at(rect);
        // 展開図は、1 枚目の左上から置く（PDF と同じ）。
        let sheet = egui::Rect::from_min_size(origin, egui::vec2(size[0] * scale, size[1] * scale));
        if let Some(texture) = &self.front_tex {
            painter.image(texture.id(), sheet, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        for (number, &(row, column)) in used.iter().enumerate() {
            let min = origin + egui::vec2(column as f32 * tiling.step[0], row as f32 * tiling.step[1]) * scale;
            let page = egui::Rect::from_min_size(min, egui::vec2(usable[0], usable[1]) * scale);
            painter.rect_stroke(page, 0.0, egui::Stroke::new(1.0, super::TEAL), egui::StrokeKind::Inside);
            painter.text(page.left_top() + egui::vec2(3.0, 2.0), egui::Align2::LEFT_TOP, format!("{}", number + 1), egui::FontId::proportional(11.0), super::TEAL);
        }
    }

    /// 出力の工程で、16:9 の画像を選んでいるとき、立体の表示の上に、画像に入る範囲の枠を描く。
    pub(super) fn shot_frame(&self, ui: &egui::Ui, rect: egui::Rect) {
        let target = match self.output_kind {
            1 => 16.0 / 9.0,
            VIEW_OUTPUT => {
                let [w, h] = super::viewgen::VIEW_SIZES[self.output.view_size];
                w as f32 / h as f32
            }
            _ => return,
        };
        let aspect = rect.width() / rect.height();
        let frame = if aspect > target { egui::Rect::from_center_size(rect.center(), egui::vec2(rect.height() * target, rect.height())) } else { egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), rect.width() / target)) };
        let painter = ui.painter().with_clip_rect(rect);
        let shade = egui::Color32::from_black_alpha(110);
        for part in [egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, frame.min.y)), egui::Rect::from_min_max(egui::pos2(rect.min.x, frame.max.y), rect.max), egui::Rect::from_min_max(egui::pos2(rect.min.x, frame.min.y), egui::pos2(frame.min.x, frame.max.y)), egui::Rect::from_min_max(egui::pos2(frame.max.x, frame.min.y), egui::pos2(rect.max.x, frame.max.y))] {
            painter.rect_filled(part, 0.0, shade);
        }
        painter.rect_stroke(frame, 0.0, egui::Stroke::new(1.0, egui::Color32::from_white_alpha(140)), egui::StrokeKind::Inside);
    }
}


/// 出力の一覧と見出しに出す、短い名前と、形式の 1 行（`OUTPUTS` と同じ並び）。
pub(super) const OUTPUT_NAMES: [(&str, &str); 12] = [
    ("Dieline", "PSD · with layers"),
    ("16:9 image", "PNG · for slides"),
    ("Box-opening video", "MP4 / GIF"),
    ("Scene picture", "PNG · on a shelf or table, with 3D objects"),
    ("Full-size dieline", "PDF · split into A4 or A3 sheets"),
    ("Peek-in view", "Webcam"),
    ("Print-ready PDF", "Full size · finish plates · CMYK"),
    ("Images for generative AI", "ControlNet, Firefly"),
    ("3D model", "GLB, OBJ"),
    ("Variants side by side", "PNG · all in one picture"),
    ("Proof sheets", "PDF · for checking and sign-off"),
    ("Color vision", "PNG · P, D, T types and grayscale"),
];

/// 左の一覧の、まとまりと、そこに入る出力の番号。
pub(super) const OUTPUT_GROUPS: [(&str, &[usize]); 4] = [
    ("Show", &[1, 2, 3, super::peek::PEEK_OUTPUT]),
    ("Check", &[COMPARE_OUTPUT, PROOF_OUTPUT, VISION_OUTPUT]),
    ("Make and hand to print", &[0, 4, READY_OUTPUT]),
    ("To other apps", &[VIEW_OUTPUT, MODEL_OUTPUT]),
];

/// 「設定」のまとまり（ラベルと入力の 2 列）。
pub(super) fn settings_section(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    super::kit::section(ui, "output-settings", t!("Settings"), true, false, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        add(ui);
    });
}

/// 設定の 1 行（左にラベル、右に入力。幅をそろえる）。
pub(super) fn form_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(84.0, super::kit::CONTROL), egui::Sense::hover());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(12.0), super::theme::MUTED);
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width());
            add(ui);
        });
    });
}

/// 薄い字の、1 段落の補足。
pub(super) fn info(ui: &mut egui::Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(egui::RichText::new(text).size(11.5).color(super::theme::MUTED));
}

/// 注意（左に橙の線の、帯）。
fn warn(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    let frame = egui::Frame::new().fill(egui::Color32::from_rgb(0x3a, 0x33, 0x26)).inner_margin(egui::Margin { left: 10, right: 8, top: 6, bottom: 6 });
    let response = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(egui::RichText::new(text).size(11.5).color(egui::Color32::from_rgb(0xe8, 0xc9, 0x8a)));
    });
    let r = response.response.rect;
    ui.painter().rect_filled(egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 3.0, r.bottom())), 0.0, super::theme::WARN);
}

/// たたんだ、くわしい説明。
fn details(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    super::kit::section(ui, &format!("output-details-{id}"), t!("Details"), false, false, |ui| {
        ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
        ui.visuals_mut().override_text_color = Some(super::theme::MUTED);
        ui.spacing_mut().item_spacing.y = 6.0;
        add(ui);
    });
}

/// 主な操作のボタン（幅いっぱい、選択の色で塗る）。
pub(super) fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let button = egui::Button::new(egui::RichText::new(text).size(13.0).color(egui::Color32::WHITE)).fill(super::theme::ACCENT).corner_radius(5.0).min_size(egui::vec2(ui.available_width(), 30.0));
    ui.add(button)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pakenoba_core::template::P2;

    #[test]
    fn 塗り足しは_切り線の外を_柄か端の色で埋める() {
        let mut app = App::new(&super::super::Initial::default());
        let (_, text) = super::super::samples::SAMPLES[3];
        let opened = pakenoba_core::project::Project::from_text(text).unwrap();
        assert!(app.apply_project(opened.project).is_empty());
        app.output.dpi = 100;
        app.output.bleed = 3.0;
        let out = app.out_sheet();
        let zone = out.zone.as_ref().unwrap();
        assert!(!zone.map.is_empty());
        let art = app.ready_art(&out, false);
        let frame = out.sheet.frame;
        // 余白のぶん、画像が大きい。
        assert_eq!(frame.w, crate::art::Frame::of(&app.template, crate::art::PX_PER_MM, 3.0).w);
        // 塗り足しの画素は、どれも紙の外。黒の見本は全面に柄があるので、ほとんどが塗られる。
        assert!(zone.map.keys().all(|&p| out.sheet.art[p as usize * 4 + 3] == 0));
        let alpha_at = |p: P2| {
            let [x, y] = frame.to_px(p);
            art[(y as usize * frame.w + x as usize) * 4 + 3]
        };
        let (min, max) = (app.template.min, app.template.max);
        // 右端の側面（黒）の切り線の外 1.5 mm は、黒が続く。
        assert_eq!(alpha_at([max[0] + 1.5, (min[1] + max[1]) * 0.5 + 20.0]), 255);
        // 柄のない底（白）の横の塗り足しには、隣の側面の柄を回り込ませない。
        let top_of = |p: &&pakenoba_core::template::Panel| p.outline.iter().map(|q| q[1]).fold(f32::MIN, f32::max);
        let bottom = app.template.panels.iter().filter(|p| p.role == pakenoba_core::template::Role::Face).min_by(|a, b| top_of(a).total_cmp(&top_of(b))).unwrap();
        let (lo, hi) = bottom.outline.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), q| ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])]));
        assert_eq!(alpha_at([lo[0] - 1.5, (lo[1] + hi[1]) * 0.5]), 0);
        assert_eq!(alpha_at([hi[0] + 1.5, (lo[1] + hi[1]) * 0.5]), 0);
        // 塗り足しの外（紙から 3 mm より遠い所）は塗らない。
        let far = (0..frame.w * frame.h).filter(|&p| out.sheet.art[p * 4 + 3] == 0 && !zone.map.contains_key(&(p as u32)) && art[p * 4 + 3] > 0).count();
        assert!(far < zone.map.len() / 50, "{far}");
    }

    #[test]
    fn 隣り合う面の図形のあいだに_明るい線が出ない() {
        let mut app = App::new(&super::super::Initial::default());
        let (_, text) = super::super::samples::SAMPLES[3];
        let opened = pakenoba_core::project::Project::from_text(text).unwrap();
        assert!(app.apply_project(opened.project).is_empty());
        for dpi in [100, 350] {
            app.output.dpi = dpi;
            app.output.bleed = 0.0;
            let out = app.out_sheet();
            let art = app.ready_art(&out, false);
            let frame = out.sheet.frame;
            // 黒の見本の側面の帯（4 面が横に並ぶ）。中ほどの行は、紙のある所がすべて黒で、透けた画素がない。
            let (_, folds) = sheet_lines(&app.template);
            let mut checked = 0;
            let alpha = |p: P2| {
                let [px, py] = frame.to_px(p);
                art[(py as usize * frame.w + px as usize) * 4 + 3]
            };
            for (a, b) in folds.iter().filter(|(a, b)| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() > 30.0) {
                let y = (a[1] + b[1]) * 0.5;
                // 両側とも黒い面の折り線だけを見る（片側が白い底のものは除く）。
                if alpha([a[0] - 0.6, y]) < 255 || alpha([a[0] + 0.6, y]) < 255 {
                    continue;
                }
                for dx in [-0.3f32, -0.15, -0.05, 0.0, 0.05, 0.15, 0.3] {
                    assert_eq!(alpha([a[0] + dx, y]), 255, "{dpi} dpi, 折り線 x = {} の近く ({dx} mm) が透けている", a[0]);
                    checked += 1;
                }
            }
            assert!(checked >= 14, "{checked}");
        }
    }

    #[test]
    fn 入稿用の_pdf_には_見本の加工がすべて特色で入る() {
        let mut app = App::new(&super::super::Initial::default());
        let (_, text) = super::super::samples::SAMPLES[3];
        let opened = pakenoba_core::project::Project::from_text(text).unwrap();
        assert!(app.apply_project(opened.project).is_empty());
        let dir = std::env::temp_dir().join(format!("pakenoba-ready-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ready.pdf");
        app.output.dpi = 100;
        let pages = app.ready_file(&path).unwrap();
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        for name in app.plate_names() {
            let name = name.replace(' ', "#20");
            assert!(text.contains(&format!("/Separation /{name}")), "{name}");
        }
        assert!(pages >= 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn 動画は_閉じたまま始まり_開けたまま終わる() {
        let total = 60;
        assert_eq!(movie_pose(0, total, false), (0.0, 0.0));
        assert_eq!(movie_pose(5, total, false).0, 0.0, "はじめの 1 割は閉じたまま");
        assert_eq!(movie_pose(total - 1, total, false).0, 1.0);
        assert_eq!(movie_pose(45, total, false).0, 1.0, "後ろは開けたまま");
        let opens: Vec<f32> = (0..total).map(|f| movie_pose(f, total, true).0).collect();
        assert!(opens.windows(2).all(|w| w[1] >= w[0]), "閉じる向きに戻らない");
        let (_, first) = movie_pose(0, total, true);
        let (_, last) = movie_pose(total - 1, total, true);
        assert!((last - first - 30f32.to_radians()).abs() < 1e-4, "30 度回り込む");
    }

    #[test]
    fn 名前に拡張子を足す() {
        assert_eq!(with_extension(PathBuf::from("a/箱"), "png"), PathBuf::from("a/箱.png"));
        assert_eq!(with_extension(PathBuf::from("a/箱.PNG"), "png"), PathBuf::from("a/箱.PNG"));
    }
}
