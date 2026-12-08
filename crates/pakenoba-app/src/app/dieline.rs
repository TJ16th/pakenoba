//! 型の線のファイル（DXF）を読み込んで、型にする。
//!
//! - 読み込みの欄: 線のまとまり（レイヤー）ごとに、切り線・折り線・ミシン目・使わない、を選ぶ。単位と裏返しも選ぶ。
//!   選ぶたびに型紙を作り直して、パネルの数と注意を出す。
//! - 型の画面: 読み込んだ型の情報、紙の厚み、折り線の角度。立体の面を押すと、その面の折り線を選べる。

use std::sync::Arc;

use eframe::egui;
use pakenoba_core::dieline::{self, Drawing, LineKind};
use pakenoba_core::template::{FoldInfo, ImportReport, ImportSettings, P2, PanelRole, Role, Template};
use pakenoba_i18n::t;

use super::{App, Dims, IMPORTED, theme};

mod lines;

/// 読み込みの欄の中身。
pub(super) struct DielineImport {
    name: String,
    bytes: Arc<Vec<u8>>,
    drawing: Drawing,
    settings: ImportSettings,
    /// いまの設定で作った型紙（プレビュー用）と、まとめ。作れなければ、理由。
    built: Result<(Template, ImportReport), String>,
    /// すでに読み込んだ型の読み方を変えているとき（角度は引き継ぐ）。
    editing: bool,
    /// 印刷用の版下から読んだとき、その版下（絵柄を展開図の絵として敷くのに使う）。
    print: Option<PrintArt>,
    /// 線を 1 本ずつ直す画面を開いているとき、その状態。
    lines: Option<lines::Editor>,
}

/// 印刷用の版下の、絵柄を敷くための元。
#[derive(Clone)]
pub(super) struct PrintArt {
    name: String,
    bytes: Arc<Vec<u8>>,
    ai: bool,
    /// 絵柄も敷くか（読み込みの欄のチェック）。
    with_art: bool,
    /// 型の線の外接する四角の左下（mm）。型紙の座標は、ここを原点にしている。
    origin: [f32; 2],
    /// まとまりの名前ごとの、決めた種類。
    kinds: Vec<(String, pakenoba_core::dieline::LineKind)>,
    mirror: bool,
}

/// 版下の絵柄のまわりに付ける、塗り足しの幅（mm）。
const PRINT_BLEED: f32 = 3.0;

/// 版下の絵柄を描く細かさ（dpi）。
const PRINT_DPI: f32 = 300.0;

impl DielineImport {
    fn new(name: String, bytes: Arc<Vec<u8>>, drawing: Drawing, settings: ImportSettings, editing: bool) -> DielineImport {
        let built = Template::imported(&drawing, &settings, 0.3);
        DielineImport { name, bytes, drawing, settings, built, editing, print: None, lines: None }
    }

    fn rebuild(&mut self) {
        self.built = Template::imported(&self.drawing, &self.settings, 0.3);
    }
}

/// AutoCAD の色の番号を、だいたいの色にする（よく使う 1〜9 だけ。ほかは灰色）。
fn aci(color: i32) -> egui::Color32 {
    match color {
        1 => egui::Color32::from_rgb(230, 60, 60),
        2 => egui::Color32::from_rgb(230, 220, 60),
        3 => egui::Color32::from_rgb(70, 200, 90),
        4 => egui::Color32::from_rgb(70, 210, 220),
        5 => egui::Color32::from_rgb(80, 120, 240),
        6 => egui::Color32::from_rgb(220, 80, 220),
        8 => egui::Color32::from_rgb(130, 130, 130),
        9 => egui::Color32::from_rgb(190, 190, 190),
        _ => egui::Color32::from_rgb(220, 220, 220),
    }
}

/// 種類ごとの、プレビューの線の色。
fn kind_color(kind: LineKind) -> egui::Color32 {
    match kind {
        LineKind::Cut => egui::Color32::from_rgb(235, 90, 90),
        LineKind::Crease => egui::Color32::from_rgb(90, 200, 120),
        LineKind::Perforation => egui::Color32::from_rgb(90, 150, 240),
        LineKind::Ignore => egui::Color32::from_gray(90),
    }
}

impl App {
    /// 「型の線のファイル（DXF）を読む…」。
    pub(super) fn choose_dieline(&mut self) {
        let exts = ["dxf", "DXF", "pdf", "PDF", "ai", "AI"];
        let dialog = rfd::FileDialog::new()
            .set_title(t!("Import a dieline (DXF, or a print-ready PDF / Illustrator file)"))
            .add_filter(t!("Dielines (DXF, PDF, AI)"), &exts)
            .add_filter("DXF", &["dxf", "DXF"])
            .add_filter(t!("Print-ready artwork (PDF, AI)"), &["pdf", "PDF", "ai", "AI"]);
        if let Some(path) = dialog.pick_file() {
            self.open_dieline(&path);
        }
    }

