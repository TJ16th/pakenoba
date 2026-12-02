//! レイヤーのコピーと貼り付け（タブをまたいで、ほかのパッケージへも）。
//!
//! - Ctrl+C で、選んでいるレイヤー（グループなら中身ごと）を、アプリの中のクリップボードに取る。
//!   取るのは、いま見ているバリエーションの姿。
//! - Ctrl+V で、いまのタブに貼る。別のタブへ移ってから貼れば、ほかのパッケージへの複製になる。
//!   右クリックの「ほかのパッケージへ複製 ▸」は、取って、そのタブへ移り、貼るまでを 1 回で行う。
//! - 面は名前で合わせる（「正面」なら正面の、面の中の同じ位置）。同じ名前の面がなければ、いちばん大きい面の中央。
//!   面より大きい柄は、縦横の比を保って面に収める。
//! - いっしょに運ぶもの: 画像の素材（貼った先の案件の素材に入れる）、つないだ箔押しなどの加工、マスク、
//!   ラベル枠の項目（貼った先にない項目は、値ごと足す）。

use pakenoba_core::info::InfoField;
use pakenoba_core::material::Finish;
use pakenoba_core::template::Role;
use pakenoba_i18n::t;
use serde_json::{Value, json};

use super::App;
use super::assets::Asset;
use crate::paint::{Picture, Placed};

/// 取ったレイヤー 1 つ。柄と、置いた面の名前、面の大きさ（mm）、面の「上」の向き（`Surface::up`）。
type Taken = (Placed, String, [f32; 2], f32);

/// 取ったレイヤー。
pub(super) struct Clip {
    /// 取った順（下から上）。
    layers: Vec<Taken>,
    /// 画像の柄が使っている素材。
    assets: Vec<Asset>,
    /// 取ったレイヤーにつないだ加工。
    finishes: Vec<Finish>,
    /// ラベル枠が使う項目（値つき）。
    fields: Vec<InfoField>,
    /// 取った案件の名前（知らせに使う）。
    from: String,
}

fn copy_asset(a: &Asset) -> Asset {
    Asset { name: a.name.clone(), picture: a.picture.clone(), size: a.size, thumb: None, bundled: a.bundled, stored: a.stored.clone() }
}

impl App {
    /// 選んでいるレイヤーを取る。取った数。
    pub(super) fn copy_layers(&mut self) -> usize {
        let mut chosen = self.selection();
        for header in chosen.clone() {
            if matches!(self.decals[header].picture, Picture::Group { .. }) {
                chosen.extend(crate::paint::members_of(&self.decals, header));
            }
        }
        chosen.sort_unstable();
        chosen.dedup();
        if chosen.is_empty() {
            return 0;
        }
        self.ensure_ids();
        let min_depth = chosen.iter().map(|&i| self.decals[i].layer.depth).min().unwrap_or(0);
        let mut layers = Vec::new();
        let mut assets: Vec<Asset> = Vec::new();
        for &i in &chosen {
            let mut placed = self.decals[i].clone();
            placed.layer.depth -= min_depth;
            let panel = self.template.panels.get(placed.decal.panel).map(|p| p.name.to_owned()).unwrap_or_default();
            let room = if placed.decal.panel < self.template.panels.len() { self.panel_size(placed.decal.panel) } else { [0.0, 0.0] };
            if let Some(a) = self.asset_of(&placed.picture)
                && !assets.iter().any(|x| super::variants::same_picture(&x.picture, &self.assets[a].picture))
            {
                assets.push(copy_asset(&self.assets[a]));
            }
            let up = self.surface.up(placed.decal.panel, placed.back);
            layers.push((placed, panel, room, up));
        }
        let ids: Vec<u32> = layers.iter().map(|(p, ..)| p.layer.id).collect();
        let finishes = self.finishes.iter().filter(|f| ids.contains(&f.link)).cloned().collect();
        let info = self.effective_info();
        let mut fields: Vec<InfoField> = Vec::new();
        for (placed, ..) in &layers {
            if let Picture::Info(art) = &placed.picture {
                for f in art.slot.pick(&info) {
                    if !fields.iter().any(|x| x.key == f.key) {
                        fields.push(f.clone());
                    }
                }
            }
        }
        let n = layers.len();
        self.clip = Some(Clip { layers, assets, finishes, fields, from: self.project_name() });
        n
    }

