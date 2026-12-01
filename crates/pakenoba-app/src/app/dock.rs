//! デザインの工程のパネルの組み替え（Photoshop のパネルとワークスペースと同じ考え方）。
//!
//! - 部品は craft-ui の docking（PhotoCraft と同じもの）。並び（`Workspace`）はパケノバが持ち、描くのと
//!   ドラッグなどの操作は部品が行う。操作は `DockOutput::actions` で返り、ここで並びに当てる。
//! - パネルは 6 つ: 立体・展開図（真ん中。動かせない、閉じられない）、プロパティ、レイヤー、作業の履歴、素材、
//!   エージェント。タブをドラッグして別の組にまとめる・分ける、上下左右に分ける、浮かせて別の窓にする、
//!   列をアイコンにたたむ、ができる。
//! - 道具の帯（左端）は、組み替えの外に置いたまま（いつも同じ場所）。
//! - 並びは、データのフォルダの `layouts.json` に覚える（いまの並びと、名前を付けて保存した並び）。
//!   「表示 → パネルの並び」で、保存、切り替え、既定に戻す、消す。

use std::path::PathBuf;

use craft_ui::docking::{Column, DockArea, DockContent, DockHeights, DockStyle, Group, Layout, Node, PanelLimits, Permissions, Side, Workspace};
use craft_ui::layout::{SplitAxis, SplitSize};
use eframe::egui;
use pakenoba_i18n::t;
use serde::{Deserialize, Serialize};

use super::App;

/// パネルの印（ファイルに書く名前。訳さない）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PanelId {
    Canvas,
    Properties,
    Layers,
    History,
    Assets,
    Agent,
}

impl PanelId {
    pub const ALL: [PanelId; 6] = [PanelId::Canvas, PanelId::Properties, PanelId::Layers, PanelId::History, PanelId::Assets, PanelId::Agent];

    pub fn label(self) -> &'static str {
        match self {
            PanelId::Canvas => t!("Box and dieline"),
            PanelId::Properties => t!("Properties"),
            PanelId::Layers => t!("Layers"),
            PanelId::History => t!("Undo history"),
            PanelId::Assets => t!("Assets"),
            PanelId::Agent => t!("Agent"),
        }
    }
}

/// 立体と展開図は動かせない。ほかは、動かす、浮かせる、閉じる、が自由。
fn permissions(panel: &PanelId) -> Permissions {
    match panel {
        PanelId::Canvas => Permissions { accepts_splits: true, ..Permissions::PROTECTED },
        _ => Permissions::default(),
    }
}

/// 既定の並び（いままでの画面と同じ）: 左に素材、真ん中に立体と展開図、右にプロパティとレイヤー（作業の履歴は
/// レイヤーと同じ組）、右端にエージェント。素材とエージェントは、はじめは閉じておく（`DockState::new`）。
pub(super) fn default_layout() -> Layout<PanelId> {
    let group = |panels: &[PanelId]| Group::new(panels.to_vec(), 0);
    let left = Node::Dock { side: Side::Start, columns: vec![Column::new(vec![group(&[PanelId::Assets])], 236.0)] };
    let right = Node::Dock {
        side: Side::End,
        // 窓の端から内側への順。
        columns: vec![Column::new(vec![group(&[PanelId::Agent])], 340.0), Column::new(vec![group(&[PanelId::Properties]), group(&[PanelId::Layers, PanelId::History])], 314.0)],
    };
    let canvas = Node::Tabs { panels: vec![PanelId::Canvas], active: 0 };
    let middle = Node::Split { axis: SplitAxis::Horizontal, size: SplitSize::FixedSecond(314.0 + 340.0), first: Box::new(canvas), second: Box::new(right) };
    Layout { root: Some(Node::Split { axis: SplitAxis::Horizontal, size: SplitSize::FixedFirst(236.0), first: Box::new(left), second: Box::new(middle) }), floating: Vec::new() }
}

/// 名前を付けて保存した並び。
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Saved {
    pub name: String,
    pub workspace: Workspace<PanelId>,
}

/// ファイル（`layouts.json`）の形。
#[derive(Serialize, Deserialize)]
struct Stored {
    current: Workspace<PanelId>,
    #[serde(default)]
    saved: Vec<Saved>,
}

