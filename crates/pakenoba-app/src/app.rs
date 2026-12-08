//! ウィンドウ（egui / eframe）。
//!
//! 画面の並びは `docs/ui-design.md` の案 C。上のタブで工程（型、デザイン、出力）を切り替え、
//! 左に「選ぶもの・道具」、右に「選んだものの設定」、下に「動き」を置く。
//! このファイルは、状態と、工程をまたぐ処理。画面の部品は `panels`、中央の表示は `views`。

mod assets;
mod atlas;
mod base;
mod edit;
mod export;
mod file;
mod finishes;
mod history;
mod icons;
mod kit;
mod library;
mod lighting;
mod outputs;
mod panels;
mod samples;
mod recovery;
mod select;
mod sharp;
mod variants;
mod info;
mod infocheck;
mod clip;
mod colorcheck;
mod aigen;
mod imagegen;
mod steps;
mod dock;
mod series;
mod compare;
pub(crate) mod settings;
mod typing;
mod shapes;
mod my_shapes;
mod dieline;
mod dieline_pdf;
mod ecma;
mod ecma_gallery;
mod local_ai;
pub(crate) mod adjust;
mod vectorize;
mod model3d;
mod mp4;
mod objects;
mod scene;
mod scene_ui;
mod menus;
mod peek;
mod splash;
mod tabs;
mod home;
mod transform;
pub(crate) mod visible;
mod views;
mod layers;
mod theme;
mod commands;
mod commands_doc;
pub(crate) mod mcp;
mod bridge;
mod usage;
pub(crate) mod updates;
mod agent;
mod dialog;
mod versions;
mod viewgen;
mod pack;
mod oplog;

use pakenoba_i18n::t;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use eframe::egui;
use eframe::egui_wgpu;

use pakenoba_core::check::check;
use pakenoba_core::project;
use pakenoba_core::surface::{Decal, Surface};
use pakenoba_core::template::{P2, Template, TuckFlaps};

use crate::art::{SheetArt, compose, compose_back, compose_split, make_sheet_art};
use crate::gpu::BoxRenderer;
use crate::paint::{Canvas, Marks, Picture, Placed, paint};

/// 起動時の状態。画面を撮って確かめるときに、コマンドラインから指定できる。
#[derive(Clone)]
pub struct Initial {
    pub fold: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub thickness: f32,
    pub guides: bool,
    /// 起動時に読み込む PSD。
    pub psd: Option<PathBuf>,
    /// 箱の型。0 は差し込み箱、2 はゲーブル型、100 はピロー型、それ以外の 3 以上は正多角柱の角の数。
    pub sides: usize,
    /// ECMA の型の番号（指定すれば、型を ECMA にする）。
    pub ecma: Option<u32>,
    /// 起動時に開くワークスペース（0: 型、1: デザイン、2: 出力）。
    pub workspace: usize,
    /// お客さんが開けた度合い（0 が閉じた状態、1 が開いた状態）。
    pub open: f32,
    /// 底の開き具合（0 が閉じた状態、1 が開けきった状態）。
    pub open_bottom: f32,
    /// 手提げ型とピロー型のふくらみ（度）。指定がなければ、型ごとの初期値を使う。
    pub bulge: Option<f32>,
    /// 幅（ピロー型では横の長さ）と高さ（mm）。指定がなければ、型ごとの初期値を使う。
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// 起動時に柄として置く画像（PNG）。
    pub png: Option<PathBuf>,
    /// 起動時に置くロゴと帯の場所。「パネルの番号、横の位置、縦の位置、回転（度）」。
    pub logo: Option<[f32; 4]>,
    pub band: Option<[f32; 4]>,
    /// 起動時に選んでおく柄の番号。
    pub select: Option<usize>,
    /// デザインの工程で出しておく表示（立体、表、裏）。
    pub views: Option<[bool; 3]>,
    /// 起動時に、紙の裏へ移しておく柄の番号。
    pub back: Vec<usize>,
    /// 起動時に素材の欄を開いておく。真なら道具の帯の箱側、偽なら道具の帯の外側。
    pub assets: Option<bool>,
    /// 開発用の情報（パネルの数、描画の方式など）を、下の帯に出す。
    pub debug: bool,
    /// 起動時に開く案件のファイル（`.pknb`）。いくつもあれば、2 つ目からは新しいタブで開く。
    pub project: Vec<PathBuf>,
    /// 画面を撮って確かめるとき用。ファイルを選ぶダイアログを出さずに、この場所を答えにする（開く、保存する）。
    pub answer_open: Option<PathBuf>,
    pub answer_save: Option<PathBuf>,
    /// 同じく、差し替える画像を選ぶダイアログの答え。
    pub answer_replace: Option<PathBuf>,
    /// 同じく、型紙の PSD の保存先を選ぶダイアログの答え。
    pub answer_export: Option<PathBuf>,
    /// 落ちたときの控えを置くフォルダ。指定がなければ、使う人のデータのフォルダの中。
    pub recovery_dir: Option<PathBuf>,
    /// 控えを書く間隔（秒）。
    pub backup_seconds: f64,
    /// 画面を出さない、書き出し専用の作業用（控えを書かない、設定を読まない、言語を変えない）。
    pub quiet: bool,
    /// 設定のファイル（テスト用。指定がなければ、いつもの場所）。
    pub settings: Option<PathBuf>,
    /// 起動したときに「素材」の画面を開く。
    pub library: bool,
    /// テスト用: 素材のフォルダを選ぶダイアログの代わりの答え。
    pub answer_folder: Option<PathBuf>,
    /// のぞき込みの目の位置（mm）。カメラを使わずに確かめるとき。
    pub peek: Option<[f32; 3]>,
    /// 起動ロゴを出す。
    pub splash: bool,
    /// 起動したら、はじめの画面（ホーム）を出す。
    pub home: bool,
}

impl Default for Initial {
    fn default() -> Self {
        Initial { fold: 1.0, yaw: 0.6, pitch: 0.35, thickness: 0.5, guides: false, psd: None, sides: 0, ecma: None, workspace: 0, open: 0.0, open_bottom: 0.0, bulge: None, width: None, height: None, png: None, logo: None, band: None, select: None, views: None, back: Vec::new(), assets: None, debug: false, project: Vec::new(), answer_open: None, answer_save: None, answer_replace: None, answer_export: None, recovery_dir: None, backup_seconds: 30.0, quiet: false, settings: None, library: false, answer_folder: None, peek: None, splash: true, home: false }
    }
}

pub fn run(initial: Initial) -> eframe::Result {
    let options = eframe::NativeOptions {
        // ウィンドウとタスクバーのアイコンは、旧パケノバのアプリと同じシンボル（名称とロゴは TRADEMARKS.md）。
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]).with_min_inner_size([900.0, 600.0]).with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/pakenoba-icon-256.png")).unwrap_or_default()),
        ..Default::default()
    };
    eframe::run_native(
        t!("PAKENOBA"),
        options,
        Box::new(move |cc| {
            setup_style(&cc.egui_ctx);
            // 画面の大きさは「表示 → 画面の大きさ」で決める（Ctrl+プラスなどで勝手に変わらないように）。
            cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
            crate::effects::set_wake(&cc.egui_ctx);
            // Windows のタイトルバーも暗い色にする（アプリの中だけ暗くしても、タイトルバーは OS の色のままになる）。
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            Ok(Box::new(App::new(&initial)))
        }),
    )
}

/// 型の工程の、はじめの視点（斜め上から）。向きと、見下ろす角度。
const SHAPE_VIEW: (f32, f32) = (0.6, 0.35);

/// パケノバの色（ティール）。選択中と、いちばん主なボタンにだけ使う。
const TEAL: egui::Color32 = egui::Color32::from_rgb(8, 126, 139);

/// 文字の大きさと色。本文 13 px、補足 12 px。既定は暗いテーマ。
fn setup_style(ctx: &egui::Context) {
    use egui::{FontFamily, FontId, TextStyle};
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        for (text_style, size) in [(TextStyle::Body, 13.0), (TextStyle::Button, 13.0), (TextStyle::Small, 12.0), (TextStyle::Heading, 13.0)] {
            style.text_styles.insert(text_style, FontId::new(size, FontFamily::Proportional));
        }
        style.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
        // 色は PhotoCraft と同じ（app/theme.rs）。
        theme::apply(style);
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    });
}

/// ピロー型を表す番号。角柱の角の数（3〜12）と重ならない値にしてある。100 が持ち手つき、101 が持ち手なし。
pub const PILLOW: usize = 100;
pub const PLAIN_PILLOW: usize = 101;