    /// DXF を読んで、読み込みの欄を開く。
    pub(super) fn open_dieline(&mut self, path: &std::path::Path) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bytes = match std::fs::read(path) {
            Ok(bytes) => Arc::new(bytes),
            Err(e) => return self.say(t!("Could not read {}: {e}", path.display())),
        };
        if super::dieline_pdf::is_print_file(path) {
            return self.open_print_dieline(name, &bytes, path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ai")));
        }
        match dieline::read_dxf(&bytes) {
            Ok(drawing) => {
                let settings = ImportSettings::guess(&drawing);
                self.dieline_import = Some(DielineImport::new(name, bytes, drawing, settings, false));
            }
            Err(e) => self.say(t!("Could not read {name}: {e}")),
        }
    }

    /// 印刷用の版下（PDF、.ai）から型の線を読み、読み込みの欄を開く。線は DXF にして持つ（版下の絵柄は案件に入らない）。
    fn open_print_dieline(&mut self, name: String, bytes: &[u8], ai: bool) {
        let print = match super::dieline_pdf::read_print(bytes, ai) {
            Ok(print) => print,
            Err(e) => return self.say(t!("Could not read {name}: {e}")),
        };
        let dxf = Arc::new(super::dieline_pdf::to_dxf(&print.drawing));
        let drawing = match dieline::read_dxf(&dxf) {
            Ok(drawing) => drawing,
            Err(e) => return self.say(t!("Could not read {name}: {e}")),
        };
        let mut settings = ImportSettings::guess(&drawing);
        settings.kinds = super::dieline_pdf::kinds_for(&print, &drawing);
        let mut said = vec![t!("Read the lines of {name}: {} group(s). Check that each group is the right kind.", drawing.groups.len()).to_owned()];
        if print.art > 0 {
            said.push(t!("{} filled shape(s), picture(s) and text were left out as artwork.", print.art).to_owned());
        }
        said.extend(print.notes);
        self.say(said.join(" "));
        let mut session = DielineImport::new(name.clone(), dxf, drawing, settings, false);
        let origin = session.drawing.bounds().0;
        session.print = Some(PrintArt { name, bytes: Arc::new(bytes.to_vec()), ai, with_art: true, origin, kinds: Vec::new(), mirror: false });
        self.dieline_import = Some(session);
    }

    /// 読み込んだ型の読み方（線の分け方、単位、裏返し）を変える欄を開く。
    fn reopen_dieline(&mut self) {
        let Some(src) = dieline::source(self.dims.dieline) else { return };
        self.dieline_import = Some(DielineImport::new(src.name.clone(), src.bytes.clone(), src.drawing.clone(), src.settings.clone(), true));
    }