/// パネルの並びの状態。
pub(super) struct DockState {
    pub workspace: Workspace<PanelId>,
    pub saved: Vec<Saved>,
    /// 覚える場所（None なら覚えない。試験のとき）。
    file: Option<PathBuf>,
    /// 名前を付けて保存する窓（打っている名前）。
    pub naming: Option<String>,
    /// 前のフレームで、素材とエージェントが開いていたか（ほかの場所でのボタンとメニューとの同期のため）。
    synced: Option<(bool, bool)>,
}

impl DockState {
    /// 起動したときに読む。読めなければ既定の並び。
    pub fn load(folder: Option<PathBuf>) -> DockState {
        let file = folder.map(|dir| dir.join("layouts.json"));
        let stored = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|text| serde_json::from_str::<Stored>(&text).ok());
        let default = Workspace::new(default_layout());
        let (mut workspace, saved) = match stored {
            Some(s) if s.current.validate().is_ok() => (s.current, s.saved.into_iter().filter(|x| x.workspace.validate().is_ok()).collect()),
            _ => (default.clone(), Vec::new()),
        };
        // 知らないパネルは隠し、足りないパネルは既定の場所に戻す（版が変わってパネルが増減しても読めるように）。
        workspace.reconcile(|p| PanelId::ALL.contains(p), permissions, &default);
        DockState { workspace, saved, file, naming: None, synced: None }
    }

    fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let text = serde_json::to_string_pretty(&Stored { current: self.workspace.clone(), saved: self.saved.clone() }).map_err(|e| e.to_string())?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(file, text).map_err(|e| t!("Could not save the panel layout: {e}"))
    }

    /// そのパネルが出ているか。
    pub fn shown(&self, panel: PanelId) -> bool {
        !self.workspace.hidden.iter().any(|(p, _)| *p == panel)
    }

    /// パネルを出す・隠す。
    pub fn set_shown(&mut self, panel: PanelId, shown: bool) {
        if self.shown(panel) != shown {
            let _ = self.workspace.set_visible(panel, shown, Some(PanelId::Properties), permissions);
        }
    }
}

/// パネルの中身を描く（App を借りる）。
struct Content<'a> {
    app: &'a mut App,
    frame: &'a mut eframe::Frame,
}

impl DockContent<PanelId> for Content<'_> {
    fn body(&mut self, ui: &mut egui::Ui, panel: &PanelId) {
        match panel {
            PanelId::Canvas => self.app.views(ui, self.frame),
            PanelId::Properties => self.app.properties_body(ui),
            PanelId::Layers => self.app.layers(ui),
            PanelId::History => self.app.history_list(ui),
            PanelId::Assets => {
                egui::Frame::new().inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| self.app.assets_body(ui));
            }
            PanelId::Agent => {
                egui::Frame::new().inner_margin(egui::Margin::same(6)).show(ui, |ui| self.app.agent_body(ui));
            }
        }
    }

    fn logical_label(&self, panel: &PanelId) -> String {
        panel.label().to_owned()
    }

    fn permissions(&self, panel: &PanelId) -> Permissions {
        permissions(panel)
    }

    fn limits(&self, panel: &PanelId) -> PanelLimits {
        let min = match panel {
            PanelId::Canvas => egui::vec2(240.0, 200.0),
            PanelId::Agent => egui::vec2(260.0, 200.0),
            PanelId::Properties | PanelId::Assets => egui::vec2(200.0, 80.0),
            PanelId::Layers | PanelId::History => egui::vec2(220.0, 140.0),
        };
        PanelLimits { min, ..Default::default() }
    }

    fn dock_heights(&self, panel: &PanelId) -> Option<DockHeights> {
        // 右の列では、レイヤーの組が残りの高さを取り、プロパティは中身に合わせる（いままでと同じ分け方）。
        match panel {
            PanelId::Layers | PanelId::History => Some(DockHeights::new(380.0).compact(220.0).fill(380.0)),
            PanelId::Properties => Some(DockHeights::new(300.0).compact(140.0)),
            _ => None,
        }
    }

    fn floating_size(&self, panel: &PanelId) -> Option<egui::Vec2> {
        Some(match panel {
            PanelId::Agent => egui::vec2(360.0, 520.0),
            PanelId::Assets => egui::vec2(260.0, 520.0),
            _ => egui::vec2(314.0, 420.0),
        })
    }

    fn allow_native(&self, panel: &PanelId) -> bool {
        *panel != PanelId::Canvas
    }
}