    /// いちばん大きい面（柄を置ける面のうち、外接する四角の面積で）。
    fn largest_face(&self) -> usize {
        let panels = &self.template.panels;
        (0..panels.len())
            .filter(|&i| panels[i].role == Role::Face)
            .max_by(|&a, &b| {
                let area = |i: usize| {
                    let s = self.panel_size(i);
                    s[0] * s[1]
                };
                area(a).total_cmp(&area(b))
            })
            .unwrap_or(0)
    }

    /// 取ったレイヤーを、いまの案件に貼る。貼った数。
    pub(super) fn paste_layers(&mut self) -> usize {
        let Some(clip) = self.clip.take() else { return 0 };
        let n = self.paste_clip(&clip);
        let from = clip.from.clone();
        self.clip = Some(clip);
        if n > 0 {
            let here = self.project_name();
            self.say(if from == here { t!("Pasted {n} layer(s).") } else { t!("Pasted {n} layer(s) from {from}.") });
        }
        n
    }

    fn paste_clip(&mut self, clip: &Clip) -> usize {
        if clip.layers.is_empty() {
            return 0;
        }
        self.checkpoint();
        // 素材（まだなければ足す）。
        for a in &clip.assets {
            if self.asset_of(&a.picture).is_none() {
                self.assets.push(copy_asset(a));
            }
        }
        // ラベル枠の項目（まだなければ、値ごと足す）。
        let mut added_fields = 0;
        for f in &clip.fields {
            if self.info.field(&f.key).is_none() && self.series_info().is_none_or(|s| s.field(&f.key).is_none()) {
                self.info.fields.push(f.clone());
                added_fields += 1;
            }
        }
        let fallback = self.largest_face();
        let start = self.decals.len();
        let mut old_ids = Vec::new();
        for (placed, panel, room, up) in &clip.layers {
            let mut placed = placed.clone();
            old_ids.push(placed.layer.id);
            placed.layer.id = 0;
            match self.template.panels.iter().position(|p| p.name == panel.as_str()) {
                Some(i) => {
                    placed.decal.panel = i;
                    // 型が違うと、同じ名前の面でも、展開図での向きが違うことがある（差し込み箱とゲーブル型の天面など）。
                    // 箱の上で同じ向きに見えるように、面の「上」の違いだけ回し、面の中の位置も回す。
                    let turn = self.surface.up(i, placed.back) - up;
                    if turn.abs() > 1e-4 {
                        let here = self.panel_size(i);
                        let (s, c) = turn.sin_cos();
                        let d = [(placed.decal.at[0] - 0.5) * room[0], (placed.decal.at[1] - 0.5) * room[1]];
                        let d = [d[0] * c - d[1] * s, d[0] * s + d[1] * c];
                        placed.decal.at = [(0.5 + d[0] / here[0].max(1e-3)).clamp(0.0, 1.0), (0.5 + d[1] / here[1].max(1e-3)).clamp(0.0, 1.0)];
                        placed.decal.angle += turn;
                    }
                }
                None => {
                    // 同じ名前の面がなければ、いちばん大きい面の中央へ。向きは、面の「上」に合わせ直す
                    // （差し込み箱の上のフタ（上が逆向き）から、ゲーブル型の正面へ移るときなど）。
                    placed.decal.panel = fallback;
                    placed.decal.at = [0.5, 0.5];
                    placed.decal.angle += self.surface.up(fallback, placed.back) - up;
                }
            }
            // 面より大きければ、縦横の比を保って収める（面の 95 %）。
            if crate::paint::is_artwork(&placed.picture) {
                let here = self.panel_size(placed.decal.panel);
                let k = (here[0] * 0.95 / placed.decal.size[0]).min(here[1] * 0.95 / placed.decal.size[1]);
                if k < 1.0 && (here[0] < room[0] - 0.01 || here[1] < room[1] - 0.01 || placed.decal.panel == fallback) {
                    placed.decal.size = [placed.decal.size[0] * k, placed.decal.size[1] * k];
                }
            }
            if let Picture::Info(art) = &placed.picture {
                placed.picture = Picture::Info(std::sync::Arc::new(crate::infoblock::InfoArt::waiting(&art.slot)));
            }
            self.decals.push(placed);
        }
        self.ensure_ids();
        // つないだ加工は、新しいレイヤーの印につなぎ直す。
        for f in &clip.finishes {
            if let Some(k) = old_ids.iter().position(|&id| id == f.link) {
                let mut f = f.clone();
                f.id = 0;
                f.link = self.decals[start + k].layer.id;
                self.finishes.push(f);
            }
        }
        self.ensure_finish_ids();
        let n = self.decals.len() - start;
        self.select_only(Some(self.decals.len() - 1));
        self.extra = (start..self.decals.len() - 1).collect();
        (self.art_dirty, self.back_dirty) = (true, true);
        self.refresh_info();
        if added_fields > 0 {
            self.say(t!("Added {added_fields} field(s) to the product information for the pasted info block(s)."));
        }
        n
    }