/// ピロー型（持ち手のあるなしを問わない）か。
pub fn is_pillow(sides: usize) -> bool {
    sides == PILLOW || sides == PLAIN_PILLOW
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Dims {
    /// 0 は差し込み箱、1 は丸みのある手提げ型、2 はゲーブル型、100 はピロー型、それ以外の 3 以上は正多角柱の角の数。
    sides: usize,
    /// 差し込み箱と手提げ型では幅、角柱では一辺の長さ、ピロー型では横の長さ。
    w: f32,
    d: f32,
    /// 差し込み箱と角柱では高さ、手提げ型では正面と背面の長さ、ピロー型では 1 枚の面の高さ。
    h: f32,
    t: f32,
    /// 手提げ型とピロー型のふくらみ（度）。
    bulge: f32,
    /// ゲーブル型の屋根の高さ。
    roof: f32,
    /// 差し込み箱のフラップの長さ（決めていないものは寸法から自動）。
    flaps: TuckFlaps,
    /// 持ち手つきピロー型の持ち手の大きさ（決めていないものは寸法から自動）。
    handle: pakenoba_core::template::PillowSize,
    /// 読み込んだ型（`IMPORTED`）の、`dieline::register` の番号。ほかの型では 0。
    dieline: u64,
    /// ECMA の型（`ECMA`）の番号（数字 8 けた。`pakenoba_core::ecma::Code::from_u32`）。ほかの型では 0。
    ecma: u32,
}

impl Dims {
    /// その型の、はじめの寸法。差し込み箱は、旧パケノバの既定（幅 200、高さ 85、奥行き 160 の横長の箱）。
    fn for_shape(sides: usize, t: f32) -> Dims {
        let (w, d, h) = match sides {
            2 => (160.0, 100.0, 110.0),
            PILLOW => (180.0, 60.0, 110.0),
            PLAIN_PILLOW => (160.0, 60.0, 80.0),
            ECMA => (100.0, 60.0, 150.0),
            n if n >= 3 => (70.0, 60.0, 160.0),
            _ => (200.0, 160.0, 85.0),
        };
        let ecma = if sides == ECMA { pakenoba_core::ecma::COMMON[0] } else { 0 };
        Dims { sides, w, d, h, t, bulge: match sides { PILLOW => 100.0, PLAIN_PILLOW => 70.0, _ => 40.0 }, roof: 45.0, flaps: TuckFlaps::default(), handle: Default::default(), dieline: 0, ecma }
    }

    /// 案件のファイルに書く形の、型と寸法。
    fn shape(&self) -> project::Shape {
        let kind = match self.sides {
            2 => project::Kind::Gable,
            PILLOW => project::Kind::Pillow,
            PLAIN_PILLOW => project::Kind::PlainPillow,
            IMPORTED => project::Kind::Imported(self.dieline),
            ECMA => project::Kind::Ecma(self.ecma),
            n if n >= 3 => project::Kind::Prism(n),
            _ => project::Kind::TuckBox,
        };
        project::Shape { kind, w: self.w, d: self.d, h: self.h, t: self.t, bulge: self.bulge, roof: self.roof, flaps: self.flaps, handle: self.handle }
    }

    fn from_shape(shape: &project::Shape) -> Dims {
        let (sides, dieline, ecma) = match shape.kind {
            project::Kind::TuckBox => (0, 0, 0),
            project::Kind::Gable => (2, 0, 0),
            project::Kind::Pillow => (PILLOW, 0, 0),
            project::Kind::PlainPillow => (PLAIN_PILLOW, 0, 0),
            project::Kind::Prism(n) => (n, 0, 0),
            project::Kind::Imported(key) => (IMPORTED, key, 0),
            project::Kind::Ecma(code) => (ECMA, 0, code),
        };
        Dims { sides, w: shape.w, d: shape.d, h: shape.h, t: shape.t, bulge: shape.bulge, roof: shape.roof, flaps: shape.flaps, handle: shape.handle, dieline, ecma }
    }

    /// 同じパネルの並びか（型が同じで、読み込んだ型なら同じファイルと読み方。寸法や折る角度は違ってよい）。
    fn same_layout(&self, other: &Dims) -> bool {
        self.sides == other.sides && self.ecma == other.ecma && (self.sides != IMPORTED || pakenoba_core::dieline::same_layout(self.dieline, other.dieline))
    }

    /// 型紙。案件のファイルを開いたときと同じ作り方にする（パネルの並びがずれないように）。
    fn template(&self) -> Template {
        self.shape().template()
    }

    /// 型紙と、柄がたどれる面のつながりと、検査の結果。
    /// 合わせ目と検査には、厚みをほぼ 0 にした同じ寸法の型紙を使う。
    fn build(&self) -> (Rc<Template>, Surface, Vec<(bool, String)>) {
        let template = self.template();
        let thin = Dims { t: 0.02, ..*self }.template();
        let surface = Surface::new(&template, &thin);
        // 読み込んだ型は、開け口が決まらなくても（テープで閉じる箱、ふたのないトレーなど）、問題ではなく注意にする。
        let imported = template.drawn.is_some();
        let problems = check(&template, &thin).iter().map(|p| (p.is_blocking() && !(imported && matches!(p, pakenoba_core::check::Problem::NoOpening)), p.describe(&template))).collect();
        (Rc::new(template), surface, problems)
    }

    /// 柄を置く、最初のパネル（正面。なければ最初のパネル）と、箱を一周する帯の長さ。
    fn front_and_around(&self, tpl: &Template) -> (usize, f32) {
        let front = tpl.panels.iter().position(|p| p.name == "正面").unwrap_or(0);
        let around = match self.sides {
            0 | ECMA => 2.0 * (self.w + self.d),
            2 => 2.0 * (self.w + self.d.min(self.w)),
            PILLOW | PLAIN_PILLOW => self.w,
            IMPORTED => tpl.max[0] - tpl.min[0],
            n => n as f32 * self.w,
        };
        (front, around)
    }
}

/// 柄の素材にできる画像の拡張子。
const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "psd", "svg", "svgz"];

/// 柄の素材にできる画像のファイルか（拡張子で見る）。
fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// 画像のファイルの中身を、RGBA（アルファは乗算なし）にする。PNG、JPEG、PSD（統合した絵）、SVG（細かく描く）を、中身の先頭で見分ける。
fn decode_image(bytes: &[u8]) -> Result<Picture, String> {
    if bytes.starts_with(b"\x89PNG") {
        decode_png(bytes)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        decode_jpeg(bytes)
    } else if bytes.starts_with(b"8BPS") {
        let (w, h, rgba) = crate::art::psd_picture(bytes)?;
        Ok(Picture::Image { w, h, rgba: std::sync::Arc::new(rgba), vector: false })
    } else if crate::vector::is_svg(bytes) {
        let (w, h, rgba) = crate::vector::decode_svg(bytes)?;
        let rgba = std::sync::Arc::new(rgba);
        // 色ごとの見せ方を変えて描き直せるように、もとの SVG を覚えておく。
        crate::vector::remember_svg(&rgba, bytes);
        Ok(Picture::Image { w, h, rgba, vector: true })
    } else {
        Err(t!("Could not read this as an image (PNG, JPEG, PSD and SVG are supported)").to_owned())
    }
}

/// JPEG のファイルの中身を、RGBA にする。CMYK の JPEG も、RGB に直して読む。
fn decode_jpeg(bytes: &[u8]) -> Result<Picture, String> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA).set_max_width(1 << 15).set_max_height(1 << 15);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let rgba = decoder.decode().map_err(|e| t!("Could not read the JPEG: {e:?}"))?;
    let (w, h) = decoder.dimensions().ok_or(t!("The JPEG has no size"))?;
    if w == 0 || h == 0 || rgba.len() != w * h * 4 {
        return Err(t!("The JPEG size does not match its data").to_owned());
    }
    Ok(Picture::Image { w, h, rgba: std::sync::Arc::new(rgba), vector: false })
}

/// PNG のファイルの中身を、RGBA（アルファは乗算なし）にする。
fn decode_png(bytes: &[u8]) -> Result<Picture, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| t!("Could not read the PNG: {e}"))?;
    let mut buf = vec![0u8; reader.output_buffer_size().ok_or(t!("The image is too large"))?];
    let info = reader.next_frame(&mut buf).map_err(|e| t!("Could not read the PNG: {e}"))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => return Err(t!("This kind of PNG is not supported ({other:?})")),
    };
    if w == 0 || h == 0 || buf.len() < w * h * channels {
        return Err(t!("The PNG size does not match its data").to_owned());
    }
    let rgba: Vec<u8> = buf[..w * h * channels]
        .chunks_exact(channels)
        .flat_map(|p| match channels {
            1 => [p[0], p[0], p[0], 255],
            2 => [p[0], p[0], p[0], p[1]],
            3 => [p[0], p[1], p[2], 255],
            _ => [p[0], p[1], p[2], p[3]],
        })
        .collect();
    Ok(Picture::Image { w, h, rgba: std::sync::Arc::new(rgba), vector: false })
}

/// 選べる型。検査を通ったものだけを並べる。
/// 読み込んだ型の線のファイル（DXF）の型の番号。
const IMPORTED: usize = 300;
/// ECMA の型（番号は `Dims::ecma`）。
const ECMA: usize = 400;

const SHAPES: [(usize, &str); 8] = [(0, "Tuck-end box"), (2, "Gable box"), (PILLOW, "Pillow box with handle"), (PLAIN_PILLOW, "Pillow box"), (3, "Triangular prism"), (5, "Pentagonal prism"), (6, "Hexagonal prism"), (8, "Octagonal prism")];

/// ワークスペース。左から順に進めば完成する。
#[derive(Clone, Copy, PartialEq)]
enum Workspace {
    /// 型: 箱の形と寸法を決める。
    Shape,
    /// デザイン: 絵柄を置く。
    Design,
    /// 表示: 製品の情報（表示データ）を入れ、表示枠に流す。
    Info,
    /// 出力: 見せるための画像や、型紙を書き出す。
    Output,
}

/// デザインの工程の道具。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Select,
    Text,
    Shape,
    Ai,
    Hand,
}

impl Tool {
    const ALL: [Tool; 5] = [Tool::Select, Tool::Text, Tool::Shape, Tool::Ai, Tool::Hand];

    /// まだ作っていない道具は、押せない。
    fn ready(self) -> bool {
        matches!(self, Tool::Select | Tool::Text | Tool::Shape | Tool::Hand)
    }

    /// ツールチップ。名前とショートカット。押せない道具は、その理由。
    fn tip(self) -> &'static str {
        match self {
            Tool::Select => t!("Select (V)"),
            Tool::Text => t!("Text (T)"),
            Tool::Shape => t!("Shape (U)"),
            Tool::Ai => t!("Generative AI (coming later)"),
            Tool::Hand => t!("Hand (H)"),
        }
    }
}

/// 中央に出せる表示。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Solid,
    Front,
    Back,
}

/// どの表示を出しているか。少なくとも 1 つは出ている。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Shown {
    solid: bool,
    front: bool,
    back: bool,
}

impl Shown {
    const SOLID_ONLY: Shown = Shown { solid: true, front: false, back: false };

    fn get(self, view: View) -> bool {
        match view {
            View::Solid => self.solid,
            View::Front => self.front,
            View::Back => self.back,
        }
    }

    fn count(self) -> usize {
        self.solid as usize + self.front as usize + self.back as usize
    }

    /// 出す、隠すを切り替える。最後の 1 つは隠せない（そのときは false を返す）。
    fn toggle(&mut self, view: View) -> bool {
        if self.get(view) && self.count() == 1 {
            return false;
        }
        match view {
            View::Solid => self.solid = !self.solid,
            View::Front => self.front = !self.front,
            View::Back => self.back = !self.back,
        }
        true
    }

    /// その表示だけにする。
    fn solo(&mut self, view: View) {
        *self = Shown { solid: view == View::Solid, front: view == View::Front, back: view == View::Back };
    }
}

/// 展開図の表示の、拡大と位置。
#[derive(Clone, Copy)]
struct FlatCam {
    zoom: f32,
    pan: egui::Vec2,
}

impl Default for FlatCam {
    fn default() -> Self {
        FlatCam { zoom: 1.0, pan: egui::Vec2::ZERO }
    }
}

/// 元に戻すときに取っておく状態。柄の並びと、選んでいる柄と、型。
/// 絵のデータは共有しているので、取っておいても軽い。
#[derive(Clone)]
struct Snapshot {
    decals: Vec<Placed>,
    /// 加工のレイヤー（箔押しなど）。
    finishes: Vec<pakenoba_core::material::Finish>,
    selected: Option<usize>,
    /// いっしょに選んでいた柄。
    extra: Vec<usize>,
    /// 型と寸法。戻すときに使うのは、型の種類が違うときだけ（寸法だけの変更は、履歴の対象外）。
    dims: Dims,
    /// この案件の素材（付属の見本は除く）。差し替えを元に戻すため。
    library: Vec<assets::Stash>,
    /// 展開図まるごとの絵（表と裏）。差し替えと外すを元に戻すため（中身は共有しているので、軽い）。
    bases: [Option<base::BaseArt>; 2],
    /// バリエーション（いま選んでいるものと、共通の並び）。
    variants: variants::Variants,
    /// 表示データ。
    info: pakenoba_core::info::InfoData,
    series: Option<series::SeriesState>,
    /// 書き出す絵と動画の場面。
    scene: pakenoba_core::scene::Scene,
}