    /// 読み込みの欄。
    pub(super) fn dieline_window(&mut self, ctx: &egui::Context) {
        let Some(mut session) = self.dieline_import.take() else { return };
        // 線を 1 本ずつ直す画面を開いていれば、そちらだけを出す。
        if session.lines.is_some() {
            lines::show(ctx, &mut session);
            self.dieline_import = Some(session);
            return;
        }
        let ready = session.built.is_ok();
        let accept = if session.editing { t!("Apply") } else { t!("Use this dieline") };
        let buttons = [super::dialog::Button::accept(accept, ready), super::dialog::Button::cancel(t!("Cancel"))];
        let title = t!("Import a dieline: {}", session.name);
        let mut changed = false;
        let picked = super::dialog::show(ctx, "dieline-import", &title, 720.0, &buttons, |ui| {
            ui.horizontal_top(|ui| {
                // 左: 線の分け方と単位。
                ui.vertical(|ui| {
                    ui.set_width(250.0);
                    ui.label(egui::RichText::new(t!("Lines")).strong());
                    ui.small(egui::RichText::new(t!("Choose what each layer of the file is.")).color(theme::MUTED));
                    egui::ScrollArea::vertical().max_height(230.0).auto_shrink([false, true]).show(ui, |ui| {
                        egui::Grid::new("dieline-groups").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            for (i, group) in session.drawing.groups.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                                    ui.painter().circle_filled(dot.center(), 4.5, aci(group.color));
                                    ui.add_sized([120.0, 18.0], egui::Label::new(&group.name).truncate()).on_hover_text(t!("{} line(s)", group.count));
                                });
                                let mut kind = session.settings.kinds[i];
                                egui::ComboBox::from_id_salt(("dieline-kind", i)).width(96.0).selected_text(pakenoba_i18n::tr(kind.label())).show_ui(ui, |ui| {
                                    for k in LineKind::ALL {
                                        ui.selectable_value(&mut kind, k, pakenoba_i18n::tr(k.label()));
                                    }
                                });
                                if kind != session.settings.kinds[i] {
                                    session.settings.kinds[i] = kind;
                                    changed = true;
                                }
                                ui.end_row();
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(t!("Units")).color(theme::MUTED));
                        let units = [(1.0f32, "mm"), (10.0, "cm"), (25.4, t!("inch"))];
                        let current = units.iter().find(|(u, _)| (u - session.settings.unit_mm).abs() < 1e-4).map_or("?", |(_, n)| n);
                        egui::ComboBox::from_id_salt("dieline-unit").width(70.0).selected_text(current).show_ui(ui, |ui| {
                            for (unit, label) in units {
                                if ui.selectable_label((unit - session.settings.unit_mm).abs() < 1e-4, label).clicked() {
                                    session.settings.unit_mm = unit;
                                    changed = true;
                                }
                            }
                        });
                    });
                    if session.drawing.unit_mm.is_none() {
                        ui.small(egui::RichText::new(t!("The file does not say its units, so they were guessed from its size.")).color(theme::FAINT));
                    }
                    if ui.checkbox(&mut session.settings.mirror, t!("Drawn from the inside (flip left and right)")).on_hover_text(t!("Turn this on if the file shows the unprinted side of the sheet.")).changed() {
                        // 裏返すと、パネルの並びが変わるので、決めた角度は外す。
                        session.settings.folds.clear();
                        session.settings.base = None;
                        session.settings.roles.clear();
                        changed = true;
                    }
                    if let Some(print) = &mut session.print {
                        ui.add_space(6.0);
                        ui.checkbox(&mut print.with_art, t!("Also lay the artwork of the file on the dieline"))
                            .on_hover_text(t!("The picture of the print-ready file, without the cut and crease lines, becomes the dieline artwork (front of the sheet). It is drawn at 300 dpi with 3 mm of bleed."));
                    }
                });
                ui.add_space(12.0);
                // 右: プレビューと、結果。
                ui.vertical(|ui| {
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(420.0, 300.0), egui::Sense::click());
                    let painter = ui.painter().with_clip_rect(rect);
                    painter.rect_filled(rect, 4.0, theme::SUNKEN);
                    preview(&painter, rect.shrink(12.0), &session);
                    let open = response.on_hover_text(t!("Click to fix the lines one by one")).on_hover_cursor(egui::CursorIcon::ZoomIn).clicked();
                    ui.horizontal(|ui| {
                        if open | ui.button(t!("Fix the lines one by one…")).on_hover_text(t!("Open a large view where you can click each line and make it a cut line, a crease, a perforation, or not used.")).clicked() {
                            session.lines = Some(lines::Editor::new(&session));
                        }
                        let manual = session.settings.paths.len();
                        if manual > 0 {
                            ui.small(egui::RichText::new(t!("{} line(s) set by hand", manual)).color(theme::MUTED));
                        }
                    });
                    match &session.built {
                        Ok((_, report)) => {
                            ui.label(t!("{} panels, {} folds. Flat size {:.0} × {:.0} mm.", report.panels, report.folds.len(), report.size[0], report.size[1]));
                            if report.dropped > 0 {
                                ui.small(egui::RichText::new(t!("{} piece(s) not joined by a fold were left out (waste, holes).", report.dropped)).color(theme::MUTED));
                            }
                            if report.curved > 0 {
                                ui.small(egui::RichText::new(t!("{} curved fold(s) cannot be folded yet; those panels stay flat or are left out.", report.curved)).color(theme::WARN));
                            }
                            if !report.overlaps.is_empty() {
                                let which = if session.settings.crease_wins { t!("made crease lines") } else { t!("made cut lines") };
                                ui.small(egui::RichText::new(t!("Cut and crease lines overlap in {} place(s) ({which}). You can choose in the line view.", report.overlaps.len())).color(theme::WARN));
                            }
                            if !report.glued {
                                ui.small(egui::RichText::new(t!("No glue flap was found. Fold angles start at 90°; you can change them afterwards.")).color(theme::MUTED));
                            }
                        }
                        Err(e) => {
                            ui.colored_label(theme::BAD, e);
                        }
                    }
                    ui.small(egui::RichText::new(t!("The cut and crease lines are written out exactly as in the file.")).color(theme::FAINT));
                });
            });
        });
        if changed {
            session.rebuild();
        }
        match picked {
            Some(0) => self.use_dieline(session),
            Some(_) => {}
            None => self.dieline_import = Some(session),
        }
    }

    /// 読み込みの欄で選んだ設定で、型にする。
    fn use_dieline(&mut self, session: DielineImport) {
        // 版下の絵柄を敷くなら、決めた種類を覚えておく（型を替えたあとで描く）。
        let print = session.print.clone().filter(|p| p.with_art).map(|mut p| {
            p.kinds = session.drawing.groups.iter().zip(&session.settings.kinds).map(|(g, k)| (g.name.clone(), *k)).collect();
            p.mirror = session.settings.mirror;
            p
        });
        let key = match dieline::register(&session.name, session.bytes, Some(session.settings)) {
            Ok(key) => key,
            Err(e) => return self.say(e),
        };
        let dims = Dims { sides: IMPORTED, dieline: key, ..self.dims };
        if !dims.same_layout(&self.dims) && !self.decals.is_empty() {
            // 柄が外れるので、先に確かめる。
            self.pending_shape = Some(IMPORTED);
            self.pending_dims = Some((dims, self.material));
            self.pending_print = print;
            return;
        }
        let material = self.material;
        self.apply_dims(dims, material);
        self.fold_pick = None;
        if let Some(print) = print {
            self.lay_print_art(&print);
        }
    }

    /// 版下の絵柄（型の線を消したもの）を、いまの型紙の範囲で描いて、展開図の絵（表）にする。型を替えたすぐあとに呼ぶ
    /// （同じ「元に戻す」の 1 回に入る）。
    pub(super) fn lay_print_art(&mut self, print: &PrintArt) {
        if print.mirror {
            return self.say(t!("The artwork was not laid, because the file is drawn from the inside."));
        }
        // 型紙は次の描画で作り直されるので、ここで先に作る（新しい型紙の範囲で描くため）。
        self.rebuild_if_needed();
        let (min, max) = (self.template.min, self.template.max);
        let region = ([min[0] + print.origin[0] - PRINT_BLEED, min[1] + print.origin[1] - PRINT_BLEED], [max[0] + print.origin[0] + PRINT_BLEED, max[1] + print.origin[1] + PRINT_BLEED]);
        let kinds = print.kinds.clone();
        let kind_of = move |name: &str| kinds.iter().find(|(n, _)| n == name).map(|(_, k)| *k);
        let svg = match super::dieline_pdf::artwork_svg(&print.bytes, print.ai, &kind_of, region) {
            Ok(svg) => svg,
            Err(e) => return self.say(t!("Could not lay the artwork of {}: {e}", print.name)),
        };
        let size = [region.1[0] - region.0[0], region.1[1] - region.0[1]];
        let long = (size[0].max(size[1]) / 25.4 * PRINT_DPI).min(8000.0);
        let (w, h, rgba) = match crate::vector::decode_svg_long(svg.as_bytes(), long) {
            Ok(drawn) => drawn,
            Err(e) => return self.say(t!("Could not lay the artwork of {}: {e}", print.name)),
        };
        // 解像度は、描いた画素の数と範囲（mm）から（塗り足しの幅が読み戻せるように）。
        let dpi = w as f32 / size[0] * 25.4;
        let blank = vec![0u8; w * h * 4];
        let psd = match crate::art::build_psd(w, h, dpi, (t!("Artwork of the print-ready file"), rgba), Vec::new(), (t!("{guides} (cut lines, fold lines)", guides = pakenoba_i18n::tr(crate::art::GUIDE_LAYER_PREFIX)), blank), None) {
            Ok(psd) => psd,
            Err(e) => return self.say(t!("Could not lay the artwork of {}: {e}", print.name)),
        };
        let stem = std::path::Path::new(&print.name).file_stem().map_or_else(|| print.name.clone(), |s| s.to_string_lossy().into_owned());
        let file = pakenoba_core::project::Asset::new(t!("{stem} artwork.psd"), psd, [0.0, 0.0], super::file::now_local());
        match super::base::BaseArt::read(file, false, [self.sheet.w, self.sheet.h]) {
            Ok(base) => {
                self.set_base(0, Some(base), false);
                self.say(t!("Laid the artwork of {} on the dieline (without the cut and crease lines). It is in the Layers panel as the dieline artwork.", print.name));
            }
            Err(e) => self.say(t!("Could not lay the artwork of {}: {e}", print.name)),
        }
    }

    /// 型の画面の右: 読み込んだ型の情報と、紙の厚み、読み方。
    pub(super) fn dieline_settings(&mut self, ui: &mut egui::Ui) {
        let Some(src) = dieline::source(self.dims.dieline) else {
            ui.colored_label(theme::BAD, t!("The dieline file is not available."));
            return;
        };
        ui.label(egui::RichText::new(&src.name).strong());
        let size = [self.template.max[0] - self.template.min[0], self.template.max[1] - self.template.min[1]];
        ui.small(t!("Flat size: {:.0} × {:.0} mm, {} panels", size[0], size[1], self.template.panels.len()));
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t!("Paper thickness")).color(theme::MUTED));
            ui.add(egui::DragValue::new(&mut self.dims.t).range(0.1..=6.0).speed(0.01).max_decimals(2).suffix(" mm"));
        });
        ui.small(egui::RichText::new(t!("The thickness only changes how the box folds on screen. The dieline lines stay as in the file.")).color(theme::FAINT));
        ui.add_space(4.0);
        if ui.button(t!("Change how the file is read…")).on_hover_text(t!("Which layers are cut and crease lines, the units, and flipping")).clicked() {
            self.reopen_dieline();
        }
    }

    /// 型の画面の右: 選んだパネルの役割と底、折り線の角度。
    pub(super) fn fold_settings(&mut self, ui: &mut egui::Ui) {
        let Some(src) = dieline::source(self.dims.dieline) else { return };
        let (tpl, report) = match Template::imported(&src.drawing, &src.settings, self.dims.t) {
            Ok(built) => built,
            Err(e) => {
                ui.colored_label(theme::BAD, e);
                return;
            }
        };
        if self.glue_pick {
            ui.colored_label(theme::ACCENT, t!("Click the panel the glue flap is glued to."));
            if ui.small_button(t!("Cancel")).clicked() {
                self.glue_pick = false;
            }
        } else {
            ui.small(egui::RichText::new(t!("Click a panel of the box to choose it.")).color(theme::MUTED));
        }
        let mut settings = src.settings.clone();
        let mut pick_after = None;
        if let Some(p) = self.fold_pick.filter(|&p| p < tpl.panels.len()) {
            let panel = &tpl.panels[p];
            ui.add_space(2.0);
            ui.label(egui::RichText::new(t!("Panel {}", p + 1)).strong());
            // 役割。
            let point = panel_point(&panel.outline);
            let chosen = settings.roles.iter().find(|(at, _)| pakenoba_core::template::inside(&panel.outline, *at)).map(|(_, r)| *r);
            let now = match panel.role {
                Role::Face => t!("Face"),
                Role::Flap => t!("Flap"),
                Role::Tuck => t!("Tuck"),
                Role::GlueTab => t!("Glue flap"),
                _ => t!("Other"),
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(t!("Role")).color(theme::MUTED));
                let label = if chosen.is_some() { now.to_owned() } else { t!("Auto ({})", now).to_owned() };
                egui::ComboBox::from_id_salt("panel-role").selected_text(label).show_ui(ui, |ui| {
                    let mut set = |role: Option<PanelRole>| {
                        settings.roles.retain(|(at, _)| !pakenoba_core::template::inside(&panel.outline, *at));
                        if let Some(role) = role {
                            settings.roles.push((point, role));
                        }
                    };
                    if ui.selectable_label(chosen.is_none(), t!("Auto")).clicked() {
                        set(None);
                    }
                    for (role, name) in [(PanelRole::Face, t!("Face")), (PanelRole::Flap, t!("Flap")), (PanelRole::Tuck, t!("Tuck"))] {
                        if ui.selectable_label(chosen == Some(role), name).clicked() {
                            set(Some(role));
                        }
                    }
                    if ui.selectable_label(matches!(chosen, Some(PanelRole::Glue { .. })), t!("Glue flap…")).on_hover_text(t!("Then click the panel it is glued to")).clicked() {
                        self.glue_pick = true;
                    }
                });
            });
            ui.small(egui::RichText::new(t!("A tuck makes the panel it hangs from a lid that opens. Choose the glue flap and the panel it is glued to if the glue flap shows on the outside.")).color(theme::FAINT));
            // 底。
            if p == 0 {
                ui.small(egui::RichText::new(t!("This panel is the base the box is built from.")).color(theme::MUTED));
            } else if ui.button(t!("Build the box from this panel")).on_hover_text(t!("Makes this panel the base (for example, the bottom of a mailer box). The fold angles you set are cleared.")).clicked() {
                settings.base = Some(point);
                settings.folds.clear();
                pick_after = Some(0);
            }
            // 折り線。
            if let Some(fold) = report.folds.iter().find(|f| f.panel == p).cloned() {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(t!("Fold of panel {}", fold.panel + 1)).strong());
                let mut angle = fold.angle;
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(t!("Angle")).color(theme::MUTED));
                    ui.add(egui::Slider::new(&mut angle, -180.0..=180.0).step_by(1.0).suffix("°"));
                });
                ui.horizontal(|ui| {
                    if ui.small_button(if angle >= 0.0 { t!("Make it a mountain fold") } else { t!("Make it a valley fold") }).clicked() {
                        angle = -angle;
                    }
                    if ui.add_enabled((angle - fold.guessed).abs() > 1e-3, egui::Button::new(t!("Guessed angle")).small()).on_hover_text(t!("{:.0}°", fold.guessed)).clicked() {
                        angle = fold.guessed;
                    }
                });
                // 同じ直線の上のほかの折り（長い折り線が、何枚ものパネルの境をまたぐとき）。
                let same: Vec<FoldInfo> = report.folds.iter().filter(|f| f.panel != fold.panel && on_one_line(f, &fold)).cloned().collect();
                let key = egui::Id::unique("fold-same-line");
                let mut together = ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(true);
                if !same.is_empty() && ui.checkbox(&mut together, t!("Also the other folds on the same line ({})", same.len())).on_hover_text(t!("Panels along one long crease fold by the same angle")).changed() {
                    ui.ctx().data_mut(|d| d.insert_temp(key, together));
                }
                if (angle - fold.angle).abs() > 1e-4 {
                    let targets: Vec<&FoldInfo> = std::iter::once(&fold).chain(same.iter().filter(|_| together)).collect();
                    for f in targets {
                        if (angle - f.guessed).abs() < 1e-4 {
                            settings.folds.remove(&f.panel);
                        } else {
                            settings.folds.insert(f.panel, angle);
                        }
                    }
                }
                ui.small(egui::RichText::new(t!("A positive angle folds toward the inside (valley), a negative one toward the outside (mountain).")).color(theme::FAINT));
            }
        }
        ui.add_space(4.0);
        egui::CollapsingHeader::new(t!("All folds")).id_salt("all-folds").show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for fold in &report.folds {
                    let text = t!("Panel {} → {}   {:.0}°", fold.parent + 1, fold.panel + 1, fold.angle);
                    let text = if (fold.angle - fold.guessed).abs() > 1e-3 { egui::RichText::new(text).strong() } else { egui::RichText::new(text) };
                    if ui.selectable_label(self.fold_pick == Some(fold.panel), text).clicked() {
                        self.fold_pick = Some(fold.panel);
                    }
                }
            });
            if !src.settings.folds.is_empty() && ui.button(t!("Put all angles back to the guess")).clicked() {
                settings.folds.clear();
            }
        });
        if (src.settings.base.is_some() || !src.settings.roles.is_empty()) && ui.button(t!("Put the base and roles back to the guess")).clicked() {
            settings.base = None;
            settings.roles.clear();
            settings.folds.clear();
            pick_after = Some(0);
        }
        if settings != src.settings
            && let Some(key) = dieline::with_settings(self.dims.dieline, settings)
        {
            // つまみを動かし続けている間は、元に戻すのを 1 回にまとめる。
            let now = ui.input(|i| i.time);
            let mark = egui::Id::unique("fold-edit-time");
            if ui.ctx().data(|d| d.get_temp::<f64>(mark)).is_none_or(|t| now - t > 0.8) {
                self.checkpoint();
            }
            ui.ctx().data_mut(|d| d.insert_temp(mark, now));
            self.dims.dieline = key;
        }
        if let Some(p) = pick_after {
            self.fold_pick = Some(p);
        }
    }

    /// 立体の上で押したパネルを選ぶ（型の画面で、読み込んだ型のときだけ）。のりしろの貼る相手を選んでいるときは、それにする。
    pub(super) fn pick_fold(&mut self, panel: Option<usize>) {
        if self.dims.sides != IMPORTED {
            return;
        }
        let panel = panel.filter(|&p| p < self.template.panels.len());
        if self.glue_pick {
            self.glue_pick = false;
            if let (Some(tab), Some(target)) = (self.fold_pick, panel)
                && tab != target
                && let Some(src) = dieline::source(self.dims.dieline)
            {
                let (tab_outline, to) = (self.template.panels[tab].outline.clone(), panel_point(&self.template.panels[target].outline));
                let mut settings = src.settings.clone();
                settings.roles.retain(|(at, _)| !pakenoba_core::template::inside(&tab_outline, *at));
                settings.roles.push((panel_point(&tab_outline), PanelRole::Glue { to }));
                if let Some(key) = dieline::with_settings(self.dims.dieline, settings) {
                    self.checkpoint();
                    self.dims.dieline = key;
                }
            }
            return;
        }
        self.fold_pick = panel;
    }
}

