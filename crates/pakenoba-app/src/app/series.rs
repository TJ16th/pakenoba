//! シリーズ（設計は「バリエーションとシリーズの検討」）。案件の側から、シリーズに入る、作る、抜ける、
//! シリーズの表示データを直す。表示データは、シリーズ → 案件 → バリエーションの順に受け継ぐ。
//!
//! - 案件のファイルには、シリーズの表示データの写しが入っている。シリーズのファイルが見つかれば、開いたときと、
//!   数秒ごと（ファイルが変わっていれば）に、写しを新しくする。見つからなければ、写しを使い、そう知らせる。
//! - シリーズの表示データを直したら、シリーズのファイルへすぐ書く（同じシリーズの、ほかの案件のタブにも、数秒で届く）。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use pakenoba_core::info::{InfoData, InfoField};
use pakenoba_core::series::{self, Series, SeriesLink};
use pakenoba_i18n::t;

use super::App;

/// シリーズのファイルを見に行く間隔。
const POLL: Duration = Duration::from_secs(2);

/// 入っているシリーズの状態。
#[derive(Clone)]
pub(super) struct SeriesState {
    /// 案件に書く印と、シリーズの表示データの写し（受け継ぐのは、この値）。
    pub link: SeriesLink,
    /// 読めたシリーズ（入っている案件の並びなど）。見つからなければ None。
    pub series: Option<Series>,
    /// シリーズのファイル（見つかった場所）。
    pub file: Option<PathBuf>,
    /// 最後に読んだときの、ファイルの更新日時。
    pub seen: Option<SystemTime>,
    /// 最後に見に行った時刻。
    pub checked: Option<Instant>,
    /// 読めなかった理由（見つからない、読めない）。
    pub problem: Option<String>,
}

impl SeriesState {
    pub fn from_link(link: SeriesLink) -> SeriesState {
        SeriesState { link, series: None, file: None, seen: None, checked: None, problem: None }
    }
}

/// いまの日時（RFC 3339）。
fn now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

impl App {
    /// 受け継いだ表示データ（シリーズの写しに、案件の値を重ねたもの）。表示枠や書き出しは、これを使う。
    pub(super) fn effective_info(&self) -> InfoData {
        self.inherited(&self.info)
    }

    /// `project`（案件の段の表示データ）に、シリーズの値を受け継がせたもの。
    pub(super) fn inherited(&self, project: &InfoData) -> InfoData {
        match &self.series {
            Some(state) => series::inherit(&state.link.info, project),
            None => project.clone(),
        }
    }

    /// シリーズの写しの表示データ（入っていなければ None）。
    pub(super) fn series_info(&self) -> Option<&InfoData> {
        self.series.as_ref().map(|s| &s.link.info)
    }

    /// シリーズのファイルを見に行き、変わっていれば読み直す（数秒に 1 回。`force` なら、すぐ）。
    pub(super) fn poll_series(&mut self, force: bool) {
        let Some(project_file) = self.file.path.clone() else { return };
        let Some(state) = &mut self.series else { return };
        if !force && state.checked.is_some_and(|t| t.elapsed() < POLL) {
            return;
        }
        state.checked = Some(Instant::now());
        let file = state.file.clone().unwrap_or_else(|| state.link.file(&project_file));
        let modified = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let Some(modified) = modified else {
            if state.problem.is_none() {
                state.problem = Some(t!("The series file was not found ({}). The copy saved in this project is used.", state.link.path));
                state.series = None;
                state.file = None;
            }
            return;
        };
        if !force && state.seen == Some(modified) && state.series.is_some() {
            return;
        }
        match Series::open(&file) {
            Ok(opened) => {
                let changed = opened.series.info != state.link.info || opened.series.name != state.link.name;
                state.link.name = opened.series.name.clone();
                state.link.info = opened.series.info.clone();
                if changed {
                    state.link.updated = now();
                }
                state.series = Some(opened.series);
                state.file = Some(file);
                state.seen = Some(modified);
                state.problem = None;
                if changed {
                    self.refresh_info();
                }
            }
            Err(e) => {
                state.problem = Some(e);
                state.series = None;
            }
        }
    }