struct App {
    dims: Dims,
    built_dims: Option<Dims>,
    /// 紙とコート（箱全体の素材）。寸法と同じく、元に戻すの対象外。
    material: pakenoba_core::material::Material,
    /// 照らす景色の用意の進み具合。
    env: lighting::EnvState,
    /// 加工のレイヤー（箔押しなど）。
    finishes: Vec<pakenoba_core::material::Finish>,
    /// 選んでいる加工（選んでいる間は、柄は選ばない）。
    finish_selected: Option<usize>,
    /// 加工の数値のつまみを引き始めたときの値（離したときに、1 回の操作として記録する）。
    slider_before: Option<f32>,
    /// 型紙。共有して持つ（表示の中で、App を書き換えながら読むため）。
    template: Rc<Template>,
    /// 柄がたどれる面のつながり（折り線と合わせ目）。
    surface: Surface,
    /// 型紙の検査の結果。（箱として成り立たない問題か、説明）。
    problems: Vec<(bool, String)>,
    workspace: Workspace,
    tool: Tool,
    /// デザインの工程で出している表示。
    shown: Shown,
    /// 展開図の表示（表、裏）の、拡大と位置。
    flat: [FlatCam; 2],
    /// 出力の工程で選んでいる出力の種類。
    output_kind: usize,
    /// 素材（付属の見本と、この案件に取り込んだ画像）。
    assets: Vec<assets::Asset>,
    /// 素材の欄を開いているか。
    assets_open: bool,
    /// デザインの工程の「生成AI」パネルが開いているか。
    genai_open: bool,
    /// 素材の欄の位置。真なら「道具、素材、箱」の並び、偽なら「素材、道具、箱」の並び。
    /// デザインの工程のパネルの並び（組み替えと、名前を付けて保存した並び）。
    dock: dock::DockState,
    /// 素材の欄から箱へ運んでいる途中の素材。
    carry: Option<usize>,
    /// 柄の操作の履歴（元に戻す、やり直す）。
    history: history::History<Snapshot>,
    /// 数値の欄で値を変えている途中か。ひと続きの変更を、1 回ぶんの「元に戻す」にまとめる。
    editing: bool,
    /// 型を変えようとして、確認を待っている型。
    pending_shape: Option<usize>,
    /// ECMA の型を、絵で見比べて選ぶ一覧（開いているとき）。
    ecma_gallery: Option<ecma_gallery::Gallery>,
    /// 自分の型を選んで、型が変わるのを確かめているあいだの、寸法と紙。
    pending_dims: Option<(Dims, pakenoba_core::material::Material)>,
    /// 型を替えるのを確かめている間の、あとで敷く版下の絵柄。
    pending_print: Option<dieline::PrintArt>,
    /// 型の線のファイル（DXF）を読み込む欄。
    dieline_import: Option<dieline::DielineImport>,
    /// 読み込んだ型で、角度を直すために選んだ折り線（動くパネルの番号）。
    fold_pick: Option<usize>,
    /// 選んだパネルを、のりしろにして、貼る相手を立体の上で選んでいるところ。
    glue_pick: bool,
    /// 手元の AI（Ollama）で、素材に名前とタグを付ける。
    tagger: local_ai::Tagger,
    /// 自分の型として残すときの名前の欄。
    shape_preset_name: String,
    /// 次に型紙を作り直すとき、柄を外さない（元に戻すで型を戻すとき）。
    keep_decals: bool,
    /// 素材の欄から運んでいる素材を、いま放したら置かれる柄。箱の上に、仮に描いて見せる。
    preview: Option<Placed>,
    /// 素材の欄で選んでいる素材。
    asset_selected: Option<usize>,
    /// 素材の欄の、絵の大きさ。
    thumb_size: f32,
    /// 工程ごとの視点（向きと拡大）。工程を移っても、それぞれの見え方を保つ。
    cams: [(f32, f32, f32); 3],
    /// いまの視点が、どの工程のものか。
    cam_owner: Workspace,
    debug: bool,
    /// 立体の上で置いた柄。後ろのものほど上に重なる。
    decals: Vec<Placed>,
    selected: Option<usize>,
    /// いっしょに選んでいる柄（`selected` のほか）。
    extra: Vec<usize>,
    /// カーソルの下の柄。描いてある強調（`hover_decal`）と、この画面で見つけたもの（`hover_now`）。
    hover_decal: Option<usize>,
    hover_now: Option<usize>,
    /// つかんでいる柄の番号と、柄の座標でのつかんだ位置。
    grab: Option<(usize, P2)>,
    /// つかんだときの柄の中心（展開図の上）と、そのパネル、裏か（Shift で縦横にだけ動かすため）。
    grab_start: Option<(P2, usize, bool)>,
    /// 柄や素材をドラッグしていて、パネルの中央や端に吸い付いた先の補助線（この画面で見つけたもの）と、
    /// 画面に出しているもの（ひとつ前の画面で見つけたもの。立体と展開図の両方に出すため）。
    snap_guides: Vec<(usize, P2, P2)>,
    snap_shown: Vec<(usize, P2, P2)>,
    /// 大きさや回転のつまみで、変形している途中。
    transforming: Option<transform::Transforming>,
    /// 柄の幅と高さの比率をそろえる（プロパティの鎖のボタン。角のつまみも、これに従う）。
    ratio_lock: bool,
    /// 素材を置く向き（90 度の何回ぶんか。0〜3）。
    place_turn: u8,
    /// マスクを筆で描いている（選んでいる柄のマスクに描く）。
    brush: Option<layers::Brush>,
    /// 別のスレッドで作っているマスク（被写体から）。
    mask_job: Option<layers::MaskJob>,
    /// レイヤーの欄で選んだ、柄の調整（柄の番号と、調整の番号）。プロパティで、その調整を開く。
    adjust_focus: Option<(usize, usize)>,
    /// レイヤーの欄で選んでいる、柄の下の行（タイル、塗りと線）。プロパティには、その設定だけを出す。
    effect_focus: Option<(usize, layers::Effect)>,
    /// ごみ箱へ運んでいる、柄の下の行。
    effect_drag: Option<(usize, layers::Effect)>,
    /// ごみ箱へ運んでいる、柄だけに効く調整（柄の番号、調整の番号）と、ごみ箱のボタンの場所。
    adjust_drag: Option<(usize, usize)>,
    trash_rect: Option<egui::Rect>,
    /// 調整した絵ができた回数の、最後に見た値（変わったら描き直す）。
    effects_seen: u64,
    /// レイヤーの絞り込み。
    layer_filter: layers::LayerFilter,
    /// レイヤーの欄の、小さな絵（行の番号と、柄か（0）マスクか（1））。
    thumbs: std::collections::HashMap<(usize, u8), (String, egui::TextureHandle)>,
    /// 立体の表示を平行投影で見る（遠近を付けない）。
    ortho: bool,
    /// はじめの画面（ホーム）を出している。
    home: bool,
    /// ホームで選んだ型（新しい案件を始めたら、その型にする）。
    home_shape: Option<usize>,
    home_logo: Option<egui::TextureHandle>,
    /// 開いている案件のタブ（いま見ていないタブの案件を預けておく）。
    tabs: tabs::Tabs,
    /// カーソルの下のパネル。
    hover: Option<usize>,
    sheet: SheetArt,
    /// 展開図まるごとの絵（表と裏）。元のファイルと、読んだ絵。
    bases: [Option<base::BaseArt>; 2],
    /// 展開図の大きさに合わせた、表と裏の絵。寸法を変えたら、合わせ直す。
    custom: [Option<Vec<u8>>; 2],
    /// 案件のファイルにかかわる状態（場所、保存していない変更、保存の進み具合）。
    file: file::FileState,
    /// 右クリックのメニューなどで頼まれた、素材の差し替え。画面を描き終えてから行う。
    replace_request: Option<assets::Replace>,
    /// 画面を撮って確かめるとき用。差し替える画像を選ぶダイアログの答え。
    answer_replace: Option<PathBuf>,
    /// 同じく、型紙の PSD の保存先を選ぶダイアログの答え。
    answer_export: Option<PathBuf>,
    /// 落ちたときの控え。
    recovery: recovery::Recovery,
    /// 案件をまたいで覚えておく設定（登録したフォルダ）。
    settings: settings::Settings,
    /// 操作の記録（古い順。案件のファイルに入る）。
    log: Vec<pakenoba_core::project::LogEntry>,
    /// 残した版（古い順。案件のファイルに入る）。
    versions: Vec<pakenoba_core::project::Version>,
    /// 版の窓の状態（名前を付けて残す、消す確認）。
    version_ui: versions::VersionUi,
    /// まとめて呼んだコマンドの最中（`Some`）。中の値は、もう元に戻す記録を取ったか。
    undo_batch: Option<bool>,
    /// いま実行しているコマンドを呼んだのは誰か（`person`、`agent:<名前>`、`mcp:<名前>`）。
    actor: String,
    /// 人以外がファイルを扱ってよいフォルダ（起動のときに渡したもの。設定の `agent_folders` と合わせて使う）。
    allowed: Vec<PathBuf>,
    /// MCP からこの画面を動かす口（設定で入れている間だけ開く）。
    bridge: Option<bridge::Bridge>,
    /// 設定の「MCP からこの画面を動かす」を、起動のあと 1 度だけ反映したか。
    bridge_started: bool,
    /// 利用状況を送る係（同意した人だけ）。
    usage: usage::Usage,
    /// 起動のイベントを送ったか（同意を聞いたか）。
    usage_started: bool,
    /// アップデートを確かめる係。
    updates: updates::Updates,
    /// 操作の記録の窓を開いている。
    log_open: bool,
    /// エージェントの欄。
    agent: agent::Agent,
    /// 「素材」の画面。
    library: library::Library,
    /// 箱を描く仕組み（書き出しで、画面とは別に箱を描くため）。
    render_state: Option<eframe::egui_wgpu::RenderState>,
    /// 出力の設定と、書き出している途中の動画。
    output: outputs::OutputSettings,
    /// のぞき込み（出力）。Web カメラで顔を見て、画面の向こうの箱をのぞき込む。
    peek: peek::PeekState,
    /// 立体の表示の縦横比（書き出す画像の範囲を、表示の上の枠と合わせるため）。
    solid_aspect: f32,
    movie: Option<outputs::MovieJob>,
    /// 起動してから数えた画面の数（タイトルバーを暗くし直すため。30 で止める）。
    title_theme_frames: u8,
    /// 画面で再生している、箱開け動画のプレビュー。
    movie_preview: Option<outputs::MoviePreview>,
    /// 動きのプリセットに付ける名前（打っている途中）。
    motion_name: String,
    /// 別のスレッドで動いている書き出し（型紙の PSD、入稿用の PDF）。
    export_job: Option<export::ExportJob>,
    /// 最後に書き出した、生成AI用の画像のフォルダとカメラ。
    last_view: Option<(PathBuf, viewgen::ViewSpec)>,
    /// 最後に書き出した、平らな並べ絵（AI 用）。
    last_layout: Option<(PathBuf, aigen::LayoutSpec)>,
    /// 画像の生成（GPT Image）の窓と、動いている依頼。
    imagegen: imagegen::ImageGen,
    /// 色の見分けにくさの検査の結果（出力の「色の見え方」の欄）。
    color_check: Option<Vec<infocheck::Finding>>,
    /// 取ったレイヤー（Ctrl+C）。タブをまたいで使うので、案件ごとには持たない。
    clip: Option<clip::Clip>,
    /// 「ほかのパッケージへ複製」で選んだタブ（次のフレームのはじめに行う）。
    duplicate_to: Option<usize>,
    /// 前の描き直しで、画面が前に出ていたか。
    window_focused: bool,
    /// 別のスレッドで、生成した並べ絵を面へ貼っている途中のもの。
    layout_job: Option<aigen::PendingLayout>,
    /// 見本パックを取ってきている途中（終わると、中身か失敗の知らせが届く）。
    pack_job: Option<std::sync::mpsc::Receiver<Result<Vec<u8>, String>>>,
    /// 外のアプリで開いている素材と、最後に見た時刻。
    edits: Vec<edit::EditJob>,
    edit_polled: f64,
    /// OS のフォント（文字の柄を描く）。
    fonts: crate::text::Fonts,
    /// 次に置く文字の書式。
    text_style: pakenoba_core::project::TextSpec,
    /// 次に置く図形の形と色。
    shape_style: pakenoba_core::project::ShapeSpec,
    /// ベクター化の設定と、別のスレッドで動いているベクター化。
    trace: crate::vector::TraceSettings,
    /// 開いている画像トレースの欄。
    trace_session: Option<vectorize::TraceSession>,
    /// ベクターの柄で選んでいるパス（柄の番号、SVG の中の形の順番、その形のもとの色）。ダブルクリックで選ぶ。
    path_pick: Option<(usize, u32, Option<[u8; 3]>)>,
    /// プロパティの欄に出す、ベクターの柄の色の一覧（絵ごとに 1 度だけ数える）。
    vector_groups: Option<(usize, std::rc::Rc<Vec<crate::vector::ColorCount>>)>,
    /// 「パケノバについて」の窓を出しているか。
    about_open: bool,
    /// 起動ロゴ。
    splash: splash::Splash,
    /// 文字を置いた直後。右の欄の文字の入力に、カーソルを置く。
    focus_text: bool,
    /// レイヤーの欄で、名前を変えている柄と、入力中の名前。
    renaming: Option<(usize, String)>,
    /// レイヤーの欄で、ドラッグしている柄。
    layer_drag: Option<usize>,
    show_guides: bool,
    /// 柄や絵が変わったので、箱に貼る画像を作り直す。
    art_dirty: bool,
    /// 箱に貼る画像（展開図の表）。展開図の表示のために、取っておく。
    front_rgba: Vec<u8>,
    front_tex: Option<egui::TextureHandle>,
    front_tex_dirty: bool,
    /// 紙の裏（箱の内側の面）の画像。紙の地と、裏に置いた柄と、ガイド線。
    back_rgba: Vec<u8>,
    back_tex: Option<egui::TextureHandle>,
    back_tex_dirty: bool,
    /// 裏の画像を作り直す。型紙やガイド線の表示が変わったときと、裏の柄が変わったとき。
    back_dirty: bool,
    /// 画面の絵を、細かく描き直すのを待っている（動かし終わってから、少し待って描く）。
    sharp: sharp::SharpState,
    /// バリエーション（日本向け、EU 向け など）。
    variants: variants::Variants,
    /// バリエーションを足す前に、名前を聞く窓。
    new_variant: Option<variants::NewVariant>,
    /// 表示の文字の大きさの決まり（表示の検査。案件に保存する）。
    info_rule: pakenoba_core::info::SizeRule,
    /// 書き出す絵と動画の場面（箱を置く場所と、いっしょに置く 3D の物）。案件といっしょに保存する。
    scene: pakenoba_core::scene::Scene,
    /// 表示データ（製品の情報。いま選んでいるバリエーションの値を当てたもの）。案件の段の値だけで、シリーズの値は `series` に。
    info: pakenoba_core::info::InfoData,
    /// 入っているシリーズ。
    series: Option<series::SeriesState>,
    /// 新しいシリーズへ移す項目（シリーズを作る前に選ぶ）。
    series_move: Vec<String>,
    /// 直している途中の、シリーズの表示データ（「シリーズに保存」で書く）。
    series_edit: Option<pakenoba_core::info::InfoData>,
    /// いまの裏の画像に、柄が描いてあるか。
    back_has_decals: bool,
    /// 展開図の絵を作ったときの、色覚の見え方の模擬。変わったら作り直す。
    vision_seen: crate::vision::Vision,
    fold: f32,
    /// アニメーションの行き先（0 か 1）。
    animate_to: Option<f32>,
    /// 視点を動かす先（左右と上下の角度）。展開図に戻すときに、印刷面が見える正面へ向ける。
    view_to: Option<(f32, f32)>,
    /// 展開図に戻す前の視点。組み立て直すときに、ここへ戻す。
    view_before_flat: Option<(f32, f32)>,
    /// お客さんが開けた度合い（0 が閉じた状態、1 が開いた状態）と、そのアニメーションの行き先。
    /// 開け口ごとの開き具合（0 が閉じた状態、1 が開けきった状態）。1 つめが主な開け口（上）、2 つめが底。
    open: [f32; 2],
    open_to: [Option<f32>; 2],
    yaw: f32,
    pitch: f32,
    zoom: f32,
    renderer: Option<BoxRenderer>,
    /// 下の帯に出す知らせと、出し始めた時刻。数秒で消す。
    message: Option<(String, Option<f64>)>,
    triangles: usize,
    backend: String,
}

