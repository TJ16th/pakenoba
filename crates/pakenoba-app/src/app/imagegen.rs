//! 画像の生成（GPT Image）。パケノバから OpenAI の画像の編集を呼び、平らな並べ絵に描かせ、候補から選んで面へ貼る。
//!
//! - 送るのは、平らな並べ絵（aigen.rs）の layout.png（いまの絵から）か guide.png（白紙から）と、mask.png、指示文。
//!   形はパケノバが決め、AI には面の中の絵だけを描かせる。戻すときも面の中だけを使う（マスクの外が変わっても気にしない）。
//! - キーは、エージェントの欄の OpenAI のキーと同じもの（OS の鍵の保管庫か、環境変数 OPENAI_API_KEY）。
//! - API とのやりとりは別のスレッド。届いた候補は、並べ絵と同じフォルダに candidate-1.png のように残す。
//! - 貼るのは、窓で選んだときだけ（元に戻せる）。料金は、キーの持ち主の OpenAI のアカウントにかかる。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use eframe::egui;
use pakenoba_i18n::t;
use serde_json::Value;

use super::App;

/// 選べるモデル（はじめのものが既定）。
pub(super) const MODELS: [&str; 4] = ["gpt-image-2", "gpt-image-2.6-flare", "gpt-image-2.6-sunburst", "gpt-image-2.5-flare"];
const QUALITIES: [&str; 3] = ["low", "medium", "high"];
const URL: &str = "https://api.openai.com/v1/images/edits";
/// 一度に頼む候補の数の上限。
const MAX_COUNT: u8 = 4;

/// API へ送る口（キー、multipart の本文とその Content-Type）。試験では、決まった答えを返すものに差し替える。
pub(super) type Send = Box<SendFn>;
pub(super) type SendFn = dyn Fn(&str, Vec<u8>, String) -> Result<Value, String> + std::marker::Send;

/// 頼む中身。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Options {
    pub model: String,
    pub quality: usize,
    pub count: u8,
    /// 白紙（下絵）から描かせる。偽なら、いまの絵に描き足させる。
    pub blank: bool,
    pub design: String,
}

impl Default for Options {
    fn default() -> Self {
        Options { model: MODELS[0].to_owned(), quality: 1, count: 2, blank: true, design: String::new() }
    }
}

/// これまでに作った絵の一覧に出す数。
const PAST_MAX: usize = 60;

/// これまでに作った絵 1 枚（生成した候補か、並べ絵のフォルダに置いた絵）と、その並びの layout.json。
pub(super) struct Past {
    path: PathBuf,
    layout: PathBuf,
    texture: Option<egui::TextureHandle>,
}

/// 届いた候補 1 枚。
pub(super) struct Candidate {
    pub path: PathBuf,
    texture: Option<egui::TextureHandle>,
}

struct Job {
    rx: Receiver<Result<Vec<PathBuf>, String>>,
    started: Instant,
}

/// 窓の状態（タブをまたいで 1 つ）。
#[derive(Default)]
pub(super) struct ImageGen {
    pub options: Options,
    job: Option<Job>,
    /// いまの候補の入ったフォルダ（layout.json もここ）。
    pub folder: Option<PathBuf>,
    pub candidates: Vec<Candidate>,
    pub(super) error: Option<String>,
    /// 最後に貼った候補。
    pub(super) applied: Option<usize>,
    /// これまでに作った絵（窓を開いたときと、作り終えたときに探す）。
    past: Option<Vec<Past>>,
    /// 試験で差し替える口。
    pub send: Option<Send>,
}