    /// 開いているタブ（番号と名前）。いまのタブも含む。
    pub(super) fn tab_list(&self) -> Vec<(usize, String, bool)> {
        self.tabs.names(self.project_name())
    }

    /// 選んでいるレイヤーを、タブ `index` の案件に複製する（そのタブへ移る）。
    pub(super) fn duplicate_to_tab(&mut self, index: usize) {
        if self.copy_layers() == 0 {
            return;
        }
        if self.switch_tab(index) {
            self.go_to(super::Workspace::Design);
            self.paste_layers();
        }
    }

    /// 右クリックのメニューの「ほかのパッケージへ複製 ▸」。
    pub(super) fn duplicate_menu(&mut self, ui: &mut eframe::egui::Ui) {
        let others: Vec<(usize, String)> = self.tab_list().into_iter().filter(|(_, _, active)| !active).map(|(i, name, _)| (i, name)).collect();
        if ui.add(eframe::egui::Button::new(t!("Copy")).shortcut_text("Ctrl+C")).clicked() {
            let n = self.copy_layers();
            self.say(t!("Copied {n} layer(s). Paste with Ctrl+V, here or in another tab."));
            ui.close();
        }
        if self.clip.is_some() && ui.add(eframe::egui::Button::new(t!("Paste")).shortcut_text("Ctrl+V")).clicked() {
            self.paste_layers();
            ui.close();
        }
        ui.add_enabled_ui(!others.is_empty(), |ui| {
            ui.menu_button(t!("Duplicate to another package"), |ui| {
                for (i, name) in others {
                    if ui.button(name).clicked() {
                        // タブを移ると、いま描いている欄の柄の番号が変わるので、次のフレームのはじめに行う。
                        self.duplicate_to = Some(i);
                        ui.close();
                    }
                }
            })
            .response
            .on_disabled_hover_text(t!("Open another package in a tab first"));
        });
    }

    /// コマンド: レイヤーを取る。
    pub(super) fn cmd_copy_layers(&mut self, ids: &[usize]) -> Result<Value, String> {
        self.select_only(ids.first().copied());
        self.extra = ids.iter().skip(1).copied().collect();
        let n = self.copy_layers();
        Ok(json!({ "copied": n }))
    }