/// パネルの中にある点（重心が外なら、重心にいちばん近い中の点）。
fn panel_point(outline: &[P2]) -> P2 {
    let c = pakenoba_core::template::centroid(outline);
    if pakenoba_core::template::inside(outline, c) {
        return c;
    }
    let (lo, hi) = outline.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
    let mut best = c;
    let mut best_d = f32::INFINITY;
    for i in 1..40 {
        for j in 1..40 {
            let p = [lo[0] + (hi[0] - lo[0]) * i as f32 / 40.0, lo[1] + (hi[1] - lo[1]) * j as f32 / 40.0];
            let d = (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2);
            if d < best_d && pakenoba_core::template::inside(outline, p) {
                (best, best_d) = (p, d);
            }
        }
    }
    best
}

/// 2 本の折り線が、同じ直線の上にあるか（0.5 mm まで）。
fn on_one_line(f: &FoldInfo, g: &FoldInfo) -> bool {
    let d = [g.b[0] - g.a[0], g.b[1] - g.a[1]];
    let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
    if l < 1e-6 {
        return false;
    }
    let off = |p: P2| ((p[0] - g.a[0]) * d[1] - (p[1] - g.a[1]) * d[0]).abs() / l;
    off(f.a) < 0.5 && off(f.b) < 0.5
}