/// multipart/form-data の 1 項目。
enum Part<'a> {
    Text(&'a str),
    Png(&'a [u8]),
}

/// multipart/form-data の本文と、Content-Type。
fn multipart(fields: &[(&str, Part)]) -> (Vec<u8>, String) {
    let boundary = format!("pakenoba-{:016x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64));
    let mut body = Vec::new();
    for (name, part) in fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match part {
            Part::Text(text) => {
                body.extend_from_slice(format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes());
                body.extend_from_slice(text.as_bytes());
            }
            Part::Png(bytes) => {
                body.extend_from_slice(format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{name}.png\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
                body.extend_from_slice(bytes);
            }
        }
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={boundary}"))
}

/// base64 をほどく（空白と改行は飛ばす）。
fn unbase64(text: &str) -> Result<Vec<u8>, String> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        if c == b'=' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        let v = value(c).ok_or_else(|| t!("The image in the answer could not be decoded").to_owned())?;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// 本当の API へ送る。
fn http(key: &str, body: Vec<u8>, content_type: String) -> Result<Value, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(600))).build().into();
    // 試験や、組織の中継のために、宛先を環境変数で差し替えられる。
    let url = std::env::var("PAKENOBA_OPENAI_IMAGES_URL").unwrap_or_else(|_| URL.to_owned());
    let mut response = agent.post(&url).header("authorization", format!("Bearer {key}")).header("content-type", content_type).send(&body[..]).map_err(|e| t!("Could not reach the API: {e}"))?;
    let status = response.status().as_u16();
    let text = response.body_mut().with_config().limit(256 << 20).read_to_string().map_err(|e| t!("Could not read the answer: {e}"))?;
    let value: Value = serde_json::from_str(&text).map_err(|_| t!("The answer was not JSON (status {status})"))?;
    if status >= 400 {
        let message = value.pointer("/error/message").and_then(Value::as_str).unwrap_or(&text);
        return Err(t!("The API returned an error ({status}): {message}"));
    }
    Ok(value)
}

/// いまの絵から描くときに、指示文の頭に足す文（英語。画像生成モデルは英語の指示がいちばん効く）。
const KEEP_CURRENT: &str = "This image already has the package's current artwork on its faces. Start from it: keep its layout, colors, logos, text and main motifs where they are, and change or add only what is described below. Keep everything outside the faces plain white.";

/// 頼んで、届いた候補を `dir` に保存する。
fn generate(send: &SendFn, key: &str, dir: &Path, options: &Options, prompt: &str, size: [usize; 2]) -> Result<Vec<PathBuf>, String> {
    let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| t!("Could not read {}: {e}", dir.join(name).display()));
    let image = read(if options.blank { "guide.png" } else { "layout.png" })?;
    let mask = read("mask.png")?;
    let (n, size) = (options.count.clamp(1, MAX_COUNT).to_string(), format!("{}x{}", size[0], size[1]));
    // いまの絵から描くときは、マスクを送らない（マスクの透明な所＝面の中は、元の絵を見ずに描き直されてしまい、
    // 白紙から描くのと変わらなくなる）。かわりに、指示文の頭で、元の絵を残して描き足すよう頼む。
    let prompt = if options.blank { prompt.to_owned() } else { format!("{KEEP_CURRENT}\n\n{prompt}") };
    let mut fields = vec![("model", Part::Text(&options.model)), ("prompt", Part::Text(&prompt)), ("n", Part::Text(&n)), ("size", Part::Text(&size)), ("quality", Part::Text(QUALITIES[options.quality.min(2)])), ("image", Part::Png(&image))];
    if options.blank {
        fields.push(("mask", Part::Png(&mask)));
    }
    let (body, content_type) = multipart(&fields);
    let answer = send(key, body, content_type)?;
    let list = answer["data"].as_array().filter(|l| !l.is_empty()).ok_or_else(|| t!("The answer had no image").to_owned())?;
    let mut files = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let Some(b64) = item["b64_json"].as_str() else { continue };
        let bytes = unbase64(b64)?;
        let path = dir.join(format!("candidate-{}.png", i + 1));
        std::fs::write(&path, bytes).map_err(|e| t!("Could not write {}: {e}", path.display()))?;
        files.push(path);
    }
    if files.is_empty() {
        return Err(t!("The answer had no image").to_owned());
    }
    Ok(files)
}