    /// コマンド: 取ったレイヤーを貼る。
    pub(super) fn cmd_paste_layers(&mut self) -> Result<Value, String> {
        if self.clip.is_none() {
            return Err(t!("Nothing has been copied. Copy layers first (layer.copy)").to_owned());
        }
        let n = self.paste_layers();
        let ids: Vec<u32> = self.decals[self.decals.len() - n..].iter().map(|d| d.layer.id).collect();
        Ok(json!({ "pasted": n, "ids": ids }))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn ほかのタブの箱へ_素材と加工とラベル枠ごと複製する() {
        let mut app = super::App::new(&super::super::Initial::default());
        let (_, text) = super::super::samples::SAMPLES[3];
        assert!(app.apply_project(pakenoba_core::project::Project::from_text(text).unwrap().project).is_empty());
        let block = app.run_command("person", "info_block.add", json!({ "panel": "背面" })).unwrap();
        app.info.field_mut("product").unwrap().value = "見本".into();
        // 加工のつながったレイヤーと、ラベル枠を選ぶ。
        let linked = app.finishes[0].link;
        let linked_count = app.finishes.iter().filter(|f| f.link == linked).count();
        let a = app.decals.iter().position(|d| d.layer.id == linked).unwrap();
        let b = app.decals.iter().position(|d| u64::from(d.layer.id) == block["id"].as_u64().unwrap()).unwrap();
        app.select_only(Some(a));
        app.extra = vec![b];
        assert_eq!(app.copy_layers(), 2);
        let source = app.decals.len();
        // 別のタブ（新しい案件）を開き、そこへ貼る。
        assert!(app.open_tab());
        app.new_now();
        let before = app.decals.len();
        assert_eq!(app.paste_layers(), 2);
        assert_eq!(app.decals.len(), before + 2);
        assert_eq!(app.finishes.len(), linked_count, "加工もいっしょに");
        assert!(app.finishes.iter().all(|f| app.decals.iter().any(|d| d.layer.id == f.link)), "加工は新しいレイヤーにつながる");
        assert_eq!(app.info.field("product").map(|f| f.value.as_str()), Some("見本"), "ラベルの項目も値ごと");
        // 元に戻せる。
        app.undo();
        assert_eq!(app.decals.len(), before);
        // コマンドでも。
        let pasted = app.run_command("person", "layer.paste", json!({})).unwrap();
        assert_eq!(pasted["pasted"], 2);
        // 元のタブへ戻ると、元の案件はそのまま。
        assert!(app.switch_tab(0));
        assert_eq!(app.decals.len(), source);
    }

    #[test]
    fn ベクターのレイヤーも複製できる() {
        let dir = std::env::temp_dir().join(format!("pakenoba-clip-vector-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let svg = dir.join("丸.svg");
        std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><circle cx="10" cy="10" r="8" fill="#c81e28"/></svg>"##).unwrap();
        let mut app = super::App::new(&super::super::Initial::default());
        app.new_now();
        app.add_image(&svg);
        let n = app.decals.len();
        assert!(matches!(app.decals[n - 1].picture, crate::paint::Picture::Image { vector: true, .. }), "{:?}", app.decals[n - 1].picture.label());
        app.select_only(Some(n - 1));
        assert_eq!(app.copy_layers(), 1);
        assert_eq!(app.paste_layers(), 1, "同じタブ");
        assert!(app.open_tab());
        app.new_now();
        assert_eq!(app.paste_layers(), 1, "ほかのタブ");
        let last = app.decals.last().unwrap();
        assert!(matches!(last.picture, crate::paint::Picture::Image { vector: true, .. }));
        assert!(app.asset_of(&last.picture).is_some(), "素材もいっしょに");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 型の違う箱へ_面の上の向きをそろえて貼る() {
        let mut app = super::App::new(&super::super::Initial::default());
        app.new_now();
        // 差し込み箱の上のフタに、箱の上でまっすぐ立つ向きで置く。
        let lid = app.template.panels.iter().position(|p| p.name == "上のフタ").unwrap();
        let up = app.surface.up(lid, false);
        assert!(up.abs() > 3.0, "上のフタは、展開図では逆さ");
        app.run_command("person", "decal.add", json!({ "builtin": "logo", "panel": "上のフタ" })).unwrap();
        let last = app.decals.len() - 1;
        app.decals[last].decal.angle = up;
        app.select_only(Some(last));
        assert_eq!(app.copy_layers(), 1);
        assert!(app.open_tab());
        app.new_now();
        app.run_command("person", "shape.set", json!({ "kind": "gable" })).unwrap();
        assert_eq!(app.paste_layers(), 1);
        let pasted = app.decals.last().unwrap();
        let want = app.surface.up(pasted.decal.panel, false);
        let diff = (pasted.decal.angle - want).rem_euclid(std::f32::consts::TAU);
        assert!(!(1e-3..=std::f32::consts::TAU - 1e-3).contains(&diff), "貼った先でも、まっすぐ立つ（{} と {}）", pasted.decal.angle, want);
    }
}