impl App {
    fn new(initial: &Initial) -> Self {
        let sides = if initial.ecma.is_some() { ECMA } else { initial.sides };
        let mut base = Dims::for_shape(sides, initial.thickness);
        if let Some(code) = initial.ecma {
            base.ecma = code;
        }
        let dims = Dims { w: initial.width.unwrap_or(base.w), h: initial.height.unwrap_or(base.h), bulge: initial.bulge.unwrap_or(base.bulge), ..base };
        let (template, surface, problems) = dims.build();
        let sheet = make_sheet_art(&template);
        let (front, around) = dims.front_and_around(&template);
        let logo = 46.0;
        let mut decals = Vec::new();
        for (picture, size, place) in [(Picture::Band, [around, 14.0], initial.band), (Picture::Logo, [logo, logo], initial.logo)] {
            if let Some([panel, x, y, degrees]) = place {
                let panel = Some((panel as usize).min(template.panels.len() - 1)).filter(|&i| template.panels[i].takes_art()).unwrap_or(front);
                decals.push(Placed { picture, decal: Decal { panel, at: [x, y], size, angle: degrees.to_radians() }, back: false, layer: Default::default() });
            }
        }
        let mut app = App {
            dims,
            built_dims: Some(dims),
            material: Default::default(),
            env: Default::default(),
            finishes: Vec::new(),
            finish_selected: None,
            slider_before: None,
            template,
            surface,
            problems,
            workspace: [Workspace::Shape, Workspace::Design, Workspace::Output, Workspace::Info][initial.workspace.min(3)],
            tool: Tool::Select,
            shown: initial.views.map(|[solid, front, back]| Shown { solid, front, back }).filter(|s| s.count() > 0).unwrap_or(Shown::SOLID_ONLY),
            flat: [FlatCam::default(); 2],
            output_kind: if initial.peek.is_some() { peek::PEEK_OUTPUT } else { 0 },
            assets: assets::bundled(),
            assets_open: initial.assets.is_some(),
            genai_open: false,
            // パネルの並びは、設定と同じフォルダに覚える（自動のテストでは覚えない）。
            dock: dock::DockState::load(if cfg!(test) || initial.quiet { None } else { initial.settings.as_ref().and_then(|f| f.parent().map(std::path::Path::to_path_buf)).or_else(settings::data_dir) }),
            carry: None,
            history: history::History::default(),
            editing: false,
            pending_shape: None,
            ecma_gallery: None,
            pending_dims: None,
            pending_print: None,
            dieline_import: None,
            fold_pick: None,
            glue_pick: false,
            tagger: Default::default(),
            shape_preset_name: String::new(),
            keep_decals: false,
            preview: None,
            asset_selected: None,
            thumb_size: 72.0,
            cams: [(SHAPE_VIEW.0, SHAPE_VIEW.1, 1.0), (initial.yaw, initial.pitch, 1.0), (initial.yaw, initial.pitch, 1.0)],
            cam_owner: [Workspace::Shape, Workspace::Design, Workspace::Output, Workspace::Info][initial.workspace.min(3)],
            debug: initial.debug,
            decals,
            selected: None,
            extra: Vec::new(),
            hover_decal: None,
            hover_now: None,
            grab: None,
            grab_start: None,
            snap_guides: Vec::new(),
            snap_shown: Vec::new(),
            transforming: None,
            ratio_lock: true,
            place_turn: 0,
            brush: None,
            mask_job: None,
            adjust_focus: None,
            effect_focus: None,
            effect_drag: None,
            adjust_drag: None,
            trash_rect: None,
            effects_seen: 0,
            thumbs: Default::default(),
            layer_filter: Default::default(),
            ortho: false,
            home: initial.home,
            home_shape: None,
            home_logo: None,
            tabs: tabs::Tabs::new(),
            hover: None,
            sheet,
            bases: [None, None],
            custom: [None, None],
            file: file::FileState::new(initial.answer_open.clone(), initial.answer_save.clone()),
            replace_request: None,
            answer_replace: initial.answer_replace.clone(),
            answer_export: initial.answer_export.clone(),
            // 自動のテストでは、使う人のフォルダに控えを書かない。
            recovery: if cfg!(test) || initial.quiet { recovery::Recovery::off() } else { recovery::Recovery::start(initial.recovery_dir.clone(), initial.backup_seconds) },
            settings: {
                let settings = if cfg!(test) || initial.quiet { settings::Settings::off() } else { settings::Settings::load(initial.settings.clone()) };
                // 画面の言語。設定になければ、OS の言語（自動のテストでは、基準の英語のまま）。
                if !cfg!(test) && !initial.quiet {
                    pakenoba_i18n::set(settings.language.as_deref().unwrap_or_else(|| pakenoba_i18n::detect()));
                }
                settings
            },
            log: Vec::new(),
            versions: Vec::new(),
            version_ui: Default::default(),
            undo_batch: None,
            actor: "person".to_owned(),
            allowed: Vec::new(),
            bridge: None,
            bridge_started: false,
            usage: usage::Usage::default(),
            usage_started: false,
            updates: Default::default(),
            log_open: false,
            agent: agent::Agent::default(),
            library: library::Library::new(initial.library, initial.answer_folder.clone()),
            renaming: None,
            layer_drag: None,
            render_state: None,
            edits: Vec::new(),
            edit_polled: 0.0,
            output: Default::default(),
            peek: peek::PeekState::new(initial.peek),
            solid_aspect: 16.0 / 9.0,
            movie: None,
            movie_preview: None,
            title_theme_frames: 0,
            motion_name: String::new(),
            export_job: None,
            last_view: None,
            last_layout: None,
            imagegen: imagegen::ImageGen::default(),
            color_check: None,
            clip: None,
            duplicate_to: None,
            window_focused: false,
            layout_job: None,
            pack_job: None,
            fonts: Default::default(),
            text_style: typing::default_style(),
            shape_style: shapes::default_shape(),
            trace: crate::vector::TraceSettings::default(),
            trace_session: None,
            vector_groups: None,
            path_pick: None,
            about_open: false,
            splash: splash::Splash::new(initial.splash),
            focus_text: false,
            show_guides: initial.guides,
            art_dirty: true,
            front_rgba: Vec::new(),
            front_tex: None,
            front_tex_dirty: true,
            back_rgba: Vec::new(),
            back_tex: None,
            back_tex_dirty: true,
            back_dirty: true,
            sharp: sharp::SharpState::default(),
            variants: variants::Variants::default(),
            new_variant: None,
            info_rule: Default::default(),
            scene: Default::default(),
            info: Default::default(),
            series: None,
            series_move: Vec::new(),
            series_edit: None,
            back_has_decals: false,
            vision_seen: Default::default(),
            fold: initial.fold.clamp(0.0, 1.0),
            animate_to: None,
            view_to: None,
            view_before_flat: None,
            open: [initial.open.clamp(0.0, 1.0), initial.open_bottom.clamp(0.0, 1.0)],
            open_to: [None; 2],
            yaw: initial.yaw,
            pitch: initial.pitch,
            zoom: 1.0,
            renderer: None,
            message: None,
            triangles: 0,
            backend: String::new(),
        };
        if let Some(path) = &initial.psd {
            app.open_psd(path);
        }
        if let Some(path) = &initial.png {
            app.add_image(path);
        }
        for &index in &initial.back {
            if let Some(decal) = app.decals.get_mut(index) {
                decal.back = true;
            }
        }
        app.selected = initial.select.filter(|&i| i < app.decals.len());
        // 起動したときの状態は、保存してある状態として扱う（何もしていないのに「未保存」と出さない）。
        app.mark_saved();
        for (n, path) in initial.project.iter().enumerate() {
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf") || e.eq_ignore_ascii_case("ai") || e.eq_ignore_ascii_case("pdf")) {
                // 型の線のファイルは、読み込みの欄を開く。
                app.home = false;
                app.workspace = Workspace::Shape;
                app.open_dieline(path);
            } else if n == 0 {
                app.open_path(path);
            } else {
                app.request_open(Some(path.clone()));
            }
        }
        app
    }

    /// 寸法が変わっていたら、型紙と絵柄を作り直す。
    fn rebuild_if_needed(&mut self) {
        if self.built_dims == Some(self.dims) {
            return;
        }
        let shape_changed = !self.built_dims.is_some_and(|d| d.same_layout(&self.dims));
        (self.template, self.surface, self.problems) = self.dims.build();
        self.sheet = make_sheet_art(&self.template);
        self.built_dims = Some(self.dims);
        self.back_dirty = true;
        if shape_changed {
            // 型を変えたら、パネルの並びが変わるので、置いた柄は外す（元に戻すで型を戻すときは、外さない）。
            // 寸法だけを変えたときは、柄はパネルの中での位置で持っているので、そのまま付いてくる。
            if !std::mem::take(&mut self.keep_decals) {
                self.decals.clear();
                self.select_only(None);
            }
            self.grab = None;
            self.preview = None;
            self.flat = [FlatCam::default(); 2];
            // 型の工程は、型を変えるたびに、決まった斜めの向きから見る。
            self.cams[0] = (SHAPE_VIEW.0, SHAPE_VIEW.1, 1.0);
            if self.cam_owner == Workspace::Shape {
                (self.yaw, self.pitch, self.zoom) = self.cams[0];
                self.view_to = None;
                self.view_before_flat = None;
            }
        }
        // 読み込んだ絵は、読み直さずに、展開図の新しい大きさへ合わせ直すだけにする。
        self.refit_bases();
    }

    /// いまの、柄の状態。
    fn snapshot(&self) -> Snapshot {
        Snapshot { decals: self.decals.clone(), finishes: self.finishes.clone(), selected: self.selected, extra: self.extra.clone(), dims: self.dims, library: self.library(), bases: self.bases.clone(), variants: self.variants.clone(), info: self.info.clone(), series: self.series.clone(), scene: self.scene.clone() }
    }

    /// これから柄を変える。変える前の状態を、元に戻せるように覚える。
    fn checkpoint(&mut self) {
        match self.undo_batch {
            // まとめて呼んでいる最中は、最初の 1 回だけ覚える（元に戻すのは、まとめて 1 回ぶん）。
            Some(true) => {}
            Some(false) => {
                self.undo_batch = Some(true);
                self.history.record(self.snapshot());
            }
            None => self.history.record(self.snapshot()),
        }
    }

    fn restore(&mut self, state: Snapshot) {
        if !state.dims.same_layout(&self.dims) {
            // 型を変える前へ戻す。型紙を作り直してから、柄を戻す。
            self.dims = state.dims;
            self.keep_decals = true;
            self.rebuild_if_needed();
        } else if state.dims != self.dims {
            // 同じ型の中で寸法を変えた前へ戻す（柄はパネルの中の位置で持つので、付いてくる）。
            self.dims = state.dims;
        }
        self.restore_library(state.library);
        if !(base::same_base(&state.bases[0], &self.bases[0]) && base::same_base(&state.bases[1], &self.bases[1])) {
            self.bases = state.bases;
            self.refit_bases();
        }
        self.decals = state.decals;
        self.variants = state.variants;
        self.info = state.info;
        self.scene = state.scene;
        // シリーズの表示データは、シリーズのファイルが正（元に戻しても、ファイルに書いた値は戻らない）。次に見に行ったときに読み直す。
        self.series = state.series.map(|mut s| {
            (s.seen, s.checked) = (None, None);
            s
        });
        self.finishes = state.finishes;
        self.finish_selected = self.finish_selected.filter(|&i| i < self.finishes.len());
        self.selected = state.selected.filter(|&i| i < self.decals.len());
        self.extra = state.extra.into_iter().filter(|&i| i < self.decals.len()).collect();
        self.hover_decal = None;
        self.grab = None;
        (self.renaming, self.layer_drag) = (None, None);
        self.art_dirty = true;
        self.back_dirty = true;
    }

    /// 型を変える。置いた柄は外れるが、元に戻せる。
    fn set_shape(&mut self, sides: usize) {
        if sides == self.dims.sides {
            return;
        }
        self.checkpoint();
        let removed = self.decals.len();
        self.dims = Dims::for_shape(sides, self.dims.t);
        self.fold = 1.0;
        self.open = [0.0; 2];
        (self.animate_to, self.open_to) = (None, [None; 2]);
        if removed > 0 {
            self.say(t!("Changing the box type removed {removed} placed artwork(s). Press Ctrl+Z to get the previous box type and artwork back."));
        }
    }

    fn undo(&mut self) {
        let current = self.snapshot();
        if let Some(state) = self.history.undo(|| current) {
            self.restore(state);
        }
    }

    fn redo(&mut self) {
        let current = self.snapshot();
        if let Some(state) = self.history.redo(|| current) {
            self.restore(state);
        }
    }

    /// 選んでいる柄を消す（いくつ選んでいても）。確認は出さない（元に戻せる）。ロックした柄は残す。
    fn delete_selected(&mut self) {
        let chosen = self.selection();
        if chosen.is_empty() {
            return;
        }
        let mut gone: Vec<usize> = chosen.iter().copied().filter(|&i| !self.decals[i].layer.locked).collect();
        // グループを消すときは、中身も消す。
        for header in gone.clone() {
            if matches!(self.decals[header].picture, Picture::Group { .. }) {
                gone.extend(crate::paint::members_of(&self.decals, header));
            }
        }
        gone.sort_unstable();
        gone.dedup();
        if gone.is_empty() {
            self.say(t!("Locked artwork cannot be deleted. Unlock it in the Layers panel."));
            return;
        }
        let kept = chosen.len() - gone.len();
        self.checkpoint();
        gone.sort_unstable();
        for &index in gone.iter().rev() {
            self.decals.remove(index);
        }
        self.tidy_groups();
        (self.adjust_focus, self.effect_focus, self.brush) = (None, None, None);
        self.select_only(None);
        self.grab = None;
        self.hover_decal = None;
        let what = if gone.len() == 1 { t!("Deleted the artwork").to_owned() } else { t!("Deleted {} pieces of artwork", gone.len()) };
        let locked = if kept > 0 { t!(" ({kept} locked piece(s) kept)") } else { String::new() };
        self.say(t!("{what}{locked}. Press Ctrl+Z to undo."));
    }

    /// 柄を 1 つ足して、選ぶ。正面（なければ最初のパネル）の中央に置く。
    /// 立体の表示で、いちばんこちらを向いている、柄を置ける面（正面とほぼ同じなら正面）。
    fn facing_panel(&self) -> usize {
        let front = self.template.panels.iter().position(|p| p.name == "正面").unwrap_or(0);
        let (toward, _) = views::orbit(self.yaw, self.pitch);
        let places = self.template.transforms_at(self.fold, [1.0 - self.open[0], 1.0 - self.open[1]]);
        let world = self.template.world_at(self.fold);
        let mut best = (front, f32::NEG_INFINITY);
        for (index, panel) in self.template.panels.iter().enumerate() {
            if !panel.takes_art() || panel.role != pakenoba_core::template::Role::Face {
                continue;
            }
            let n = panel.outline.len() as f32;
            let c = panel.outline.iter().fold([0.0f32; 2], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n]);
            if !pakenoba_core::template::inside(&panel.outline, c) {
                continue;
            }
            // 紙の表（外側）の向き。
            let normal = world.vector(places[index].at(c).vector([0.0, 0.0, -1.0]));
            let len = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt().max(1e-6);
            let facing = (normal[0] * toward[0] + normal[1] * toward[1] + normal[2] * toward[2]) / len + if index == front { 0.05 } else { 0.0 };
            if facing > best.1 {
                best = (index, facing);
            }
        }
        best.0
    }

    fn add_decal(&mut self, picture: Picture, size: P2) {
        self.checkpoint();
        // いま見ている面（立体の表示で、いちばんこちらを向いている面）の中央に置く。
        // ファイルを落とした場所は、OS によっては正しく届かないので、使わない。
        let panel = self.facing_panel();
        let angle = self.surface.up(panel, false);
        self.decals.push(Placed { picture, decal: Decal { panel, at: [0.5, 0.5], size, angle }, back: false, layer: Default::default() });
        self.select_only(Some(self.decals.len() - 1));
        self.log_added(self.decals.len() - 1);
    }

    /// 画像（PNG）を、この案件の素材に取り込んで、柄として置く。元のファイルの中身も、そのまま持つ（案件のファイルに入れるため）。
    fn add_image(&mut self, path: &Path) {
        let known = self.assets.len();
        let Some(index) = self.import_image(path, false) else { return };
        let (picture, size) = (self.assets[index].picture.clone(), self.assets[index].size);
        if index < known {
            self.say(t!("{} is already in the assets panel. Placed it as artwork.", self.assets[index].name));
        } else {
            self.say(t!("Placed {} as artwork. It is also in the assets panel.", path.display()));
        }
        self.add_decal(picture, size);
    }

    /// 画像（PNG、JPEG、PSD、SVG）を、この案件の素材に取り込む（置かない）。素材の欄での番号を返す。
    /// 同じ中身の素材がすでにあれば、増やさずに、その番号を返す。`checkpoint` が真なら、取り込みを元に戻せるようにする。
    fn import_image(&mut self, path: &Path, checkpoint: bool) -> Option<usize> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.say(t!("Could not open {}: {e}", path.display()));
                return None;
            }
        };
        let picture = match decode_image(&bytes) {
            Ok(picture) => picture,
            Err(e) => {
                self.say(e);
                return None;
            }
        };
        let Picture::Image { w, h, vector, .. } = &picture else { return None };
        // SVG に実寸（mm）が書いてあれば、その大きさ（見本パックの模様など）。なければ幅 50 mm。
        let size = (*vector).then(|| crate::vector::size_mm(&bytes)).flatten().unwrap_or([50.0, 50.0 * *h as f32 / *w as f32]);
        let name = path.file_name().map_or_else(|| t!("Image").to_owned(), |n| n.to_string_lossy().into_owned());
        let stored = project::Asset::new(name.clone(), bytes, size, file::now_local());
        // どこから取り込んだ画像でも、最近使ったものに入れる（次の案件でも、すぐ使えるように）。
        self.settings.used_asset(path);
        if let Err(e) = self.settings.save() {
            eprintln!("{e}");
        }
        if let Some(index) = self.assets.iter().position(|asset| asset.stored.as_ref().is_some_and(|s| s.id() == stored.id())) {
            if checkpoint {
                self.say(t!("{name} is already in this project's assets."));
            }
            return Some(index);
        }
        if checkpoint {
            self.checkpoint();
        }
        let id = stored.id().to_owned();
        let mut stored = stored;
        // 登録したフォルダで、もう名前とタグを付けてあれば、それを持ってくる。
        self.load_tag_index();
        if let Some(tagged) = self.file_tags(path) {
            stored.label = tagged.label;
            stored.tags = tagged.tags;
        }
        let untagged = stored.label.is_none() && stored.tags.is_empty();
        self.assets.push(assets::Asset { name, picture, size, thumb: None, bundled: false, stored: Some(stored) });
        if untagged && self.settings.local_ai.auto {
            self.request_many(vec![local_ai::Target::Asset(id)]);
        }
        Some(self.assets.len() - 1)
    }

    /// 表か裏の柄を 1 つずつ、展開図の大きさの透明な画像に描く（PSD のレイヤー用）。名前は、付けた名前か「番号（種類）」。
    /// 向きは、どちらも表の展開図の向き（裏の型紙では、書くときに左右を裏返す）。隠した柄は、隠したレイヤーにする。
    /// 柄だけに効く調整は、絵に効かせて入れる。マスクは PSD のレイヤーマスクに、グループは PSD のグループにする。
    /// 調整レイヤーは、下の絵に調整を効かせた絵を、同じ不透明度と描画モードのレイヤーとして入れる（Photoshop で開いても同じ見た目）。
    #[cfg(test)]
    fn decal_layers(&self, back: bool) -> Vec<crate::art::DecalLayer> {
        self.decal_layers_in(&self.sheet, [self.custom[0].as_deref(), self.custom[1].as_deref()], None, back)
    }

    /// `decal_layers` と同じ。`sheet` の細かさで描く（書き出し用）。`custom` は、その大きさに合わせた展開図の絵。
    fn decal_layers_in(&self, sheet: &SheetArt, custom: [Option<&[u8]>; 2], zone: Option<&crate::art::BleedZone>, back: bool) -> Vec<crate::art::DecalLayer> {
        use crate::art::{DecalLayer, PsdGroup};
        let (w, h, frame) = (sheet.w, sheet.h, sheet.frame);
        let items: Vec<usize> = (0..self.decals.len()).filter(|&i| self.decals[i].back == back).collect();
        let name_of = |index: usize| match &self.decals[index].layer.name {
            Some(name) => t!("{} ({name})", index + 1),
            None => t!("{} ({})", index + 1, self.decals[index].picture.label()),
        };
        let start_of = |header: usize| {
            let g = &self.decals[header];
            let Picture::Group { open } = g.picture else { unreachable!() };
            DecalLayer { name: name_of(header), image: Vec::new(), visible: !g.layer.hidden, opacity: g.layer.opacity, blend: g.layer.blend, mask: None, group: Some(PsdGroup::Start { open }), clipped: false, fill: 100 }
        };
        let mut out = Vec::new();
        // いま開いているグループ（外側から）。
        let mut open: Vec<usize> = Vec::new();
        for &index in &items {
            let decal = &self.decals[index];
            // このレイヤーの入っているグループのうち、まだ始めていないものを、外側から始める。
            let mut chain = crate::paint::ancestors(&self.decals, index);
            chain.reverse();
            let is_header = matches!(decal.picture, Picture::Group { .. });
            while open.last().is_some_and(|g| !chain.contains(g) && !(is_header && *g == index)) {
                open.pop();
            }
            for g in chain {
                if !open.contains(&g) {
                    out.push(start_of(g));
                    open.push(g);
                }
            }
            let layer = match decal.picture {
                Picture::Group { .. } => {
                    if open.last() != Some(&index) {
                        // 中身のないグループ。
                        out.push(start_of(index));
                    } else {
                        open.pop();
                    }
                    DecalLayer { group: Some(PsdGroup::End), ..DecalLayer::shown(String::new(), Vec::new()) }
                }
                Picture::Adjustment => {
                    // 下の絵。通過でないグループの中なら、いちばん内側のそのグループの中で、下にあるものだけ。
                    let header = crate::paint::ancestors(&self.decals, index).into_iter().find(|&g| self.decals[g].layer.blend != project::Blend::PassThrough);
                    let below: Vec<Placed> = match header {
                        Some(g) => crate::paint::members_of(&self.decals, g).into_iter().filter(|&i| i < index).map(|i| self.decals[i].clone()).collect(),
                        None => self.decals[..index].to_vec(),
                    };
                    let draw = |art: &mut [u8]| paint(&self.surface, &self.template, &below, Marks::default(), back, Canvas::bled(frame, zone, art));
                    let mut image = match (header, back) {
                        (Some(_), _) => {
                            let mut image = vec![0u8; w * h * 4];
                            draw(&mut image);
                            image
                        }
                        (None, false) => compose(sheet, custom[0], false, draw),
                        (None, true) => compose_back(sheet, custom[1], false, draw),
                    };
                    let mut plain = decal.clone();
                    (plain.layer.opacity, plain.layer.fill, plain.layer.blend) = (100, 100, project::Blend::Normal);
                    crate::paint::adjust_below(&plain, &mut image, 1.0, None);
                    DecalLayer { name: name_of(index), image, visible: !decal.layer.hidden, opacity: decal.layer.opacity, blend: decal.layer.blend, mask: None, group: None, clipped: decal.layer.clipped, fill: decal.layer.fill }
                }
                _ => {
                    let mut image = vec![0u8; w * h * 4];
                    let mut shown = decal.clone();
                    // レイヤーの絵は、不透明度、描画モード、マスク、クリップを効かせずに描き、PSD のレイヤーの設定として入れる。
                    (shown.layer.hidden, shown.layer.opacity, shown.layer.fill, shown.layer.blend, shown.layer.depth, shown.layer.clipped, shown.layer.mask) = (false, 100, 100, Default::default(), 0, false, None);
                    paint(&self.surface, &self.template, std::slice::from_ref(&shown), Marks::default(), back, Canvas::bled(frame, zone, &mut image));
                    let mask = decal.layer.mask.as_ref().filter(|m| m.enabled).and_then(|_| crate::paint::paint_mask(&self.surface, &self.template, decal, back, frame));
                    DecalLayer { name: name_of(index), image, visible: !decal.layer.hidden, opacity: decal.layer.opacity, blend: decal.layer.blend, mask, group: None, clipped: decal.layer.clipped, fill: decal.layer.fill }
                }
            };
            out.push(layer);
        }
        for _ in open {
            out.push(DecalLayer { group: Some(PsdGroup::End), ..DecalLayer::shown(String::new(), Vec::new()) });
        }
        out
    }

    /// 型紙の PSD の統合した絵（柄まで重ね、ガイドなし。表の展開図の向き）。
    fn painted(&self, back: bool) -> Vec<u8> {
        self.painted_in(&self.sheet, [self.custom[0].as_deref(), self.custom[1].as_deref()], None, back)
    }

    /// `painted` と同じ。`sheet` の細かさで描く（書き出し用）。
    fn painted_in(&self, sheet: &SheetArt, custom: [Option<&[u8]>; 2], zone: Option<&crate::art::BleedZone>, back: bool) -> Vec<u8> {
        let frame = sheet.frame;
        let draw = |art: &mut [u8]| paint(&self.surface, &self.template, &self.decals, Marks::default(), back, Canvas::bled(frame, zone, art));
        if back { compose_back(sheet, custom[1], false, draw) } else { compose(sheet, custom[0], false, draw) }
    }

    /// レイヤーの欄などに出す、柄の名前。付けた名前がなければ「種類 番号」。
    fn layer_label(&self, index: usize) -> String {
        let decal = &self.decals[index];
        if let Some(name) = &decal.layer.name {
            return name.clone();
        }
        // 調整レイヤーは、調整の名前（Photoshop と同じ）。
        if let (Picture::Adjustment, Some(first)) = (&decal.picture, decal.layer.adjust.first()) {
            return format!("{} {}", layers::adjust_label(first.kind), index + 1);
        }
        // 文字の柄は、文字の 1 行目を名前にする（Photoshop の文字のレイヤーと同じ）。
        if let Picture::Text(art) = &decal.picture {
            let first: String = art.spec.text.lines().next().unwrap_or("").chars().take(20).collect();
            if !first.trim().is_empty() {
                return first;
            }
        }
        // 画像の柄は、素材の名前（見て分かる名前か、ファイルの名前を整えたもの）。
        if let Some(asset) = self.asset_of(&decal.picture) {
            return self.asset_title(asset);
        }
        format!("{} {}", decal.picture.label(), index + 1)
    }

    /// 下の帯に、知らせを 1 行出す。
    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), None));
    }

    /// いまの型の名前と寸法（例: 「差し込み箱　120 × 60 × 160 mm」）。
    fn shape_summary(&self) -> String {
        let d = self.dims;
        let name = SHAPES.iter().find(|(sides, _)| *sides == d.sides).map_or(t!("Structure"), |(_, name)| pakenoba_i18n::tr(name));
        match d.sides {
            IMPORTED => {
                let file = pakenoba_core::dieline::source(d.dieline).map(|s| s.name.clone()).unwrap_or_default();
                let size = [self.template.max[0] - self.template.min[0], self.template.max[1] - self.template.min[1]];
                format!("{file}　{:.0} × {:.0} mm", size[0], size[1])
            }
            PILLOW | PLAIN_PILLOW => format!("{name}　{:.0} × {:.0} mm", d.w, d.h),
            ECMA => {
                let code = pakenoba_core::ecma::Code::from_u32(d.ecma).map(|c| c.name()).unwrap_or_default();
                format!("ECMA {code}　{:.0} × {:.0} × {:.0} mm", d.w, d.d, d.h)
            }
            n if n >= 3 => t!("{name}  side {:.0} × height {:.0} mm", d.w, d.h),
            _ => format!("{name}　{:.0} × {:.0} × {:.0} mm", d.w, d.d, d.h),
        }
    }

    /// 同じ面（表か裏）で、すぐ上（+1）か、すぐ下（-1）に重なっている柄。
    fn neighbor(&self, index: usize, step: isize) -> Option<usize> {
        let back = self.decals.get(index)?.back;
        let same = |i: &usize| self.decals[*i].back == back;
        if step > 0 { (index + 1..self.decals.len()).find(same) } else { (0..index).rev().find(same) }
    }

    /// 組み立てる（1）か、展開図に戻す（0）。
    fn fold_to(&mut self, target: f32) {
        self.animate_to = Some(target);
        if target > 0.5 {
            // 展開図に戻す前の視点があれば、そこへ戻す。
            self.view_to = self.view_before_flat.take();
        } else {
            // 展開図は、印刷面が手前を向く正面から見る（裏の白い面が見えてしまわないように）。
            if self.view_before_flat.is_none() {
                self.view_before_flat = Some((self.yaw, self.pitch));
            }
            self.view_to = Some((0.0, 0.0));
        }
    }

    /// 柄や絵が変わっていたら、箱に貼る画像と、展開図の表示の画像を作り直す。
    fn refresh_art(&mut self, ctx: &egui::Context, rs: Option<&egui_wgpu::RenderState>, shown: Shown) {
        // シリーズのファイルが変わっていれば読み直し、表示枠は、表示データか大きさが変わったら組み直す。
        let t = std::time::Instant::now();
        self.poll_series(false);
        profile::lap("r.series", t);
        let t = std::time::Instant::now();
        self.refresh_info();
        profile::lap("r.info", t);
        let t = std::time::Instant::now();
        // 素材を運んでいる間は、放したら置かれる柄を、仮に足して描く。
        let with_preview: Vec<Placed>;
        let chosen: Vec<usize>;
        // 画像トレースの欄を開いている間は、元の画像の所にプレビューを差し込んで描く。
        let traced = self.trace_preview();
        // ベクターの柄で選んでいるパスは、水色の線で囲んで見せる（保存はしない）。
        let picked = self.path_highlight(traced.as_deref().unwrap_or(&self.decals));
        let base: &[Placed] = picked.as_deref().or(traced.as_deref()).unwrap_or(&self.decals);
        let (decals, marks): (&[Placed], Marks) = match &self.preview {
            Some(preview) => {
                with_preview = base.iter().cloned().chain([preview.clone()]).collect();
                chosen = vec![with_preview.len() - 1];
                (&with_preview, Marks { selected: &chosen, hover: None })
            }
            None => {
                chosen = self.selection();
                (base, Marks { selected: &chosen, hover: None })
            }
        };
        profile::lap("r.prep", t);
        let t = std::time::Instant::now();
        // 色覚の見え方を変えたら、展開図の絵を出し直す（細かい絵も描き直す）。
        let vision = crate::vision::current();
        if self.vision_seen != vision {
            self.vision_seen = vision;
            (self.front_tex_dirty, self.back_tex_dirty) = (true, true);
            self.sharp.changed();
        }
        // 柄をドラッグしている間に別のスレッドで作っていた加工の版ができたら、それで描き直す。
        let [front_maps, back_maps] = finishes::maps_arrived(ctx);
        self.art_dirty |= front_maps;
        self.back_dirty |= back_maps;
        // 加工の版ができるのを待たない（作り直す間は前の版で描き、できたら描き直す。版を作るのに 200ms ほどかかるので）。
        // 書き出しなど、待つべきところは `finish_maps` を使う。
        let live = true;
        if self.art_dirty {
            let (w, h) = (self.sheet.w, self.sheet.h);
            let t = std::time::Instant::now();
            let (mut flat, solid) = compose_split(&self.sheet, false, self.custom[0].as_deref(), self.show_guides, |art| {
                let t = std::time::Instant::now();
                paint(&self.surface, &self.template, decals, marks, false, Canvas::sheet(w, h, art));
                profile::lap("c.paint", t);
            });
            profile::lap("c.split", t);
            let t = std::time::Instant::now();
            let foil = self.finish_maps_live(false, live);
            if let Some(maps) = &foil {
                self.overlay_finishes(&mut flat, maps);
            }
            profile::lap("c.finish", t);
            self.front_rgba = flat;
            let t = std::time::Instant::now();
            if let Some(rs) = rs {
                let renderer = self.renderer.get_or_insert_with(|| BoxRenderer::new(rs));
                renderer.set_art(rs, false, w, h, solid.as_deref().unwrap_or(&self.front_rgba));
                renderer.set_finish(rs, false, w, h, foil.as_deref());
            }
            profile::lap("c.upload", t);
            self.art_dirty = false;
            self.front_tex_dirty = true;
            self.sharp.changed();
            // 裏は、裏に柄があるとき（と、なくなった直後）だけ作り直す。表の柄を動かす間の負荷を増やさない。
            let has_back = decals.iter().any(|decal| decal.back);
            if has_back || self.back_has_decals {
                self.back_dirty = true;
            }
        }
        if self.back_dirty {
            let (w, h) = (self.sheet.w, self.sheet.h);
            let (mut flat, solid) = compose_split(&self.sheet, true, self.custom[1].as_deref(), self.show_guides, |art| paint(&self.surface, &self.template, decals, marks, true, Canvas::sheet(w, h, art)));
            let foil = self.finish_maps_live(true, live);
            if let Some(maps) = &foil {
                self.overlay_finishes(&mut flat, maps);
            }
            self.back_rgba = flat;
            if let Some(rs) = rs {
                let renderer = self.renderer.get_or_insert_with(|| BoxRenderer::new(rs));
                renderer.set_art(rs, true, w, h, solid.as_deref().unwrap_or(&self.back_rgba));
                renderer.set_finish(rs, true, w, h, foil.as_deref());
            }
            self.back_has_decals = decals.iter().any(|decal| decal.back);
            self.back_dirty = false;
            self.back_tex_dirty = true;
            self.sharp.changed();
        }
        profile::lap("r.compose", t);
        let t = std::time::Instant::now();
        // 展開図の表示の画像は、その表示を出しているときだけ作る（柄を動かす間の負荷を抑える）。
        if shown.front && self.front_tex_dirty {
            self.front_tex = Some(views::texture(ctx, "sheet-front", self.sheet.w, self.sheet.h, &self.front_rgba));
            self.front_tex_dirty = false;
        }
        if shown.back && self.back_tex_dirty {
            self.back_tex = Some(views::texture(ctx, "sheet-back", self.sheet.w, self.sheet.h, &self.back_rgba));
            self.back_tex_dirty = false;
        }
        // 手を止めたら、細かい絵に描き直す（動かしている間は、軽い細かさのまま）。別のスレッドで描く。
        if self.preview.is_none() && self.sharp.due(ctx) {
            let t = std::time::Instant::now();
            let job = self.start_sharp(decals, marks, ctx.input(|i| i.max_texture_side));
            self.sharp.job = job;
            profile::lap("s.start", t);
        }
        self.finish_sharp(ctx, rs);
        // 細かい絵は、何回かに分けて GPU へ送る。
        if let (Some(rs), Some(renderer)) = (rs, self.renderer.as_mut())
            && renderer.pump(rs)
        {
            ctx.request_repaint();
        }
        profile::lap("r.tex_sharp", t);
    }

    /// 工程を移ったら、視点を、その工程のものに切り替える。
    fn switch_camera(&mut self) {
        if self.cam_owner == self.workspace {
            return;
        }
        // 表示の工程は、デザインの工程と同じ視点を使う（同じ箱の絵柄を見るので）。
        let slot = |w: Workspace| [Workspace::Shape, Workspace::Design, Workspace::Output, Workspace::Info].iter().position(|x| *x == w).map_or(0, |i| if i == 3 { 1 } else { i });
        self.cams[slot(self.cam_owner)] = (self.yaw, self.pitch, self.zoom);
        // 型の工程は、いつも決まった斜めの向きから見る（前の工程の向きに引きずられると、上下が分かりにくい）。
        self.cams[0] = (SHAPE_VIEW.0, SHAPE_VIEW.1, 1.0);
        (self.yaw, self.pitch, self.zoom) = self.cams[slot(self.workspace)];
        self.cam_owner = self.workspace;
        self.view_to = None;
        self.view_before_flat = None;
    }

    /// キーの割り当て。文字を打っている間は効かせない。
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (plain, command, shift, pressed) = ctx.input(|i| {
            let pressed = [egui::Key::V, egui::Key::E, egui::Key::T, egui::Key::U, egui::Key::H, egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num0, egui::Key::Z, egui::Key::Y, egui::Key::Delete, egui::Key::Backspace, egui::Key::A, egui::Key::Escape].map(|key| i.key_pressed(key));
            (i.modifiers.is_none(), i.modifiers.command, i.modifiers.shift, pressed)
        });
        let [v, e, t, u, h, one, two, three, four, zero, z, y, delete, backspace, a, escape] = pressed;
        if command && zero {
            // Ctrl+0: 全体を表示。
            self.fit_view();
        }
        // Ctrl+Alt+1、2、3、4 で、型、デザイン、表示、出力の工程へ（Lightroom Classic のモジュールの切り替えと同じ形）。
        let alt = ctx.input(|i| i.modifiers.alt);
        if command && alt {
            for (pressed, workspace) in [(one, Workspace::Shape), (two, Workspace::Design), (three, Workspace::Info), (four, Workspace::Output)] {
                if pressed {
                    self.go_to(workspace);
                }
            }
        }
        // Ctrl+Z で元に戻す。Ctrl+Shift+Z か Ctrl+Y で、やり直す。
        if command && ((z && shift) || y) {
            self.redo();
        } else if command && z {
            self.undo();
        }
        if plain && (delete || backspace) && self.workspace == Workspace::Design {
            // 調整の行を選んでいれば、その調整だけを消す。
            match self.adjust_focus.filter(|(i, k)| self.selected == Some(*i) && *k < self.decals[*i].layer.adjust.len() && crate::paint::is_artwork(&self.decals[*i].picture)) {
                Some((i, k)) => self.remove_adjustment(i, k),
                None => match self.focused_effect() {
                    Some((i, e)) => self.remove_effect(i, e),
                    None => self.cmd_delete(),
                },
            }
        }
        // Ctrl+C でレイヤーを取り、Ctrl+V で貼る（タブをまたいでも）。
        let (copy, paste) = ctx.input(|i| {
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy)) || (i.modifiers.command && i.key_pressed(egui::Key::C));
            let paste = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))) || (command && v);
            (copy, paste)
        });
        if copy && self.workspace == Workspace::Design && !self.selection().is_empty() {
            let n = self.copy_layers();
            // OS のクリップボードにも印を入れる（Ctrl+V の貼り付けの知らせが届くように）。
            ctx.copy_text(format!("pakenoba: {n} layer(s)"));
            self.say(t!("Copied {n} layer(s). Paste with Ctrl+V, here or in another tab."));
        }
        if paste && matches!(self.workspace, Workspace::Design | Workspace::Info) && self.clip.is_some() {
            self.paste_layers();
        }
        // Ctrl+E で、選んでいる柄を外のアプリで直す。
        if command && e && self.workspace == Workspace::Design {
            self.edit_selected();
        }
        // Ctrl+A ですべての柄を選び、Esc で選ぶのをやめる。
        if command && a && self.workspace == Workspace::Design {
            self.select_all();
        }
        // Ctrl+G でグループにし、Ctrl+Shift+G でグループを解く（Photoshop と同じ）。
        let (g, b) = ctx.input(|i| (i.key_pressed(egui::Key::G), i.key_pressed(egui::Key::B)));
        if command && g && self.workspace == Workspace::Design {
            if alt {
                // Ctrl+Alt+G で、クリッピングマスクを作る・外す（Photoshop と同じ）。
                if let Some(index) = self.selected {
                    self.cmd_clip(index);
                }
            } else if shift {
                let header = self.selected.and_then(|i| if matches!(self.decals.get(i).map(|d| &d.picture), Some(Picture::Group { .. })) { Some(i) } else { crate::paint::group_of(&self.decals, i) });
                if let Some(header) = header {
                    self.cmd_ungroup(header);
                }
            } else {
                self.cmd_group();
            }
        }
        // B で、マスクを筆で描く（選んでいる柄にマスクがあるとき）。
        if plain && b && self.workspace == Workspace::Design {
            self.toggle_brush();
        }
        if plain && escape && self.workspace == Workspace::Design && self.carry.is_none() {
            // パスを選んでいれば、まずパスの選択だけを外す。
            if self.path_pick.take().is_some() {
                (self.art_dirty, self.back_dirty) = (true, true);
            } else {
                self.select_only(None);
            }
        }
        if !plain || self.workspace != Workspace::Design {
            return;
        }
        if v {
            self.tool = Tool::Select;
        }
        if h {
            self.tool = Tool::Hand;
        }
        if t {
            self.tool = Tool::Text;
        }
        if u {
            self.tool = Tool::Shape;
        }
        for (pressed, view) in [(one, View::Solid), (two, View::Front), (three, View::Back)] {
            if pressed {
                self.shown.solo(view);
            }
        }
    }
}