impl App {
    /// デザインの工程の、道具の帯より右（パネルの組み替えの範囲）を描く。
    pub(super) fn dock_area(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // ほかの場所（道具の帯の素材のボタン、メニュー、上の帯のエージェント）で開け閉めしたら、並びにも映す。
        let now = (self.assets_open, self.agent.open);
        if self.dock.synced != Some(now) {
            self.dock.set_shown(PanelId::Assets, now.0);
            self.dock.set_shown(PanelId::Agent, now.1);
        }
        let style = DockStyle::from_ui(ui);
        let layout = self.dock.workspace.layout.clone();
        let out = {
            let mut content = Content { app: self, frame };
            DockArea::new(egui::Id::unique("pakenoba-dock")).show_content(ui, &layout, &style, &mut content)
        };
        if !out.actions.is_empty() {
            if let Err(e) = self.dock.workspace.apply_all(out.actions, permissions) {
                self.say(t!("Could not move the panel: {e:?}"));
            }
            if let Err(e) = self.dock.save() {
                self.say(e);
            }
        }
        // パネルの × やメニューで閉じたら、ボタンとメニューの印も合わせる。
        self.assets_open = self.dock.shown(PanelId::Assets);
        self.agent.open = self.dock.shown(PanelId::Agent);
        self.dock.synced = Some((self.assets_open, self.agent.open));
        self.layout_name_window(ui.ctx());
    }