/// 読み込みの欄のプレビュー: パネルを薄く塗り、線を種類の色で描く。
fn preview(painter: &egui::Painter, rect: egui::Rect, session: &DielineImport) {
    let (min, max) = session.drawing.bounds();
    if !(min[0].is_finite() && max[0] > min[0]) {
        return;
    }
    let unit = session.settings.unit_mm;
    let size = [(max[0] - min[0]) * unit, (max[1] - min[1]) * unit];
    let scale = (rect.width() / size[0]).min(rect.height() / size[1]);
    let origin = egui::pos2(rect.center().x - size[0] * scale * 0.5, rect.center().y + size[1] * scale * 0.5);
    // 紙の座標（左下が原点、mm）から画面へ。
    let to_screen = |p: [f32; 2]| egui::pos2(origin.x + p[0] * scale, origin.y - p[1] * scale);
    // ファイルの座標から紙の座標へ（型紙を作るときと同じ）。
    let mirror = session.settings.mirror;
    let place = |p: [f32; 2]| {
        let x = if mirror { max[0] - p[0] } else { p[0] - min[0] };
        [x * unit, (p[1] - min[1]) * unit]
    };
    if let Ok((tpl, _)) = &session.built {
        paint_panels(painter, tpl, &to_screen);
    }
    for (i, path) in session.drawing.paths.iter().enumerate() {
        let kind = session.path_kind(i);
        let points: Vec<egui::Pos2> = path.points.iter().map(|&p| to_screen(place(p))).collect();
        let width = if kind == LineKind::Ignore { 0.8 } else { 1.2 };
        painter.add(egui::Shape::line(points, egui::Stroke::new(width, kind_color(kind))));
    }
}