/// 候補の小さな絵（長い辺 `px` 画素）。
fn thumbnail(path: &Path, px: usize) -> Option<egui::ColorImage> {
    let (w, h, rgba) = super::aigen::read_image(path).ok()?;
    let scale = (px as f32 / w.max(h) as f32).min(1.0);
    let (tw, th) = (((w as f32 * scale) as usize).max(1), ((h as f32 * scale) as usize).max(1));
    let mut out = vec![0u8; tw * th * 4];
    for y in 0..th {
        for x in 0..tw {
            let (sx, sy) = ((x * w / tw).min(w - 1), (y * h / th).min(h - 1));
            out[(y * tw + x) * 4..][..4].copy_from_slice(&rgba[(sy * w + sx) * 4..][..4]);
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([tw, th], &out))
}

impl App {
    /// 候補を書く場所: 保存した案件なら、その隣の「案件名_ai」の中。まだなら、パケノバのデータのフォルダの中。
    fn imagegen_folder(&self) -> Option<PathBuf> {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        Some(self.imagegen_root()?.join(stamp))
    }

    /// 生成した絵を置く場所の、いちばん上のフォルダ（「案件名_ai」か、パケノバのデータのフォルダの ai）。
    fn imagegen_root(&self) -> Option<PathBuf> {
        let base = match self.file.path.as_deref() {
            Some(path) => {
                let stem = path.file_stem().map_or_else(|| "PAKENOBA".to_owned(), |s| s.to_string_lossy().into_owned());
                path.parent()?.join(format!("{stem}_ai"))
            }
            None => super::settings::data_dir()?.join("ai"),
        };
        Some(base)
    }

    /// これまでに作った絵を探し直す（この案件の生成のフォルダと、最後に書き出した並べ絵のフォルダ）。
    /// layout.json のあるフォルダの PNG のうち、書き出した下絵（layout、guide、mask）でないもの。新しい順。
    fn find_past_images(&mut self) {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(root) = self.imagegen_root()
            && let Ok(list) = std::fs::read_dir(&root)
        {
            dirs.extend(list.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
        if let Some((dir, _)) = &self.last_layout
            && !dirs.contains(dir)
        {
            dirs.push(dir.clone());
        }
        let mut found: Vec<(std::time::SystemTime, PathBuf, PathBuf)> = Vec::new();
        for dir in dirs {
            let layout = dir.join("layout.json");
            if !layout.is_file() {
                continue;
            }
            let Ok(list) = std::fs::read_dir(&dir) else { continue };
            for path in list.flatten().map(|e| e.path()) {
                let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                let picture = [".png", ".jpg", ".jpeg"].iter().any(|ext| name.ends_with(ext));
                if !picture || ["layout.png", "guide.png", "mask.png"].contains(&name.as_str()) {
                    continue;
                }
                let at = path.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                found.push((at, path, layout.clone()));
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        self.imagegen.past = Some(found.into_iter().take(PAST_MAX).map(|(_, path, layout)| Past { path, layout, texture: None }).collect());
    }

    /// 生成を始める。
    pub(super) fn start_imagegen(&mut self) {
        if self.imagegen.job.is_some() {
            return;
        }
        let options = self.imagegen.options.clone();
        if options.design.trim().is_empty() {
            self.imagegen.error = Some(t!("Describe the design first.").to_owned());
            return;
        }
        let Some(key) = super::agent::openai_key() else {
            self.ask_openai_key();
            return;
        };
        let Some(dir) = self.imagegen_folder() else {
            self.imagegen.error = Some(t!("Could not find a folder to keep the images in").to_owned());
            return;
        };
        // GPT Image の出せる大きさ: 1024 x 1024、1536 x 1024、1024 x 1536。
        let square = self.layout_spec(1536).1 == "1:1";
        let exported = match self.export_ai_layout(&dir, if square { 1024 } else { 1536 }, &options.design) {
            Ok(out) => out,
            Err(e) => {
                self.imagegen.error = Some(e);
                return;
            }
        };
        self.track("ai_used", serde_json::json!({ "feature": "image_gen", "provider": "openai", "model": options.model }));
        let send: Send = self.imagegen.send.take().unwrap_or_else(|| Box::new(http));
        let (tx, rx) = channel();
        let folder = dir.clone();
        std::thread::spawn(move || {
            let result = generate(&*send, &key, &folder, &options, &exported.prompt, exported.size);
            let _ = tx.send(result);
        });
        self.imagegen.job = Some(Job { rx, started: Instant::now() });
        self.imagegen.folder = Some(dir);
        self.imagegen.candidates.clear();
        self.imagegen.error = None;
        self.imagegen.applied = None;
    }

    /// 届いた答えを受け取る。
    pub(super) fn poll_imagegen(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.imagegen.job else { return };
        match job.rx.try_recv() {
            Ok(result) => {
                self.imagegen.job = None;
                match result {
                    Ok(files) => {
                        let count = files.len();
                        self.imagegen.candidates = files.into_iter().map(|path| Candidate { path, texture: None }).collect();
                        // これまでの絵の一覧にも入れる（次に窓を描くときに探し直す）。
                        self.imagegen.past = None;
                        self.say(t!("{count} image(s) arrived. Pick one to put on the faces."));
                    }
                    Err(e) => self.imagegen.error = Some(e),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(250)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.imagegen.job = None;
                self.imagegen.error = Some(t!("The request stopped unexpectedly").to_owned());
            }
        }
    }

    /// 候補 `index` を面へ貼る。
    pub(super) fn apply_candidate(&mut self, index: usize) {
        let (Some(folder), Some(candidate)) = (self.imagegen.folder.clone(), self.imagegen.candidates.get(index)) else { return };
        let path = candidate.path.clone();
        self.apply_ai_layout_later(&path, Some(&folder.join("layout.json")), super::aigen::LayoutThen::Candidate(index));
    }

    /// デザインの工程の「生成AI」パネルの中身: GPT Image で生成、これまでに作った絵、ほかの生成AIとのやりとり。
    pub(super) fn genai_body(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        if self.imagegen.past.is_none() {
            self.find_past_images();
        }
        egui::ScrollArea::vertical().id_salt("genai-panel").auto_shrink([false, false]).show(ui, |ui| {
            // 中身を欄の幅で折り返す（横に広がって、右が切れないように）。
            ui.set_max_width(ui.available_width());
            egui::CollapsingHeader::new(egui::RichText::new(t!("Generate with GPT Image")).strong()).id_salt("genai-gpt").default_open(true).show(ui, |ui| {
                ui.label(t!("Sends the flat layout of the faces to OpenAI and has GPT Image paint the artwork. Only the faces are taken back, so the shape stays as it is. Usage is charged to the OpenAI account of the key."));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if super::agent::openai_key().is_some() {
                        ui.label(egui::RichText::new(t!("OpenAI API key: saved")).color(super::theme::MUTED));
                        if ui.small_button(t!("Change…")).clicked() {
                            action = Some(Action::Key);
                        }
                    } else {
                        ui.colored_label(super::theme::WARN, t!("No OpenAI API key yet."));
                        if ui.button(t!("Enter the API key…")).clicked() {
                            action = Some(Action::Key);
                        }
                    }
                });
                ui.add_space(6.0);
                ui.label(egui::RichText::new(t!("Design")).color(super::theme::MUTED));
                ui.add(egui::TextEdit::multiline(&mut self.imagegen.options.design).desired_rows(3).desired_width(ui.available_width()).hint_text(t!("e.g. Kraft paper look, a hand-drawn green tea leaf on the front, the brand name MIDORI in a simple serif")));
                ui.small(egui::RichText::new(t!("English works best, but any language is fine. Keep text on the box short; small text is better put in with the info blocks.")).color(super::theme::FAINT));
                ui.add_space(4.0);
                egui::Grid::new("imagegen-options").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label(t!("Start from"));
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.imagegen.options.blank, true, t!("Blank faces"));
                        ui.radio_value(&mut self.imagegen.options.blank, false, t!("The current artwork"));
                    });
                    ui.end_row();
                    ui.label(t!("Model"));
                    egui::ComboBox::from_id_salt("imagegen-model").selected_text(self.imagegen.options.model.clone()).show_ui(ui, |ui| {
                        for model in MODELS {
                            ui.selectable_value(&mut self.imagegen.options.model, model.to_owned(), model);
                        }
                    });
                    ui.end_row();
                    ui.label(t!("Quality"));
                    ui.horizontal(|ui| {
                        for (i, name) in [t!("Low"), t!("Medium"), t!("High")].into_iter().enumerate() {
                            ui.radio_value(&mut self.imagegen.options.quality, i, name);
                        }
                    });
                    ui.end_row();
                    ui.label(t!("Number of images"));
                    ui.add(egui::DragValue::new(&mut self.imagegen.options.count).range(1..=MAX_COUNT));
                    ui.end_row();
                });
                ui.add_space(6.0);
                let busy = self.imagegen.job.is_some();
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, egui::Button::new(t!("Generate")).min_size(egui::vec2(96.0, 26.0))).clicked() {
                        action = Some(Action::Generate);
                    }
                    if let Some(job) = &self.imagegen.job {
                        ui.spinner();
                        ui.label(t!("Generating… {} s (usually under a minute or two)", job.started.elapsed().as_secs()));
                    }
                });
                if let Some(e) = &self.imagegen.error {
                    ui.colored_label(super::theme::BAD, e);
                }
                if !self.imagegen.candidates.is_empty() {
                    ui.separator();
                    ui.label(t!("Pick an image to put on the faces. You can try another one; each is undone with Ctrl+Z."));
                    let applied = self.imagegen.applied;
                    ui.horizontal_wrapped(|ui| {
                        for (i, candidate) in self.imagegen.candidates.iter_mut().enumerate() {
                            if candidate.texture.is_none() {
                                candidate.texture = thumbnail(&candidate.path, 320).map(|img| ui.ctx().load_texture(format!("imagegen-{}", candidate.path.display()), img, egui::TextureOptions::LINEAR));
                            }
                            ui.vertical(|ui| {
                                if let Some(tex) = &candidate.texture {
                                    let size = tex.size_vec2();
                                    let scale = ((ui.available_width() - 8.0).clamp(120.0, 260.0)) / size.x.max(size.y);
                                    let response = ui.add(egui::Image::new(tex).fit_to_exact_size(size * scale).sense(egui::Sense::click())).on_hover_text(candidate.path.display().to_string());
                                    if response.clicked() {
                                        action = Some(Action::Apply(i));
                                    }
                                }
                                let label = if applied == Some(i) { t!("On the faces") } else { t!("Put on the faces") };
                                if ui.add_enabled(applied != Some(i), egui::Button::new(label)).clicked() {
                                    action = Some(Action::Apply(i));
                                }
                            });
                        }
                    });
                    if let Some(folder) = &self.imagegen.folder {
                        ui.small(egui::RichText::new(t!("Kept in {}", folder.display())).color(super::theme::FAINT));
                    }
                }
            });
            // これまでに作った絵（この案件で生成したものと、並べ絵のフォルダに置いた絵）。
            let past = self.imagegen.past.as_ref().map_or(0, Vec::len);
            ui.separator();
            egui::CollapsingHeader::new(egui::RichText::new(t!("Earlier images ({})", past)).strong()).id_salt("imagegen-past").default_open(true).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.small(egui::RichText::new(t!("Images made for this project, and images saved beside a flat layout (layout.json), for example from ChatGPT. They only fit while the box shape and size are the same.")).color(super::theme::FAINT));
                    });
                    if ui.small_button(t!("Look again")).clicked() {
                        action = Some(Action::FindPast);
                    }
                    let Some(list) = self.imagegen.past.as_mut() else { return };
                    // 小さな絵は、1 回の描画で 2 枚ずつ作る（開いたときに止まらないように）。
                    let mut budget = 2;
                    egui::ScrollArea::vertical().id_salt("imagegen-past-list").max_height(360.0).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (i, item) in list.iter_mut().enumerate() {
                                if item.texture.is_none() && budget > 0 {
                                    budget -= 1;
                                    item.texture = thumbnail(&item.path, 240).map(|img| ui.ctx().load_texture(format!("imagegen-past-{}", item.path.display()), img, egui::TextureOptions::LINEAR));
                                }
                                ui.vertical(|ui| {
                                    let name = item.path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                    let hover = item.path.display().to_string();
                                    match &item.texture {
                                        Some(tex) => {
                                            let size = tex.size_vec2();
                                            let scale = 130.0 / size.x.max(size.y);
                                            if ui.add(egui::Image::new(tex).fit_to_exact_size(size * scale).sense(egui::Sense::click())).on_hover_text(&hover).clicked() {
                                                action = Some(Action::ApplyPast(i));
                                            }
                                        }
                                        None => {
                                            ui.add_sized([130.0, 87.0], egui::Spinner::new());
                                            ui.ctx().request_repaint();
                                        }
                                    }
                                    ui.small(egui::RichText::new(name).color(super::theme::FAINT));
                                    if ui.small_button(t!("Put on the faces")).on_hover_text(hover).clicked() {
                                        action = Some(Action::ApplyPast(i));
                                    }
                                });
                            }
                        });
                    });
            });
            // ほかの生成AI（ChatGPT、Nano Banana など）とのやりとり。
            ui.separator();
            egui::CollapsingHeader::new(egui::RichText::new(t!("With other generative AI")).strong()).id_salt("genai-other").default_open(true).show(ui, |ui| {
                ui.small(egui::RichText::new(t!("Save a picture of the box to hand to another AI, and put what it makes back on the faces.")).color(super::theme::FAINT));
                ui.add_space(4.0);
                let wide = |ui: &mut egui::Ui, text: &str| ui.add_sized([ui.available_width(), 26.0], egui::Button::new(text));
                if wide(ui, t!("Save a flat layout (GPT Image, Nano Banana)…")).on_hover_text(t!("The outside faces side by side, upright as assembled. Image-editing models keep this layout well, so the result goes back onto the faces reliably")).clicked() {
                    action = Some(Action::ExportLayout);
                }
                if wide(ui, t!("Put a generated flat layout on the faces…")).clicked() {
                    action = Some(Action::ImportLayout);
                }
                ui.add_space(4.0);
                if wide(ui, t!("Save the box as seen, for generative AI…")).on_hover_text(t!("Opens Output: turn the box to the angle you want, then save the shaded picture, line art, depth and the other guide images")).clicked() {
                    action = Some(Action::ExportView);
                }
                if wide(ui, t!("Put a generated image on the faces…")).on_hover_text(t!("An image made from the box as seen (same angle). The faces seen in it are taken back")).clicked() {
                    action = Some(Action::ImportView);
                }
            });
        });
        match action {
            Some(Action::Key) => self.ask_openai_key(),
            Some(Action::Generate) => self.start_imagegen(),
            Some(Action::Apply(i)) => self.apply_candidate(i),
            Some(Action::FindPast) => self.find_past_images(),
            Some(Action::ExportLayout) => self.export_layout_ui(),
            Some(Action::ImportLayout) => self.import_layout_ui(),
            Some(Action::ExportView) => {
                self.workspace = super::Workspace::Output;
                self.output_kind = super::outputs::VIEW_OUTPUT;
            }
            Some(Action::ImportView) => self.import_view_image(),
            Some(Action::ApplyPast(i)) => {
                if let Some(item) = self.imagegen.past.as_ref().and_then(|l| l.get(i)) {
                    let (path, layout) = (item.path.clone(), item.layout.clone());
                    self.apply_ai_layout_later(&path, Some(&layout), super::aigen::LayoutThen::Say);
                }
            }
            None => {}
        }
    }
}