    /// 「表示 → パネル」と「表示 → パネルの並び」のメニュー。
    pub(super) fn dock_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(t!("Panels"), |ui| {
            for panel in PanelId::ALL.into_iter().filter(|p| *p != PanelId::Canvas) {
                let mut shown = self.dock.shown(panel);
                if ui.checkbox(&mut shown, panel.label()).clicked() {
                    self.dock.set_shown(panel, shown);
                    match panel {
                        PanelId::Assets => self.assets_open = shown,
                        PanelId::Agent => self.agent.open = shown,
                        _ => {}
                    }
                    self.dock.synced = Some((self.assets_open, self.agent.open));
                    self.save_dock();
                }
            }
        });
        ui.menu_button(t!("Panel layout"), |ui| {
            let mut chosen = None;
            for (i, saved) in self.dock.saved.iter().enumerate() {
                if ui.button(&saved.name).clicked() {
                    chosen = Some(i);
                    ui.close();
                }
            }
            if !self.dock.saved.is_empty() {
                ui.separator();
            }
            if ui.button(t!("Save this layout…")).on_hover_text(t!("Keep the current arrangement of panels under a name, to switch back to it later")).clicked() {
                self.dock.naming = Some(String::new());
                ui.close();
            }
            if ui.button(t!("Back to the default layout")).clicked() {
                self.reset_dock();
                ui.close();
            }
            if !self.dock.saved.is_empty() {
                ui.menu_button(t!("Delete a saved layout"), |ui| {
                    let mut gone = None;
                    for (i, saved) in self.dock.saved.iter().enumerate() {
                        if ui.button(&saved.name).clicked() {
                            gone = Some(i);
                            ui.close();
                        }
                    }
                    if let Some(i) = gone {
                        self.dock.saved.remove(i);
                        self.save_dock();
                    }
                });
            }
            if let Some(i) = chosen {
                self.use_layout(i);
            }
        });
    }

    fn save_dock(&mut self) {
        if let Err(e) = self.dock.save() {
            self.say(e);
        }
    }

    /// 保存した並びに切り替える。
    pub(super) fn use_layout(&mut self, index: usize) {
        let Some(saved) = self.dock.saved.get(index).cloned() else { return };
        let mut workspace = saved.workspace;
        workspace.reconcile(|p| PanelId::ALL.contains(p), permissions, &Workspace::new(default_layout()));
        self.dock.workspace = workspace;
        self.dock.synced = None;
        self.assets_open = self.dock.shown(PanelId::Assets);
        self.agent.open = self.dock.shown(PanelId::Agent);
        self.save_dock();
        self.say(t!("Switched to the panel layout {}.", saved.name));
    }

    /// 既定の並びに戻す。
    pub(super) fn reset_dock(&mut self) {
        self.dock.workspace = Workspace::new(default_layout());
        self.dock.set_shown(PanelId::Assets, false);
        self.dock.set_shown(PanelId::Agent, false);
        (self.assets_open, self.agent.open) = (false, false);
        self.dock.synced = None;
        self.save_dock();
    }

    /// いまの並びを、名前を付けて保存する（同じ名前なら置き換える）。
    pub(super) fn save_layout_as(&mut self, name: &str) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let entry = Saved { name: name.clone(), workspace: self.dock.workspace.clone() };
        match self.dock.saved.iter_mut().find(|s| s.name == name) {
            Some(old) => *old = entry,
            None => self.dock.saved.push(entry),
        }
        self.save_dock();
        self.say(t!("Saved the panel layout {name}."));
    }

    fn layout_name_window(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.dock.naming.take() else { return };
        let typed = !name.trim().is_empty();
        let buttons = [super::dialog::Button::accept(t!("Save"), typed), super::dialog::Button::cancel(t!("Cancel"))];
        let picked = super::dialog::show(ctx, "layout-name", t!("Save this layout"), 380.0, &buttons, |ui| {
            ui.label(egui::RichText::new(t!("Name")).color(super::theme::MUTED));
            let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY).hint_text(t!("e.g. Laptop, Two screens")));
            if !field.has_focus() && name.is_empty() {
                field.request_focus();
            }
            if self.dock.saved.iter().any(|s| s.name == name.trim()) {
                ui.small(egui::RichText::new(t!("A layout with this name is replaced.")).color(super::theme::WARN));
            }
        });
        match picked.map(|i| buttons[i].role) {
            Some(super::dialog::Role::Accept) => self.save_layout_as(&name),
            Some(_) => {}
            None => self.dock.naming = Some(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panels_of(layout: &Layout<PanelId>) -> Vec<PanelId> {
        fn walk(node: &Node<PanelId>, out: &mut Vec<PanelId>) {
            match node {
                Node::Split { first, second, .. } => {
                    walk(first, out);
                    walk(second, out);
                }
                Node::Tabs { panels, .. } => out.extend(panels.iter().copied()),
                Node::Stack { entries } => out.extend(entries.iter().map(|e| e.panel)),
                Node::Dock { columns, .. } => out.extend(columns.iter().flat_map(|c| c.groups.iter().flat_map(|g| g.panels.iter().copied()))),
                _ => {}
            }
        }
        let mut out = Vec::new();
        if let Some(root) = &layout.root {
            walk(root, &mut out);
        }
        out
    }

    #[test]
    fn 既定の並びは正しく_どのパネルも1回だけ() {
        let workspace = Workspace::new(default_layout());
        assert!(workspace.validate().is_ok());
        let mut panels = panels_of(&workspace.layout);
        panels.sort_by_key(|p| PanelId::ALL.iter().position(|x| x == p));
        assert_eq!(panels, PanelId::ALL);
    }

    #[test]
    fn 隠して出すと元の場所に戻り_保存して読み戻せる() {
        let dir = std::env::temp_dir().join(format!("pakenoba-dock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut state = DockState::load(Some(dir.clone()));
        state.set_shown(PanelId::Agent, false);
        assert!(!state.shown(PanelId::Agent));
        assert!(!panels_of(&state.workspace.layout).contains(&PanelId::Agent));
        // 作業の履歴を、プロパティの組へ移す。
        state
            .workspace
            .apply(craft_ui::docking::Action::Move { panel: PanelId::History, anchor: PanelId::Properties, placement: craft_ui::docking::Placement::Tab { before: None } }, permissions)
            .expect("moved");
        state.saved.push(Saved { name: "ノート".to_owned(), workspace: state.workspace.clone() });
        state.save().unwrap();
        let again = DockState::load(Some(dir.clone()));
        assert!(!again.shown(PanelId::Agent));
        assert_eq!(again.saved.len(), 1);
        assert!(again.workspace.layout == state.workspace.layout);
        let mut shown = again;
        shown.set_shown(PanelId::Agent, true);
        assert!(panels_of(&shown.workspace.layout).contains(&PanelId::Agent));
        // 立体と展開図は閉じられない。
        assert!(shown.workspace.set_visible(PanelId::Canvas, false, None, permissions).is_err() || shown.shown(PanelId::Canvas));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