    /// 新しいシリーズを作って、この案件を入れる。この案件の表示データのうち、`move_keys` の項目をシリーズへ移す。
    pub(super) fn create_series(&mut self, file: &Path, name: &str, move_keys: &[String]) -> Result<(), String> {
        let Some(project_file) = self.file.path.clone() else { return Err(t!("Save the project first, so the series can point to it.").to_owned()) };
        let mut series = Series { name: name.trim().to_owned(), ..Default::default() };
        if series.name.is_empty() {
            series.name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        // 移す項目（案件の共通の値）。
        let shared = self.variant_parts().info;
        for key in move_keys {
            if let Some(field) = shared.field(key) {
                series.info.fields.push(field.clone());
            }
        }
        series.add_member(file, &project_file);
        series.save(file)?;
        self.checkpoint();
        self.info.fields.retain(|f| !move_keys.contains(&f.key));
        if let Some(common) = &mut self.variants.common_info {
            common.fields.retain(|f| !move_keys.contains(&f.key));
        }
        let link = series.link_for(file, &project_file, &now());
        self.series = Some(SeriesState { link, series: Some(series), file: Some(file.to_owned()), seen: None, checked: None, problem: None });
        self.poll_series(true);
        self.refresh_info();
        Ok(())
    }

    /// シリーズに入る（シリーズのファイルに、この案件を足す）。
    pub(super) fn join_series(&mut self, file: &Path) -> Result<(), String> {
        let Some(project_file) = self.file.path.clone() else { return Err(t!("Save the project first, so the series can point to it.").to_owned()) };
        let mut series = Series::open(file)?.series;
        if series.add_member(file, &project_file) {
            series.save(file)?;
        }
        self.checkpoint();
        let link = series.link_for(file, &project_file, &now());
        self.series = Some(SeriesState { link, series: Some(series), file: Some(file.to_owned()), seen: None, checked: None, problem: None });
        self.poll_series(true);
        self.refresh_info();
        Ok(())
    }

    /// シリーズから抜ける。受け継いでいた値は、`keep` なら案件の値として残す。
    pub(super) fn leave_series(&mut self, keep: bool) -> Result<(), String> {
        let Some(state) = self.series.clone() else { return Ok(()) };
        // シリーズのファイルから、この案件を外す（見つからなければ、外さずに抜ける）。
        if let (Some(file), Some(project_file)) = (&state.file, &self.file.path)
            && let Ok(opened) = Series::open(file)
        {
            let mut series = opened.series;
            if series.remove_member(file, project_file) {
                series.save(file)?;
            }
        }
        self.checkpoint();
        if keep {
            let before = self.info.clone();
            let merged = series::inherit(&state.link.info, &before);
            if let Some(common) = &mut self.variants.common_info {
                *common = series::inherit(&state.link.info, common);
            }
            self.info = merged;
        }
        self.series = None;
        self.refresh_info();
        Ok(())
    }

    /// シリーズの表示データを変えて、シリーズのファイルへ書く。
    pub(super) fn set_series_info(&mut self, info: InfoData) -> Result<(), String> {
        let Some(state) = &mut self.series else { return Err(t!("This project is not in a series").to_owned()) };
        let Some(file) = state.file.clone() else { return Err(t!("The series file was not found, so its information cannot be changed. Find the series file first.").to_owned()) };
        // 書く直前に読み直す（ほかのタブで変えたものを消さないように。表示データだけを差し替える）。
        let mut series = Series::open(&file)?.series;
        series.info = info.clone();
        series.save(&file)?;
        state.link.info = info;
        state.link.name = series.name.clone();
        state.link.updated = now();
        state.series = Some(series);
        state.seen = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        self.refresh_info();
        Ok(())
    }

    /// 見つからなかったシリーズのファイルの場所を、選び直す。
    pub(super) fn relocate_series(&mut self, file: &Path) -> Result<(), String> {
        let Some(project_file) = self.file.path.clone() else { return Err(t!("Save the project first, so the series can point to it.").to_owned()) };
        let series = Series::open(file)?.series;
        let Some(state) = &mut self.series else { return Ok(()) };
        state.link.path = series::relative_path(project_file.parent().unwrap_or(Path::new(".")), file);
        state.file = Some(file.to_owned());
        state.problem = None;
        state.series = Some(series);
        self.poll_series(true);
        Ok(())
    }

    /// 受け継いだ項目の値を、案件（いまのバリエーション）で上書きする。
    pub(super) fn override_series_field(&mut self, field: &InfoField, value: String) {
        if self.info.field(&field.key).is_none() {
            // バリエーションを選んでいる間は、共通にはシリーズの値のまま入れ、このバリエーションだけ値を変える。
            if let Some(common) = &mut self.variants.common_info {
                common.fields.push(field.clone());
            }
            self.info.fields.push(InfoField { value: value.clone(), ..field.clone() });
        }
        if let Some(own) = self.info.field_mut(&field.key) {
            own.value = value;
        }
        self.refresh_info();
    }

    /// 案件で上書きしていた項目を、シリーズの値に戻す（案件の項目を消す）。
    pub(super) fn back_to_series(&mut self, key: &str) {
        self.checkpoint();
        self.info.fields.retain(|f| f.key != key);
        if let Some(common) = &mut self.variants.common_info {
            common.fields.retain(|f| f.key != key);
        }
        // バリエーションの値も、もう要らない。
        for v in &mut self.variants.list {
            v.info.retain(|x| x.key != key);
        }
        self.refresh_info();
    }

    /// 案件の項目を、シリーズへ移す（値は共通の値）。
    pub(super) fn move_to_series(&mut self, key: &str) {
        let shared = self.variant_parts().info;
        let Some(field) = shared.field(key).cloned() else { return };
        let Some(mut info) = self.series_info().cloned() else { return };
        if info.field(key).is_none() {
            info.fields.push(field);
        }
        match self.set_series_info(info) {
            Ok(()) => {
                self.checkpoint();
                self.info.fields.retain(|f| f.key != key);
                if let Some(common) = &mut self.variants.common_info {
                    common.fields.retain(|f| f.key != key);
                }
                self.refresh_info();
            }
            Err(e) => self.say(e),
        }
    }

    /// 表示データの欄の上の、シリーズのまとまり。
    pub(super) fn series_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(match &self.series {
            Some(s) => t!("Series: {}", s.link.name),
            None => t!("Series: none").to_owned(),
        })
        .id_salt("info-series")
        .default_open(self.series.is_some())
        .show(ui, |ui| match self.series.clone() {
            None => self.series_join_ui(ui),
            Some(state) => self.series_state_ui(ui, &state),
        });
    }