enum Action {
    Key,
    Generate,
    Apply(usize),
    FindPast,
    ApplyPast(usize),
    ExportLayout,
    ImportLayout,
    ExportView,
    ImportView,
}

#[cfg(test)]
mod tests {
    use super::super::Initial;
    use super::*;

    #[test]
    fn base64をほどく() {
        assert_eq!(unbase64("").unwrap(), b"");
        assert_eq!(unbase64("TWFu").unwrap(), b"Man");
        assert_eq!(unbase64("TWE=").unwrap(), b"Ma");
        assert_eq!(unbase64("TQ==\n").unwrap(), b"M");
        assert!(unbase64("T*E=").is_err());
    }

    #[test]
    fn いまの絵からは_マスクを送らず_元の絵を残すよう頼む() {
        let dir = std::env::temp_dir().join(format!("pakenoba-imagegen-current-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["layout.png", "guide.png", "mask.png"] {
            std::fs::write(dir.join(name), name.as_bytes()).unwrap();
        }
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let keep = seen.clone();
        let send: Send = Box::new(move |_, body: Vec<u8>, _| {
            *keep.lock().unwrap() = String::from_utf8_lossy(&body).into_owned();
            Ok(serde_json::json!({ "data": [{ "b64_json": "UE5H" }] }))
        });
        let options = Options { blank: false, design: "tea".into(), ..Options::default() };
        generate(&*send, "key", &dir, &options, "PROMPT", [1536, 1024]).unwrap();
        let body = seen.lock().unwrap().clone();
        assert!(body.contains("layout.png") && !body.contains("mask.png") && !body.contains("guide.png"), "いまの絵だけを送る");
        assert!(body.contains("already has the package's current artwork") && body.contains("PROMPT"));
        // 白紙からなら、下絵とマスク。
        generate(&*send, "key", &dir, &Options { blank: true, ..options }, "PROMPT", [1536, 1024]).unwrap();
        let body = seen.lock().unwrap().clone();
        assert!(body.contains("guide.png") && body.contains("mask.png") && !body.contains("already has"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multipartの形() {
        let (body, kind) = multipart(&[("model", Part::Text("gpt-image-2")), ("image", Part::Png(b"PNG"))]);
        let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        let text = String::from_utf8(body).unwrap();
        assert!(text.starts_with(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ngpt-image-2\r\n")));
        assert!(text.contains("name=\"image\"; filename=\"image.png\"\r\nContent-Type: image/png\r\n\r\nPNG\r\n"));
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
    }

    fn base64(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= chunk.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
            }
        }
        out
    }

    #[test]
    fn 生成を頼み_届いた候補を面へ貼る() {
        let mut app = App::new(&Initial::default());
        let (_, text) = super::super::samples::SAMPLES[3];
        assert!(app.apply_project(pakenoba_core::project::Project::from_text(text).unwrap().project).is_empty());
        app.output.dpi = 100;
        // キーは環境変数から（試験では保管庫を見ない。エージェントの試験と同じ値）。
        unsafe { std::env::set_var("OPENAI_API_KEY", "test-key") };
        let home = std::env::temp_dir().join(format!("pakenoba-imagegen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // 保存した案件なら、その隣の「案件名_ai」に書く。
        app.file.path = Some(home.join("tea.pknb"));
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let log = seen.clone();
        app.imagegen.send = Some(Box::new(move |key, body, kind| {
            assert_eq!(key, "test-key");
            assert!(kind.starts_with("multipart/form-data"));
            let text = String::from_utf8_lossy(&body).into_owned();
            *log.lock().unwrap() = text.clone();
            // 送られた下絵（guide.png）の面を、緑に塗って返す。
            let start = text.find("filename=\"image.png\"").unwrap();
            let png_at = start + text[start..].find("\r\n\r\n").unwrap() + 4;
            let raw = &body[png_at..];
            let dir = std::env::temp_dir().join(format!("pakenoba-imagegen-sent-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("sent.png"), raw).unwrap();
            let (w, h, mut rgba) = super::super::aigen::read_image(&dir.join("sent.png")).unwrap();
            for px in rgba.chunks_mut(4) {
                if px[0] == 236 && px[1] == 236 {
                    px.copy_from_slice(&[30, 160, 60, 255]);
                }
            }
            let png = super::super::outputs::png_bytes(w as u32, h as u32, &rgba).unwrap();
            Ok(serde_json::json!({ "data": [{ "b64_json": base64(&png) }, { "b64_json": base64(&png) }] }))
        }));
        app.imagegen.options.design = String::new();
        app.start_imagegen();
        assert!(app.imagegen.error.is_some(), "説明がなければ頼まない");
        app.imagegen.options.design = "a green tea box".into();
        app.start_imagegen();
        let ctx = egui::Context::default();
        let started = Instant::now();
        while app.imagegen.job.is_some() {
            assert!(started.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(20));
            app.poll_imagegen(&ctx);
        }
        assert_eq!(app.imagegen.error, None);
        assert_eq!(app.imagegen.candidates.len(), 2);
        let sent = seen.lock().unwrap().clone();
        for want in ["name=\"model\"\r\n\r\ngpt-image-2\r\n", "name=\"size\"\r\n\r\n1536x1024\r\n", "name=\"n\"\r\n\r\n2\r\n", "name=\"quality\"\r\n\r\nmedium\r\n", "name=\"mask\"; filename=\"mask.png\"", "a green tea box"] {
            assert!(sent.contains(want), "{want}");
        }
        let folder = app.imagegen.folder.clone().unwrap();
        assert!(folder.starts_with(home.join("tea_ai")) && folder.join("candidate-2.png").exists());
        let before = app.decals.len();
        app.apply_candidate(1);
        // 貼るのは別のスレッドで。終わるまで待つ。
        let started = Instant::now();
        while app.layout_job.is_some() {
            assert!(started.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(20));
            app.layout_frame(&ctx);
        }
        assert_eq!(app.imagegen.error, None);
        assert_eq!(app.imagegen.applied, Some(1));
        // 面ごとのレイヤーになる。展開図に描くと、正面の中ほどは緑。
        let frame = crate::art::Frame::screen(&app.template);
        let mut fitted = vec![0u8; frame.w * frame.h * 4];
        crate::paint::paint(&app.surface, &app.template, &app.decals[..app.decals.len() - before], crate::paint::Marks::default(), false, crate::paint::Canvas::screen(frame.w, frame.h, &mut fitted));
        let front = app.template.panels.iter().position(|p| p.name == "正面").unwrap();
        let o = &app.template.panels[front].outline;
        let mid = [o.iter().map(|p| p[0]).sum::<f32>() / o.len() as f32, o.iter().map(|p| p[1]).sum::<f32>() / o.len() as f32];
        let [x, y] = frame.to_px(mid);
        let p = &fitted[(y as usize * frame.w + x as usize) * 4..][..4];
        assert!(p[1] > 130 && p[0] < 60, "{p:?}");
        assert!(app.bases[0].is_none(), "展開図の絵にはしない");
        let _ = std::fs::remove_dir_all(&home);
    }
}