impl eframe::App for App {
    /// ふつうに終わるとき。落ちたときの控えを消す。
    fn on_exit(&mut self) {
        self.finish_all_tabs();
        self.updates_exit();
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let started = std::time::Instant::now();
        self.ui_frame(ui, frame);
        profile::lap("frame", started);
        profile::frame_end();
    }
}

/// 重さの調べ（PAKENOBA_PROFILE=1 のときだけ。60 フレームごとに、区間ごとの平均と最大の ms を、標準エラーと profile.log に出す）。
pub(crate) mod profile {
    use std::collections::BTreeMap;
    use std::sync::{LazyLock, Mutex};
    use std::time::Instant;

    use std::sync::atomic::{AtomicBool, Ordering};

    /// 記録するか（PAKENOBA_PROFILE があるとき、または「ヘルプ → 動作の重さを記録する」）。
    static ON: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(std::env::var_os("PAKENOBA_PROFILE").is_some()));

    pub fn on() -> bool {
        ON.load(Ordering::Relaxed)
    }

    pub fn set(on: bool) {
        ON.store(on, Ordering::Relaxed);
    }

    /// 記録のファイル。
    pub fn log_path() -> Option<std::path::PathBuf> {
        crate::app::settings::data_dir().map(|d| d.join("profile.log"))
    }
    /// フレームの数と、区間ごとの（合計、最大）。
    type Laps = (u32, BTreeMap<&'static str, (f64, f64)>);
    static LAPS: LazyLock<Mutex<Laps>> = LazyLock::new(|| Mutex::new((0, BTreeMap::new())));

    pub fn lap(name: &'static str, since: Instant) {
        if !on() {
            return;
        }
        let ms = since.elapsed().as_secs_f64() * 1000.0;
        let mut laps = LAPS.lock().unwrap_or_else(|e| e.into_inner());
        let entry = laps.1.entry(name).or_insert((0.0, 0.0));
        entry.0 += ms;
        entry.1 = entry.1.max(ms);
    }

    pub fn frame_end() {
        if !on() {
            return;
        }
        let mut laps = LAPS.lock().unwrap_or_else(|e| e.into_inner());
        laps.0 += 1;
        if laps.0 >= 60 {
            let n = f64::from(laps.0);
            let line: Vec<String> = laps.1.iter().map(|(k, (sum, max))| format!("{k} {:.1}/{:.1}", sum / n, max)).collect();
            // Windows では窓のアプリに標準エラーがないので、ファイルにも書く（使う人のデータのフォルダの profile.log）。
            let text = format!("[profile] {}\n", line.join("  "));
            eprint!("{text}");
            if let Some(path) = log_path() {
                use std::io::Write;
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                    let _ = file.write_all(text.as_bytes());
                }
            }
            *laps = (0, BTreeMap::new());
        }
    }
}