/// 型紙のパネルを薄く塗る。
fn paint_panels(painter: &egui::Painter, tpl: &Template, to_screen: &dyn Fn([f32; 2]) -> egui::Pos2) {
    {
        // 細い三角形の縁をなめらかにすると、とがった角から線が飛び出すので、なめらかにしない網で塗る。
        let mut mesh = egui::Mesh::default();
        for panel in &tpl.panels {
            let fill = match panel.role {
                Role::GlueTab => egui::Color32::from_rgba_unmultiplied(230, 180, 70, 40),
                Role::Face => egui::Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                _ => egui::Color32::from_rgba_unmultiplied(255, 255, 255, 12),
            };
            for tri in pakenoba_core::template::triangles(&panel.outline) {
                let base = mesh.vertices.len() as u32;
                for p in tri {
                    mesh.colored_vertex(to_screen(p), fill);
                }
                mesh.add_triangle(base, base + 1, base + 2);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 立体の上で_のりしろの貼る相手を選べる() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spikes/dielines/pacxio/0215_dieline.dxf");
        let mut app = App::new(&super::super::Initial::default());
        app.decals.clear();
        app.open_dieline(&path);
        let session = app.dieline_import.take().unwrap();
        app.use_dieline(session);
        app.rebuild_if_needed();
        let tab = app.template.panels.iter().position(|p| p.role == Role::GlueTab).expect("glue tab");
        let (old_partner, target) = (app.template.glued[0].1, 0);
        assert_ne!(old_partner, target);
        app.fold_pick = Some(tab);
        app.glue_pick = true;
        app.pick_fold(Some(target));
        assert!(!app.glue_pick);
        app.rebuild_if_needed();
        let src = dieline::source(app.dims.dieline).unwrap();
        assert!(matches!(src.settings.roles.as_slice(), [(_, PanelRole::Glue { .. })]), "{:?}", src.settings.roles);
        let (tab2, partner) = app.template.glued[0];
        assert_eq!(app.template.panels[tab2].role, Role::GlueTab);
        assert!(pakenoba_core::template::inside(&app.template.panels[partner].outline, panel_point(&app.template.panels[target].outline)));
        // 1 回の Ctrl+Z で戻る。
        app.undo();
        assert!(dieline::source(app.dims.dieline).unwrap().settings.roles.is_empty());
    }

    #[test]
    fn 同じ直線の上の折りと_パネルの中の点() {
        let f = |a: P2, b: P2| FoldInfo { panel: 0, parent: 0, a, b, guessed: 90.0, angle: 90.0 };
        assert!(on_one_line(&f([0.0, 10.0], [50.0, 10.0]), &f([60.0, 10.2], [100.0, 10.0])));
        assert!(!on_one_line(&f([0.0, 10.0], [50.0, 10.0]), &f([0.0, 20.0], [50.0, 20.0])));
        // L 字の形（重心が外）でも、中の点を返す。
        let l = [[0.0, 0.0], [100.0, 0.0], [100.0, 10.0], [10.0, 10.0], [10.0, 100.0], [0.0, 100.0]];
        assert!(pakenoba_core::template::inside(&l, panel_point(&l)));
    }

    #[test]
    fn 版下から型にすると_絵柄も展開図の絵として敷ける() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spikes/dielines/print/0215_layers.pdf");
        let mut app = App::new(&super::super::Initial::default());
        app.decals.clear();
        app.open_dieline(&path);
        let session = app.dieline_import.take().expect("the import window opens");
        assert!(session.built.is_ok(), "{:?}", session.built.as_ref().err());
        assert!(session.print.as_ref().is_some_and(|p| p.with_art));
        app.use_dieline(session);
        assert_eq!(app.dims.sides, IMPORTED);
        let base = app.bases[0].as_ref().expect("the artwork is laid");
        assert!(base.file.name.contains("0215_layers"), "{}", base.file.name);
        // 塗り足し 3 mm のぶんが、読み戻せる。
        assert!((base.pad - PRINT_BLEED).abs() < 0.5, "{}", base.pad);
        // 絵の真ん中は、版下の真ん中のオレンジの四角（絵全体が描けている）。
        let [w, h] = base.size;
        let c = &base.source[((h / 2) * w + w / 2) * 4..][..4];
        assert!(c[0] > 200 && c[1] < 120 && c[3] > 200, "{w}x{h} {c:?}");
        let corner = &base.source[((h * 9 / 10) * w + w * 9 / 10) * 4..][..4];
        assert!(corner[3] > 200, "右下も描けている {corner:?}");
        // 1 回の Ctrl+Z で、型も絵も元に戻る。
        app.undo();
        assert!(app.bases[0].is_none());
        assert_ne!(app.dims.sides, IMPORTED);
        // 絵柄を敷かないこともできる。
        app.open_dieline(&path);
        let mut session = app.dieline_import.take().unwrap();
        session.print.as_mut().unwrap().with_art = false;
        app.use_dieline(session);
        assert!(app.bases[0].is_none());
    }

    #[test]
    fn imported_box_writes_the_lines_of_the_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spikes/dielines/pacxio/A20_20_03_01_dieline.dxf");
        let mut app = App::new(&super::super::Initial::default());
        app.open_dieline(&dir);
        let session = app.dieline_import.take().expect("the import window opens");
        assert!(session.built.is_ok());
        let cuts_in_file = session.built.as_ref().unwrap().0.drawn.as_ref().unwrap().cuts.len();
        app.decals.clear();
        app.use_dieline(session);
        app.rebuild_if_needed();
        assert_eq!(app.dims.sides, IMPORTED);
        let (cuts, folds) = crate::art::sheet_lines(&app.template);
        assert_eq!(cuts.len(), cuts_in_file);
        assert!(!folds.is_empty());
        // 開け口が見つかり、型紙の検査で問題（赤）が出ない。
        assert!(!app.template.openings.is_empty());
        assert!(app.problems.iter().all(|(blocking, _)| !blocking), "{:?}", app.problems);
        // 折り線を選んで角度を変えると、元に戻せる。
        let fold = app.template.panels.iter().position(|p| p.hinge.is_some()).unwrap();
        app.pick_fold(Some(fold));
        assert_eq!(app.fold_pick, Some(fold));
    }
}