    fn series_join_ui(&mut self, ui: &mut egui::Ui) {
        ui.weak(t!("A series groups several packages (sizes, flavours, a product line) and shares information such as the company, contacts and common notes. Values set in the series are used by every package in it; a package can still set its own."));
        let saved = self.file.path.is_some();
        if !saved {
            ui.colored_label(ui.visuals().warn_fg_color, t!("Save the project first, so the series can point to it."));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(saved, egui::Button::new(t!("New series…"))).on_hover_text(t!("Makes a series file and puts this package in it. Fields marked below move to the series")).clicked()
                && let Some(file) = self.ask_series_file(true)
            {
                let keys = self.series_move.clone();
                let name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                match self.create_series(&file, &name, &keys) {
                    Ok(()) => {
                        self.series_move.clear();
                        self.say(t!("Made the series {}", file.display()));
                    }
                    Err(e) => self.say(e),
                }
            }
            if ui.add_enabled(saved, egui::Button::new(t!("Join a series…"))).clicked()
                && let Some(file) = self.ask_series_file(false)
            {
                match self.join_series(&file) {
                    Ok(()) => self.say(t!("Joined the series {}", file.display())),
                    Err(e) => self.say(e),
                }
            }
        });
        // 新しいシリーズへ移す項目を選ぶ。
        let shared = self.variant_parts().info;
        if saved && !shared.fields.is_empty() {
            ui.label(t!("Move to the new series (shared by every package):"));
            ui.horizontal_wrapped(|ui| {
                for field in &shared.fields {
                    let mut on = self.series_move.contains(&field.key);
                    let name = if field.label.trim().is_empty() { field.key.clone() } else { field.label.clone() };
                    if ui.checkbox(&mut on, name).changed() {
                        if on {
                            self.series_move.push(field.key.clone());
                        } else {
                            self.series_move.retain(|k| k != &field.key);
                        }
                    }
                }
            });
        }
    }

    fn series_state_ui(&mut self, ui: &mut egui::Ui, state: &SeriesState) {
        match &state.problem {
            Some(problem) => {
                ui.colored_label(ui.visuals().warn_fg_color, problem);
                ui.weak(t!("Copy of the series information from {}", state.link.updated.get(..10).unwrap_or(&state.link.updated)));
                if ui.button(t!("Find the series file…")).clicked()
                    && let Some(file) = self.ask_series_file(false)
                    && let Err(e) = self.relocate_series(&file)
                {
                    self.say(e);
                }
            }
            None => {
                ui.weak(state.file.as_deref().map(|f| f.display().to_string()).unwrap_or_else(|| state.link.path.clone()));
            }
        }
        // 入っている案件（ほかの案件を、タブで開く）。
        if let (Some(series), Some(file)) = (&state.series, &state.file) {
            ui.label(t!("Packages in this series ({})", series.members.len()));
            let me = self.file.path.clone();
            let mut open = None;
            for i in 0..series.members.len() {
                let Some(path) = series.member_file(file, i) else { continue };
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let exists = path.exists();
                let is_me = me.as_deref().is_some_and(|m| series.index_of(file, m) == Some(i));
                ui.horizontal(|ui| {
                    if is_me {
                        ui.label(egui::RichText::new(format!("● {name}")).strong()).on_hover_text(t!("This package"));
                    } else if exists {
                        if ui.link(&name).on_hover_text(t!("Open in a new tab")).clicked() {
                            open = Some(path.clone());
                        }
                    } else {
                        ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {name}")).on_hover_text(t!("Not found: {}", path.display()));
                    }
                });
            }
            if let Some(path) = open {
                self.request_open(Some(path));
            }
        }
        if state.file.is_some() && state.problem.is_none() {
            self.series_values_ui(ui, state);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(t!("Leave the series")).on_hover_text(t!("Takes this package out of the series. The inherited values stay in the package as its own")).clicked() {
                match self.leave_series(true) {
                    Ok(()) => self.say(t!("Left the series")),
                    Err(e) => self.say(e),
                }
            }
        });
    }

    /// シリーズ自体の表示データを直す（すべてのパッケージに効くので、「シリーズに保存」で書く）。
    fn series_values_ui(&mut self, ui: &mut egui::Ui, state: &SeriesState) {
        egui::CollapsingHeader::new(t!("Edit the series information")).id_salt("series-values").show(ui, |ui| {
            ui.weak(t!("These values are used by every package in the series, unless a package sets its own."));
            let mut draft = self.series_edit.clone().unwrap_or_else(|| state.link.info.clone());
            let mut remove = None;
            for (i, field) in draft.fields.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut field.label).desired_width(120.0).hint_text(t!("Label")));
                    if ui.small_button("✕").on_hover_text(t!("Remove this field from the series")).clicked() {
                        remove = Some(i);
                    }
                });
                ui.add(egui::TextEdit::multiline(&mut field.value).desired_rows(1).desired_width(f32::INFINITY));
            }
            if let Some(i) = remove {
                draft.fields.remove(i);
            }
            let changed = draft != state.link.info;
            if changed {
                self.series_edit = Some(draft.clone());
            } else {
                self.series_edit = None;
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(changed, egui::Button::new(t!("Save to the series"))).on_hover_text(t!("Writes the series file now. Every package in the series uses the new values")).clicked() {
                    match self.set_series_info(draft) {
                        Ok(()) => {
                            self.series_edit = None;
                            self.say(t!("Saved the series information"));
                        }
                        Err(e) => self.say(e),
                    }
                }
                if ui.add_enabled(changed, egui::Button::new(t!("Discard"))).clicked() {
                    self.series_edit = None;
                }
            });
        });
    }

    /// シリーズのファイルを選んでもらう（`new` なら保存の場所）。
    fn ask_series_file(&mut self, new: bool) -> Option<PathBuf> {
        if let Some(answer) = self.file.answer_series.take() {
            return Some(answer);
        }
        let filter = t!("PAKENOBA series");
        let mut dialog = rfd::FileDialog::new().add_filter(filter, &[series::SERIES_EXTENSION]);
        if let Some(dir) = self.file.path.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(dir);
        }
        if new {
            let name = format!("{}.{}", t!("series"), series::SERIES_EXTENSION);
            dialog.set_title(t!("New series")).set_file_name(name).save_file().map(|p| if p.extension().is_some_and(|e| e == series::SERIES_EXTENSION) { p } else { p.with_extension(series::SERIES_EXTENSION) })
        } else {
            dialog.set_title(t!("Choose a series")).pick_file()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pakenoba_core::info::FieldKind;

    fn field(key: &str, value: &str) -> InfoField {
        InfoField { key: key.into(), label: key.into(), value: value.into(), kind: FieldKind::Text, required: false }
    }

    #[test]
    fn シリーズを作り_受け継ぎ_ほかの案件も入り_値の変更が届く() {
        let dir = std::env::temp_dir().join(format!("pakenoba-app-series-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("s")).unwrap();
        let series_file = dir.join("brand.pknbs");

        // 案件 S: 事業者と型番。事業者をシリーズへ移す。
        let mut s = App::new(&super::super::Initial::default());
        s.info.fields = vec![field("maker", "パケノバ"), field("model", "S-01")];
        s.file.path = Some(dir.join("s/s.pknb"));
        s.create_series(&series_file, "スピーカー", &["maker".into()]).unwrap();
        assert_eq!(s.info.fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(), ["model"], "移した項目は案件から消える");
        assert_eq!(s.effective_info().field("maker").unwrap().value, "パケノバ", "シリーズから受け継ぐ");
        let project = s.project().unwrap();
        assert_eq!(project.series.as_ref().unwrap().path, "../brand.pknbs");
        assert_eq!(project.series.as_ref().unwrap().info.field("maker").unwrap().value, "パケノバ", "写しを入れる");

        // 案件 M: シリーズに入る。
        let mut m = App::new(&super::super::Initial::default());
        m.file.path = Some(dir.join("m.pknb"));
        m.info.fields = vec![field("model", "M-01")];
        m.join_series(&series_file).unwrap();
        assert_eq!(m.series.as_ref().unwrap().series.as_ref().unwrap().members, ["s/s.pknb", "m.pknb"]);
        assert_eq!(m.effective_info().field("maker").unwrap().value, "パケノバ");

        // M で上書き、戻す。
        let maker = m.effective_info().field("maker").unwrap().clone();
        m.override_series_field(&maker, "パケノバ M 事業部".into());
        assert_eq!(m.effective_info().field("maker").unwrap().value, "パケノバ M 事業部");
        m.back_to_series("maker");
        assert_eq!(m.effective_info().field("maker").unwrap().value, "パケノバ");

        // M でシリーズの値を変えると、ファイルに書かれ、S には次に見に行ったときに届く。
        let mut info = m.series_info().unwrap().clone();
        info.field_mut("maker").unwrap().value = "株式会社パケノバ".into();
        m.set_series_info(info).unwrap();
        // 同じ秒の中の書き込みでも分かるように、見に行く時刻を強める。
        s.series.as_mut().unwrap().seen = None;
        s.poll_series(true);
        assert_eq!(s.effective_info().field("maker").unwrap().value, "株式会社パケノバ");

        // ファイルが見つからなければ、写しを使う。
        std::fs::rename(&series_file, dir.join("moved.pknbs")).unwrap();
        s.poll_series(true);
        let state = s.series.as_ref().unwrap();
        assert!(state.problem.is_some());
        assert_eq!(s.effective_info().field("maker").unwrap().value, "株式会社パケノバ");
        s.relocate_series(&dir.join("moved.pknbs")).unwrap();
        assert_eq!(s.series.as_ref().unwrap().link.path, "../moved.pknbs");

        // 抜けると、受け継いだ値は案件の値として残る。
        s.leave_series(true).unwrap();
        assert!(s.series.is_none());
        assert_eq!(s.info.field("maker").unwrap().value, "株式会社パケノバ");
        assert_eq!(Series::open(&dir.join("moved.pknbs")).unwrap().series.members, ["m.pknb"], "シリーズからも外れる");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn 見本のシリーズを作る() {
        let dir = PathBuf::from("/tmp/series-sample");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("S")).unwrap();
        std::fs::create_dir_all(dir.join("M")).unwrap();
        let file = dir.join("スピーカー.pknbs");
        for (i, size) in ["S", "M"].iter().enumerate() {
            let mut app = App::new(&super::super::Initial::default());
            app.add_info_block(None, None, Some([80.0, 60.0]));
            for (k, l, v) in [("product", "品名", "USB スピーカー"), ("model", "型番", &format!("USP-01/{size}") as &str), ("maker", "製造・販売元", "株式会社パケノバ"), ("contact", "問い合わせ先", "support@example.com")] {
                if let Some(f) = app.info.field_mut(k) {
                    f.label = l.into();
                    f.value = v.into();
                }
            }
            app.info.fields.retain(|f| ["product", "model", "maker", "contact"].contains(&f.key.as_str()));
            let path = dir.join(size).join(format!("speaker-{size}.pknb"));
            app.file.path = Some(path.clone());
            if i == 0 {
                app.create_series(&file, "USB スピーカー", &["maker".into(), "contact".into()]).unwrap();
            } else {
                app.info.fields.retain(|f| f.key != "maker" && f.key != "contact");
                app.join_series(&file).unwrap();
            }
            app.project().unwrap().save(&path).unwrap();
        }
    }
}