impl App {
    fn ui_frame(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // 画面の大きさ（設定）。egui のキーでの拡大は止めてあるので、ここだけで決まる。
        let zoom = f32::from(self.settings.ui_scale) / 100.0;
        if (ui.ctx().zoom_factor() - zoom).abs() > 1e-3 {
            ui.ctx().set_zoom_factor(zoom);
        }
        // 起動した直後は、ウィンドウが出る前に色を決めても、タイトルバーが白いまま残ることがある。
        // 出てから少しのあいだに、もう一度暗い色を頼む（Windows では、タイトルバーの描き直しも頼まれる）。
        if self.title_theme_frames < 30 {
            self.title_theme_frames += 1;
            if matches!(self.title_theme_frames, 2 | 30) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            }
            ui.ctx().request_repaint();
        }
        // MCP から届いた依頼を、画面と同じコマンドの入口から実行する。
        if !self.bridge_started {
            self.bridge_started = true;
            if self.settings.mcp_window {
                self.set_mcp_window(ui.ctx(), true);
            }
        }
        // 画面が前に出たら、MCP のつなぐ先をこの画面にする（パケノバを 2 つ以上動かしているとき）。
        let focused = ui.ctx().input(|i| i.viewport().focused.unwrap_or(false));
        if focused && !self.window_focused
            && let Some(bridge) = &self.bridge
        {
            bridge.focused();
        }
        self.window_focused = focused;
        self.run_bridge_jobs();
        self.usage_frame(ui.ctx());
        self.ecma_gallery_window(ui.ctx());
        self.updates_frame(ui.ctx());
        // お客さんが開け閉めするアニメーション。約 0.6 秒（フタが開いてから、内側のフラップが開く）。
        for which in 0..2 {
            let Some(target) = self.open_to[which] else { continue };
            let step = ui.input(|i| i.stable_dt).min(0.05) / 0.6;
            if (target - self.open[which]).abs() <= step {
                self.open[which] = target;
                self.open_to[which] = None;
            } else {
                self.open[which] += step * (target - self.open[which]).signum();
                ui.ctx().request_repaint();
            }
        }
        // 視点のアニメーション。近いほうの回り方で、行き先へなめらかに寄せる。
        if let Some((yaw, pitch)) = self.view_to {
            let turn = (yaw - self.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            let rise = views::wrap_angle(pitch - self.pitch);
            if turn.abs() < 0.002 && rise.abs() < 0.002 {
                (self.yaw, self.pitch) = (yaw, pitch);
                self.view_to = None;
            } else {
                let step = (ui.input(|i| i.stable_dt).min(0.05) * 12.0).min(1.0);
                self.yaw += turn * step;
                self.pitch += rise * step;
                ui.ctx().request_repaint();
            }
        }
        // 組み立てのアニメーション。全体で約 1 秒。
        if let Some(target) = self.animate_to {
            let step = ui.input(|i| i.stable_dt).min(0.05) / 1.0;
            if (target - self.fold).abs() <= step {
                self.fold = target;
                self.animate_to = None;
            } else {
                self.fold += step * (target - self.fold).signum();
                ui.ctx().request_repaint();
            }
        }

        self.splash(ui.ctx());
        // 全画面ののぞき込み。ほかの欄は出さない。
        self.settle_peek();
        if self.peek.full {
            self.peek_full_screen(ui, frame);
            return;
        }

        let dropped: Vec<PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for path in &dropped {
            // 案件のファイルは開く。画像（PNG、JPEG、PSD、SVG）は柄として置く。
            // ただし、パケノバが書き出した型紙の PSD（ガイドのレイヤーがある）は、展開図まるごとの絵として読む。
            let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
            let dieline = ext.as_deref() == Some("psd") && std::fs::read(path).is_ok_and(|bytes| crate::art::psd_is_dieline(&bytes));
            if ext.as_deref() == Some(project::EXTENSION) {
                self.request_open(Some(path.clone()));
            } else if matches!(ext.as_deref(), Some("dxf" | "ai" | "pdf")) {
                // 型の線のファイルと、印刷用の版下（PDF、.ai）は、型として読み込む。
                self.open_dieline(path);
            } else if dieline || !is_image(path) {
                self.open_psd(path);
            } else if self.library.open {
                // 「素材」の画面では、箱がないので、取り込むだけ。
                if self.import_image(path, true).is_some() {
                    self.say(t!("Imported {} into this project's assets.", path.display()));
                }
            } else {
                self.add_image(path);
            }
        }

        let t = std::time::Instant::now();
        if let Some(tab) = self.duplicate_to.take() {
            self.duplicate_to_tab(tab);
        }
        self.layout_frame(&ui.ctx().clone());
        self.layers_frame();
        profile::lap("layers_frame", t);
        // 数値の欄から手を離したら、ひと続きの変更は終わり。
        if !ui.input(|i| i.pointer.any_down()) && !ui.ctx().egui_wants_keyboard_input() {
            self.editing = false;
        }
        self.file_frame(ui.ctx());
        self.recovery_frame(ui.ctx());
        self.file_shortcuts(ui.ctx());
        self.tab_shortcuts(ui.ctx());
        self.shortcuts(ui.ctx());
        self.menu_bar(ui);
        self.top_bar(ui);
        self.run_file_action(ui.ctx());
        self.run_replace();
        self.switch_camera();
        self.status_bar(ui);
        self.confirm_shape(ui.ctx());
        self.dieline_window(ui.ctx());
        self.poll_tags(ui.ctx());
        self.local_ai_window(ui.ctx());
        self.file_dialogs(ui.ctx());
        self.recovery_dialog(ui.ctx());
        self.movie_frame(ui.ctx());
        self.movie_preview_frame(ui.ctx());
        self.poll_export(ui.ctx());
        self.poll_pack(ui.ctx());
        self.poll_edits(ui.ctx());
        self.poll_vectorize(ui.ctx());
        if !self.home && !self.library.open {
            self.trace_window(ui.ctx());
        }
        self.poll_agent();
        if !self.home && !self.library.open {
            self.agent_panel(ui);
        }
        self.key_window(ui.ctx());
        let t = std::time::Instant::now();
        self.adopt_new_layers();
        profile::lap("adopt", t);
        let t = std::time::Instant::now();
        self.settle_history();
        profile::lap("history", t);
        self.poll_imagegen(ui.ctx());
        if self.home {
            self.home_screen(ui);
            self.settle_hover(ui.ctx());
            return;
        }
        if self.library.open {
            self.library_screen(ui);
            self.rebuild_if_needed();
            self.settle_hover(ui.ctx());
            return;
        }
        match self.workspace {
            Workspace::Shape => {
                self.shape_list(ui);
                self.shape_settings(ui);
            }
            Workspace::Design => {
                self.options_bar(ui);
                self.tool_strip(ui);
            }
            Workspace::Info => {}
            Workspace::Output => {
                self.output_list(ui);
                self.output_settings(ui);
            }
        }
        let t = std::time::Instant::now();
        self.rebuild_if_needed();
        profile::lap("rebuild", t);
        let t = std::time::Instant::now();
        if matches!(self.workspace, Workspace::Design | Workspace::Info) {
            // 素材、立体と展開図、プロパティ、レイヤー、作業の履歴、エージェントは、組み替えられるパネル（dock.rs）。
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.dock_area(ui, frame));
        } else {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.views(ui, frame));
        }
        profile::lap("panels", t);
        self.settle_hover(ui.ctx());
    }
}
