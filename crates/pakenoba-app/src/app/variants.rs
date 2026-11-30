//! バリエーション（同じ型の中で、レイヤーの表示・非表示と中身だけを変えたもの。日本向けと EU 向け など）。
//!
//! 画面では、いま選んでいるバリエーションを当てた柄の並び（`App::decals`）を、ふつうに直す。
//! バリエーションを選んでいる間は、どれでもない「共通」の並びを `common` に取っておき、ほかへ移るときと保存するときに、
//! いまの並びと共通を比べて分ける。
//!
//! - 表示・非表示と中身（文字、図形、画像の素材）の違い → そのバリエーションの上書き
//! - それ以外の違い（位置、大きさ、向き、調整、マスク、名前、並び） → 共通（全部のバリエーションに効く）
//! - バリエーションを選んでいる間に足したレイヤー → 共通には隠して足す（そのバリエーションにだけ出る）。
//!   共通を選んで足したレイヤーは、全部のバリエーションに出る
//! - 消したレイヤー → 共通から消す
//! - 加工（箔押し、エンボス、部分 UV ニス、白版）も同じ決まり。表示・非表示と中身（箔の種類、うねり、高さなど）が
//!   上書きで、種類と形を借りる柄は共通
//!
//! 上書きの中身は、画面の中では絵（`Picture`）で持つ。素材の並びが変わっても、指す絵がずれないため。
//! ファイルに書くとき、読むときに、素材の番号（`Source`）と行き来する。

use std::sync::Arc;

use eframe::egui;
use pakenoba_core::info::{InfoData, InfoValue};
use pakenoba_core::material::Finish;
use pakenoba_core::project::{FinishOverride, LayerOverride, Variant};
use pakenoba_i18n::t;

use super::App;
use crate::paint::{Picture, Placed};

/// バリエーション 1 つの、画面の中での形。
#[derive(Clone)]
pub(super) struct VariantInfo {
    pub id: u32,
    pub name: String,
    /// レイヤーごとの上書き。
    pub picks: Vec<Pick>,
    /// 表示データの、このバリエーションでの値（共通と違う項目だけ）。
    pub info: Vec<InfoValue>,
    /// 加工ごとの上書き。
    pub finishes: Vec<FinishPick>,
}

/// 加工 1 つの上書き。中身は、箔の種類、うねり、高さ、デボス、縁の幅、つや消しだけを使う。
#[derive(Clone)]
pub(super) struct FinishPick {
    pub finish: u32,
    pub hidden: Option<bool>,
    pub content: Option<Finish>,
}

/// 書き出す 1 回ぶん（`App::variant_runs`）。名前はバリエーションの名前（まとめて書き出すとき）。
pub(super) struct Run {
    pub name: Option<String>,
    pub decals: Vec<Placed>,
    pub info: InfoData,
    pub finishes: Vec<Finish>,
}

impl Run {
    /// この 1 回ぶんの柄、表示データ、加工を `app` に入れる。元のものを返す（`restore` で戻す）。
    pub(super) fn swap_into(&self, app: &mut App) -> (Vec<Placed>, InfoData, Vec<Finish>) {
        let kept = (std::mem::replace(&mut app.decals, self.decals.clone()), std::mem::replace(&mut app.info, self.info.clone()), std::mem::replace(&mut app.finishes, self.finishes.clone()));
        app.refresh_info();
        kept
    }

    pub(super) fn restore(app: &mut App, kept: (Vec<Placed>, InfoData, Vec<Finish>)) {
        (app.decals, app.info, app.finishes) = kept;
    }
}

/// 共通と、全部のバリエーションの上書き（`App::variant_parts`）。
pub(super) struct Parts {
    pub decals: Vec<Placed>,
    pub list: Vec<VariantInfo>,
    pub info: InfoData,
    pub finishes: Vec<Finish>,
}

/// 加工の中身（バリエーションで上書きできるところ）が同じか。
pub(super) fn same_finish(a: &Finish, b: &Finish) -> bool {
    a.foil == b.foil && a.wave == b.wave && a.height == b.height && a.deboss == b.deboss && a.edge == b.edge && a.matte == b.matte
}

fn put_content(target: &mut Finish, content: &Finish) {
    (target.foil, target.wave, target.height, target.deboss, target.edge, target.matte) = (content.foil, content.wave, content.height, content.deboss, content.edge, content.matte);
}

/// 共通の加工に、上書きを当てる。
pub(super) fn apply_finishes(common: &[Finish], picks: &[FinishPick]) -> Vec<Finish> {
    common
        .iter()
        .map(|f| {
            let mut f = f.clone();
            if let Some(p) = picks.iter().find(|p| p.finish == f.id && f.id != 0) {
                if let Some(hidden) = p.hidden {
                    f.hidden = hidden;
                }
                if let Some(content) = &p.content {
                    put_content(&mut f, content);
                }
            }
            f
        })
        .collect()
}

/// いまの加工の並びを、共通と上書きに分ける。
pub(super) fn split_finishes(common: &[Finish], working: &[Finish]) -> (Vec<Finish>, Vec<FinishPick>) {
    let mut shared = Vec::with_capacity(working.len());
    let mut picks = Vec::new();
    for f in working {
        let Some(before) = (f.id != 0).then(|| common.iter().find(|c| c.id == f.id)).flatten() else {
            shared.push(f.clone());
            continue;
        };
        let hidden = (f.hidden != before.hidden).then_some(f.hidden);
        let content = (!same_finish(f, before)).then(|| f.clone());
        if hidden.is_some() || content.is_some() {
            picks.push(FinishPick { finish: f.id, hidden, content });
        }
        let mut kept = f.clone();
        kept.hidden = before.hidden;
        put_content(&mut kept, before);
        shared.push(kept);
    }
    (shared, picks)
}

/// バリエーションを選んでいる間に足した加工を、共通に「隠した状態」で足した並び。2 つめは足した数。
pub(super) fn with_new_finishes(common: &[Finish], working: &[Finish]) -> (Vec<Finish>, usize) {
    let mut out = common.to_vec();
    let mut added = 0;
    for f in working {
        if f.id == 0 || common.iter().any(|c| c.id == f.id) {
            continue;
        }
        out.push(Finish { hidden: true, ..f.clone() });
        added += 1;
    }
    (out, added)
}

/// レイヤー 1 つの上書き。
#[derive(Clone)]
pub(super) struct Pick {
    pub layer: u32,
    pub hidden: Option<bool>,
    pub picture: Option<Picture>,
}

/// バリエーションを足す前に、名前を聞く窓。
#[derive(Default)]
pub(super) struct NewVariant {
    pub name: String,
    /// 開いたばかり（欄に打てるようにする）。
    pub first: bool,
}

/// バリエーションの状態（元に戻すための記録にも、まるごと入る）。
#[derive(Clone, Default)]
pub(super) struct Variants {
    pub list: Vec<VariantInfo>,
    /// いま選んでいるバリエーションの印。None なら共通。
    pub active: Option<u32>,
    /// バリエーションを選んでいる間の、共通の柄の並び。
    pub common: Option<Vec<Placed>>,
    /// バリエーションを選んでいる間の、共通の表示データ。
    pub common_info: Option<InfoData>,
    /// バリエーションを選んでいる間の、共通の加工。
    pub common_finishes: Option<Vec<Finish>>,
}

/// 表示データを、共通と、値の上書きに分ける。項目の並び、見出し、種類、足した項目は共通に入る。値の違いだけが上書き。
pub(super) fn split_info(common: &InfoData, working: &InfoData) -> (InfoData, Vec<InfoValue>) {
    let mut shared = working.clone();
    let mut values = Vec::new();
    for field in &mut shared.fields {
        if let Some(before) = common.field(&field.key)
            && before.value != field.value
        {
            values.push(InfoValue { key: field.key.clone(), value: std::mem::replace(&mut field.value, before.value.clone()) });
        }
    }
    (shared, values)
}

/// 2 つの絵が同じものか（画像は同じ素材の中身か、文字と図形は同じ書式か）。
pub(super) fn same_picture(a: &Picture, b: &Picture) -> bool {
    match (a, b) {
        (Picture::Logo, Picture::Logo) | (Picture::Band, Picture::Band) | (Picture::Adjustment, Picture::Adjustment) => true,
        (Picture::Image { rgba: x, .. }, Picture::Image { rgba: y, .. }) => Arc::ptr_eq(x, y),
        (Picture::Text(x), Picture::Text(y)) => x.spec == y.spec,
        (Picture::Shape(x), Picture::Shape(y)) => x == y,
        (Picture::Info(x), Picture::Info(y)) => x.slot == y.slot,
        (Picture::Group { .. }, Picture::Group { .. }) => true,
        _ => false,
    }
}

/// 共通の並びに、上書きを当てる。
pub(super) fn apply(common: &[Placed], picks: &[Pick]) -> Vec<Placed> {
    let mut out = common.to_vec();
    for pick in picks {
        if let Some(placed) = out.iter_mut().find(|p| p.layer.id == pick.layer && pick.layer != 0) {
            if let Some(hidden) = pick.hidden {
                placed.layer.hidden = hidden;
            }
            if let Some(picture) = &pick.picture {
                placed.picture = picture.clone();
            }
        }
    }
    out
}

/// いまの並びを、共通と上書きに分ける（モジュールの説明のとおり）。
pub(super) fn split(common: &[Placed], working: &[Placed]) -> (Vec<Placed>, Vec<Pick>) {
    let mut shared = Vec::with_capacity(working.len());
    let mut picks = Vec::new();
    for placed in working {
        let before = (placed.layer.id != 0).then(|| common.iter().find(|c| c.layer.id == placed.layer.id)).flatten();
        let Some(before) = before else {
            shared.push(placed.clone());
            continue;
        };
        let hidden = (placed.layer.hidden != before.layer.hidden).then_some(placed.layer.hidden);
        // グループの開け閉めは、画面の都合なので、上書きにしない（共通に入れる）。
        let group = matches!((&placed.picture, &before.picture), (Picture::Group { .. }, Picture::Group { .. }));
        let picture = (!group && !same_picture(&placed.picture, &before.picture)).then(|| placed.picture.clone());
        if hidden.is_some() || picture.is_some() {
            picks.push(Pick { layer: placed.layer.id, hidden, picture });
        }
        let mut kept = placed.clone();
        kept.layer.hidden = before.layer.hidden;
        if !group {
            kept.picture = before.picture.clone();
        }
        shared.push(kept);
    }
    (shared, picks)
}

/// バリエーションを選んでいる間に足した柄を、共通に「隠した状態」で足した並び（グループは見えるまま）。
/// こうすると、足した柄はそのバリエーションにだけ出て、ほかのバリエーションと共通では隠れる。2 つめは足した数。
pub(super) fn with_new_layers(common: &[Placed], working: &[Placed]) -> (Vec<Placed>, usize) {
    let mut out = common.to_vec();
    let mut added = 0;
    for placed in working {
        if placed.layer.id == 0 || common.iter().any(|c| c.layer.id == placed.layer.id) {
            continue;
        }
        let mut copy = placed.clone();
        if !matches!(placed.picture, Picture::Group { .. }) {
            copy.layer.hidden = true;
            added += 1;
        }
        out.push(copy);
    }
    (out, added)
}

impl App {
    /// バリエーションを選んでいる間に足した柄を、そのバリエーションだけのものにして知らせる（毎フレーム）。
    pub(super) fn adopt_new_layers(&mut self) {
        let (Some(common), Some(_)) = (&self.variants.common, self.variants.active) else { return };
        let layers_known = self.decals.iter().all(|d| d.layer.id != 0 && common.iter().any(|c| c.layer.id == d.layer.id));
        let finishes_known = self.variants.common_finishes.as_ref().is_none_or(|cf| self.finishes.iter().all(|f| f.id != 0 && cf.iter().any(|c| c.id == f.id)));
        if layers_known && finishes_known {
            return;
        }
        self.ensure_ids();
        self.ensure_finish_ids();
        let Some(common) = &self.variants.common else { return };
        let (common, mut added) = with_new_layers(common, &self.decals);
        self.variants.common = Some(common);
        if let Some(cf) = &self.variants.common_finishes {
            let (cf, more) = with_new_finishes(cf, &self.finishes);
            self.variants.common_finishes = Some(cf);
            added += more;
        }
        if added > 0 {
            let name = self.active_variant().map(|v| v.name.clone()).unwrap_or_default();
            self.say(t!("Added to the variant {name} only. It is hidden in the other variants and in Shared (right-click the layer to show it in every variant)."));
        }
    }

    /// そのレイヤーが、このバリエーションでだけ出ている（共通では隠れている）か。
    pub(super) fn only_in_this_variant(&self, index: usize) -> bool {
        let (Some(common), Some(placed)) = (&self.variants.common, self.decals.get(index)) else { return false };
        !placed.layer.hidden && common.iter().any(|c| c.layer.id == placed.layer.id && c.layer.id != 0 && c.layer.hidden)
    }

    /// そのレイヤーを、すべてのバリエーションと共通に出す。元に戻せる。
    pub(super) fn show_in_every_variant(&mut self, index: usize) {
        let Some(id) = self.decals.get(index).map(|p| p.layer.id) else { return };
        if !self.only_in_this_variant(index) {
            return;
        }
        self.checkpoint();
        if let Some(common) = &mut self.variants.common {
            for c in common.iter_mut().filter(|c| c.layer.id == id) {
                c.layer.hidden = false;
            }
        }
        // ほかのバリエーションで、わざわざ隠していた上書きは残す（共通が見えるようになるだけ）。
        self.say(t!("The layer now shows in every variant."));
    }

    /// いま選んでいるバリエーション。
    pub(super) fn active_variant(&self) -> Option<&VariantInfo> {
        let id = self.variants.active?;
        self.variants.list.iter().find(|v| v.id == id)
    }

    /// 共通と、全部のバリエーションの上書き（いま選んでいるものは、いまの並びから分けたもの）。画面は変えない。
    /// 3 つめは共通の表示データ。
    pub(super) fn variant_parts(&self) -> Parts {
        match (&self.variants.common, self.variants.active) {
            (Some(common), Some(active)) => {
                let (common, _) = with_new_layers(common, &self.decals);
                let (shared, picks) = split(&common, &self.decals);
                let (shared_info, values) = match &self.variants.common_info {
                    Some(common_info) => split_info(common_info, &self.info),
                    None => (self.info.clone(), Vec::new()),
                };
                let (shared_finishes, finish_picks) = match &self.variants.common_finishes {
                    Some(cf) => split_finishes(&with_new_finishes(cf, &self.finishes).0, &self.finishes),
                    None => (self.finishes.clone(), Vec::new()),
                };
                let list = self.variants.list.iter().map(|v| if v.id == active { VariantInfo { picks: picks.clone(), info: values.clone(), finishes: finish_picks.clone(), ..v.clone() } } else { v.clone() }).collect();
                Parts { decals: shared, list, info: shared_info, finishes: shared_finishes }
            }
            _ => Parts { decals: self.decals.clone(), list: self.variants.list.clone(), info: self.info.clone(), finishes: self.finishes.clone() },
        }
    }

    /// バリエーションを替える（None で共通）。元に戻せる。
    pub(super) fn select_variant(&mut self, target: Option<u32>) {
        if target == self.variants.active || target.is_some_and(|id| !self.variants.list.iter().any(|v| v.id == id)) {
            return;
        }
        self.checkpoint();
        self.ensure_ids();
        self.ensure_finish_ids();
        let Parts { decals: shared, list, info: shared_info, finishes: shared_finishes } = self.variant_parts();
        self.variants.list = list;
        match target {
            Some(id) => {
                let (picks, values, finish_picks) = self.variants.list.iter().find(|v| v.id == id).map(|v| (v.picks.clone(), v.info.clone(), v.finishes.clone())).unwrap_or_default();
                self.decals = apply(&shared, &picks);
                self.info = shared_info.with_values(&values);
                self.finishes = apply_finishes(&shared_finishes, &finish_picks);
                self.variants.common = Some(shared);
                self.variants.common_info = Some(shared_info);
                self.variants.common_finishes = Some(shared_finishes);
            }
            None => {
                self.decals = shared;
                self.info = shared_info;
                self.finishes = shared_finishes;
                self.variants.common = None;
                self.variants.common_info = None;
                self.variants.common_finishes = None;
            }
        }
        self.variants.active = target;
        self.variants_changed();
    }

    /// バリエーションを足す（いま見えている状態から始める）。足したものを選ぶ。
    pub(super) fn add_variant(&mut self, name: Option<String>) -> u32 {
        let id = self.variants.list.iter().map(|v| v.id).max().unwrap_or(0) + 1;
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| t!("Variant {}", id));
        self.checkpoint();
        self.ensure_ids();
        self.ensure_finish_ids();
        // いま選んでいるものの上書きを、そのまま写す（新しいバリエーションは、いまの見た目から始まる）。
        let Parts { decals: shared, mut list, info: shared_info, finishes: shared_finishes } = self.variant_parts();
        let (picks, values, finish_picks) = self.variants.active.and_then(|a| list.iter().find(|v| v.id == a)).map(|v| (v.picks.clone(), v.info.clone(), v.finishes.clone())).unwrap_or_default();
        list.push(VariantInfo { id, name, picks: picks.clone(), info: values.clone(), finishes: finish_picks.clone() });
        self.variants.list = list;
        self.decals = apply(&shared, &picks);
        self.info = shared_info.with_values(&values);
        self.finishes = apply_finishes(&shared_finishes, &finish_picks);
        self.variants.common = Some(shared);
        self.variants.common_info = Some(shared_info);
        self.variants.common_finishes = Some(shared_finishes);
        self.variants.active = Some(id);
        self.variants_changed();
        id
    }

    /// バリエーションの名前を変える。
    pub(super) fn rename_variant(&mut self, id: u32, name: String) {
        if name.trim().is_empty() || !self.variants.list.iter().any(|v| v.id == id) {
            return;
        }
        self.checkpoint();
        if let Some(v) = self.variants.list.iter_mut().find(|v| v.id == id) {
            v.name = name.trim().to_owned();
        }
    }

    /// バリエーションを消す。選んでいたものなら、共通に戻る。元に戻せる。
    pub(super) fn remove_variant(&mut self, id: u32) {
        if !self.variants.list.iter().any(|v| v.id == id) {
            return;
        }
        if self.variants.active == Some(id) {
            self.select_variant(None);
        } else {
            self.checkpoint();
        }
        self.variants.list.retain(|v| v.id != id);
        self.variants_changed();
    }

    /// いま選んでいるバリエーションで、そのレイヤーを共通と違えているか（レイヤーの欄の印）。
    pub(super) fn varies_here(&self, index: usize) -> bool {
        let (Some(common), Some(placed)) = (&self.variants.common, self.decals.get(index)) else { return false };
        common.iter().find(|c| c.layer.id == placed.layer.id && c.layer.id != 0).is_some_and(|c| c.layer.hidden != placed.layer.hidden || !matches!(c.picture, Picture::Group { .. }) && !same_picture(&c.picture, &placed.picture))
    }

    /// そのレイヤーを、共通と同じに戻す（このバリエーションだけの変更をやめる）。元に戻せる。
    pub(super) fn reset_to_common(&mut self, index: usize) {
        let Some(common) = &self.variants.common else { return };
        let Some(placed) = self.decals.get(index) else { return };
        let Some(before) = common.iter().find(|c| c.layer.id == placed.layer.id && c.layer.id != 0).cloned() else { return };
        self.checkpoint();
        let placed = &mut self.decals[index];
        placed.layer.hidden = before.layer.hidden;
        placed.picture = before.picture;
        self.art_dirty = true;
        self.back_dirty = true;
    }

    /// 書き出す柄の並び。「すべてのバリエーション」なら、バリエーションごとに（名前と並び）。そうでなければ、いま見えている並びだけ。
    pub(super) fn variant_runs(&self) -> Vec<Run> {
        if !self.output.all_variants || self.variants.list.is_empty() {
            return vec![Run { name: None, decals: self.decals.clone(), info: self.info.clone(), finishes: self.finishes.clone() }];
        }
        let Parts { decals: shared, list, info: shared_info, finishes: shared_finishes } = self.variant_parts();
        let mut used: Vec<String> = Vec::new();
        list.iter()
            .map(|v| {
                // 同じ名前が 2 つあれば、番号を足して、ファイルが上書きされないように。
                let mut name = v.name.trim().to_owned();
                if name.is_empty() || used.contains(&name) {
                    name = format!("{name}{}", v.id);
                }
                used.push(name.clone());
                Run { name: Some(name), decals: apply(&shared, &v.picks), info: shared_info.with_values(&v.info), finishes: apply_finishes(&shared_finishes, &v.finishes) }
            })
            .collect()
    }

    /// 出力の欄の「バリエーション」の行（バリエーションがあるときだけ）。
    pub(super) fn variant_output_row(&mut self, ui: &mut egui::Ui) {
        if self.variants.list.is_empty() {
            return;
        }
        let shown = self.active_variant().map_or_else(|| t!("Shared").to_owned(), |v| v.name.clone());
        super::outputs::form_row(ui, t!("Variants"), |ui| {
            super::kit::segmented(ui, &mut self.output.all_variants, &[(false, t!("The one shown"), &t!("Only \"{shown}\", as it is on screen now")), (true, t!("All"), t!("One file for each variant, with the variant name added to the file name"))]);
        });
    }

    fn variants_changed(&mut self) {
        self.selected = self.selected.filter(|&i| i < self.decals.len());
        self.extra.retain(|&i| i < self.decals.len());
        (self.hover_decal, self.grab) = (None, None);
        self.art_dirty = true;
        self.back_dirty = true;
        // 表示枠は、バリエーションの値で組み直す。
        self.refresh_info();
    }

    /// 案件のファイルに書く形（`Source`）にする。素材が見つからない上書きは捨てて、その数を返す。
    pub(super) fn variants_for_file(&self, list: &[VariantInfo]) -> (Vec<Variant>, usize) {
        let mut lost = 0;
        let variants = list
            .iter()
            .map(|v| Variant {
                id: v.id,
                name: v.name.clone(),
                layers: v
                    .picks
                    .iter()
                    .filter_map(|p| {
                        let source = match &p.picture {
                            Some(picture) => match self.source_of(picture) {
                                Some(source) => Some(source),
                                None => {
                                    lost += 1;
                                    None
                                }
                            },
                            None => None,
                        };
                        (p.hidden.is_some() || source.is_some()).then_some(LayerOverride { layer: p.layer, hidden: p.hidden, source })
                    })
                    .collect(),
                info: v.info.clone(),
                finishes: v.finishes.iter().map(|p| FinishOverride { finish: p.finish, hidden: p.hidden, content: p.content.clone() }).collect(),
            })
            .collect();
        (variants, lost)
    }

    /// 案件のファイルから読んだバリエーション（絵にしたもの）を入れ、選んでいたものを当てる。
    pub(super) fn variants_from_file(&mut self, list: Vec<VariantInfo>, active: Option<u32>) {
        self.variants.list = list;
        self.variants.common = None;
        self.variants.common_info = None;
        self.variants.common_finishes = None;
        self.variants.active = None;
        if let Some(id) = active
            && let Some(v) = self.variants.list.iter().find(|v| v.id == id)
        {
            let (picks, values, finish_picks) = (v.picks.clone(), v.info.clone(), v.finishes.clone());
            let shared_finishes = std::mem::take(&mut self.finishes);
            self.finishes = apply_finishes(&shared_finishes, &finish_picks);
            self.variants.common_finishes = Some(shared_finishes);
            let shared = std::mem::take(&mut self.decals);
            self.decals = apply(&shared, &picks);
            self.variants.common = Some(shared);
            let shared_info = std::mem::take(&mut self.info);
            self.info = shared_info.with_values(&values);
            self.variants.common_info = Some(shared_info);
            self.variants.active = Some(id);
        }
    }

    /// 上の帯の、バリエーションの切り替え。
    pub(super) fn variant_switcher(&mut self, ui: &mut egui::Ui) {
        let label = match self.active_variant() {
            Some(v) => v.name.clone(),
            None if self.variants.list.is_empty() => t!("No variants").to_owned(),
            None => t!("Shared").to_owned(),
        };
        let mut select: Option<Option<u32>> = None;
        let mut add = false;
        let mut remove = None;
        let id = ui.make_persistent_id("variant-rename");
        egui::ComboBox::from_id_salt("variant-switch")
            .selected_text(format!("◇ {label}"))
            .width(150.0)
            .show_ui(ui, |ui| {
                ui.set_min_width(220.0);
                if ui.selectable_label(self.variants.active.is_none(), t!("Shared")).on_hover_text(t!("The design shared by every variant")).clicked() {
                    select = Some(None);
                }
                for v in &self.variants.list {
                    if ui.selectable_label(self.variants.active == Some(v.id), &v.name).clicked() {
                        select = Some(Some(v.id));
                    }
                }
                ui.separator();
                if ui.button(t!("Add a variant")).on_hover_text(t!("Starts from what you see now. Showing, hiding and changing the content of a layer then only affects this variant")).clicked() {
                    add = true;
                }
                if let Some(active) = self.variants.active {
                    let mut name: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_else(|| self.active_variant().map(|v| v.name.clone()).unwrap_or_default());
                    ui.horizontal(|ui| {
                        ui.label(t!("Name"));
                        let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(140.0));
                        if r.changed() {
                            ui.data_mut(|d| d.insert_temp(id, name.clone()));
                        }
                        if r.lost_focus() {
                            ui.data_mut(|d| d.remove::<String>(id));
                            self.rename_variant(active, name.clone());
                        }
                    });
                    if ui.button(t!("Remove this variant")).clicked() {
                        remove = Some(active);
                    }
                }
            })
            .response
            .on_hover_text(t!("Variants: versions of this package that differ only in which layers are shown and what they contain (for example, for Japan and for the EU)"));
        if let Some(target) = select {
            self.select_variant(target);
        }
        if add {
            self.new_variant = Some(NewVariant { name: String::new(), first: true });
        }
        self.new_variant_window(ui.ctx());
        if let Some(id) = remove {
            self.remove_variant(id);
        }
    }
}

impl App {
    /// バリエーションの名前を聞く窓。名前を入れるまで作れない。使い方の説明も出す。
    fn new_variant_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.new_variant.take() else { return };
        let name = dialog.name.trim().to_owned();
        let taken = self.variants.list.iter().any(|v| v.name == name);
        let buttons = [super::dialog::Button::accept(t!("Create"), !name.is_empty() && !taken), super::dialog::Button::cancel(t!("Cancel"))];
        let picked = super::dialog::show(ctx, "new-variant", t!("New variant"), 440.0, &buttons, |ui| {
            ui.label(egui::RichText::new(t!("Name")).color(super::theme::MUTED));
            let field = ui.add(egui::TextEdit::singleline(&mut dialog.name).desired_width(f32::INFINITY).hint_text(t!("e.g. Matcha, For the EU, 100 g")));
            if dialog.first {
                field.request_focus();
                dialog.first = false;
            }
            if taken {
                ui.colored_label(super::theme::WARN, t!("There is already a variant with this name."));
            }
            ui.add_space(4.0);
            ui.label(t!("A variant starts from what you see now."));
            ui.label(t!("While it is selected, showing or hiding a layer and changing its content (text, image) change this variant only. The layers panel marks such layers, and Back to shared undoes it."));
            ui.label(t!("Artwork you add while a variant is selected shows only in that variant. Moving, resizing and deleting a layer change every variant."));
            ui.small(egui::RichText::new(t!("Switch between variants, and back to Shared, with the menu at the top. Export every variant at once from the PSD and print PDF outputs.")).color(super::theme::FAINT));
        });
        match picked.map(|i| buttons[i].role) {
            Some(super::dialog::Role::Accept) => {
                self.add_variant(Some(name));
            }
            Some(_) => {}
            None => self.new_variant = Some(dialog),
        }
    }
}

impl App {
    fn common_finish(&self, index: usize) -> Option<&Finish> {
        let f = self.finishes.get(index)?;
        self.variants.common_finishes.as_ref()?.iter().find(|c| c.id == f.id && c.id != 0)
    }

    /// いま選んでいるバリエーションで、その加工を共通と違えているか（レイヤーの欄の印）。
    pub(super) fn finish_varies_here(&self, index: usize) -> bool {
        let (Some(c), Some(f)) = (self.common_finish(index), self.finishes.get(index)) else { return false };
        c.hidden != f.hidden || !same_finish(c, f)
    }

    /// その加工を、共通と同じに戻す。元に戻せる。
    pub(super) fn reset_finish_to_common(&mut self, index: usize) {
        let Some(c) = self.common_finish(index).cloned() else { return };
        self.checkpoint();
        let f = &mut self.finishes[index];
        f.hidden = c.hidden;
        put_content(f, &c);
        self.art_dirty = true;
        self.back_dirty = true;
    }

    /// その加工が、このバリエーションでだけ出ている（共通では隠れている）か。
    pub(super) fn finish_only_here(&self, index: usize) -> bool {
        self.common_finish(index).is_some_and(|c| c.hidden) && self.finishes.get(index).is_some_and(|f| !f.hidden)
    }

    /// その加工を、すべてのバリエーションと共通に出す。元に戻せる。
    pub(super) fn show_finish_in_every_variant(&mut self, index: usize) {
        if !self.finish_only_here(index) {
            return;
        }
        let id = self.finishes[index].id;
        self.checkpoint();
        if let Some(cf) = &mut self.variants.common_finishes {
            for c in cf.iter_mut().filter(|c| c.id == id) {
                c.hidden = false;
            }
        }
        self.say(t!("The layer now shows in every variant."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pakenoba_core::project::Layer;
    use pakenoba_core::surface::Decal;

    fn placed(id: u32, hidden: bool, shape: u8) -> Placed {
        let spec = pakenoba_core::project::ShapeSpec { kind: pakenoba_core::project::ShapeKind::Rect, fill: Some([shape, 0, 0]), stroke: None, stroke_width: 1.0, radius: 0.0 };
        Placed { decal: Decal { panel: 0, at: [0.5, 0.5], size: [10.0, 10.0], angle: 0.0 }, picture: Picture::Shape(spec), back: false, layer: Layer { id, hidden, ..Layer::default() } }
    }

    #[test]
    fn 表示と中身の違いは上書きに_位置の違いは共通に入る() {
        let common = vec![placed(1, false, 1), placed(2, false, 2)];
        let mut working = common.clone();
        working[0].layer.hidden = true;
        working[1].picture = placed(2, false, 9).picture;
        working[1].decal.at = [0.2, 0.3];
        let (shared, picks) = split(&common, &working);
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0].hidden, Some(true));
        assert!(picks[1].picture.is_some() && picks[1].hidden.is_none());
        // 共通には、表示と中身は元のまま、位置は新しいものが入る。
        assert!(!shared[0].layer.hidden);
        assert!(same_picture(&shared[1].picture, &common[1].picture));
        assert_eq!(shared[1].decal.at, [0.2, 0.3]);
        // 当て直すと、いまの並びに戻る。
        let again = apply(&shared, &picks);
        assert!(again[0].layer.hidden);
        assert!(same_picture(&again[1].picture, &working[1].picture));
    }

    #[test]
    fn 足したレイヤーは共通に入り_消したレイヤーは共通から消える() {
        let common = vec![placed(1, false, 1), placed(2, false, 2)];
        let working = vec![placed(2, false, 2), placed(3, true, 3)];
        let (shared, picks) = split(&common, &working);
        assert!(picks.is_empty());
        assert_eq!(shared.iter().map(|p| p.layer.id).collect::<Vec<_>>(), [2, 3]);
        assert!(shared[1].layer.hidden, "新しいレイヤーは、そのままの状態で共通に入る");
    }

    #[test]
    fn バリエーションで足した柄は_そのバリエーションにだけ出る() {
        let mut app = App::new(&super::super::Initial::default());
        app.decals = vec![placed(1, false, 1)];
        let a = app.add_variant(Some("A".into()));
        let b = app.add_variant(Some("B".into()));
        app.select_variant(Some(a));
        // A を選んだまま柄を足す（印はまだない）。グループも 1 つ足す。
        app.decals.push(placed(0, false, 2));
        app.decals.push(Placed { picture: Picture::Group { open: true }, ..placed(0, false, 3) });
        app.adopt_new_layers();
        let new_id = app.decals[1].layer.id;
        assert!(new_id > 1);
        assert!(app.only_in_this_variant(1) && app.varies_here(1), "共通では隠れていて、印が付く");
        assert!(app.message.as_ref().is_some_and(|(m, _)| m.contains('A')));
        let visible = |app: &App| app.decals.iter().filter(|d| !d.layer.hidden).map(|d| d.layer.id).collect::<Vec<_>>();
        assert!(visible(&app).contains(&new_id));
        app.select_variant(Some(b));
        assert!(!visible(&app).contains(&new_id), "ほかのバリエーションでは隠れる");
        assert_eq!(visible(&app).len(), 2, "元の柄とグループは見える");
        app.select_variant(None);
        assert!(!visible(&app).contains(&new_id), "共通でも隠れる");
        app.select_variant(Some(a));
        assert!(visible(&app).contains(&new_id), "A に戻ると見える");
        let index = app.decals.iter().position(|d| d.layer.id == new_id).unwrap();
        app.show_in_every_variant(index);
        app.select_variant(Some(b));
        assert!(visible(&app).contains(&new_id), "すべてに出すと、B でも見える");
    }

    #[test]
    fn 加工も_表示と中身はバリエーションごと_足した加工はそのバリエーションだけ() {
        use pakenoba_core::material::{Finish, Foil};
        let mut app = App::new(&super::super::Initial::default());
        app.decals = vec![placed(1, false, 1)];
        app.finishes = vec![Finish { id: 10, ..Finish::foil(Foil::Gold, 1) }];
        let a = app.add_variant(Some("A".into()));
        let b = app.add_variant(Some("B".into()));
        // A では箔を隠す。B では銀にする。
        app.select_variant(Some(a));
        app.finishes[0].hidden = true;
        assert!(app.finish_varies_here(0));
        app.select_variant(Some(b));
        assert!(!app.finishes[0].hidden, "B では見える");
        app.finishes[0].foil = Foil::Silver;
        // B を選んだまま、エンボスを足す。
        app.finishes.push(Finish::emboss(1, false));
        app.adopt_new_layers();
        let emboss = app.finishes[1].id;
        assert!(emboss != 0 && emboss != 10 && emboss != 1);
        assert!(app.finish_only_here(1));
        // 共通では、金で見えていて、エンボスは隠れている。
        app.select_variant(None);
        assert_eq!((app.finishes[0].foil, app.finishes[0].hidden), (Foil::Gold, false));
        assert!(app.finishes.iter().find(|f| f.id == emboss).unwrap().hidden);
        // 保存して開き直しても同じ（A を選んだ状態で）。
        app.select_variant(Some(a));
        let project = app.project().unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        project.write(&mut bytes).unwrap();
        bytes.set_position(0);
        let mut again = App::new(&super::super::Initial::default());
        let opened = pakenoba_core::project::Project::read(bytes).unwrap();
        assert!(opened.problems.is_empty(), "{:?}", opened.problems);
        let problems = again.apply_project(opened.project);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(again.finishes[0].hidden, "A では箔が隠れている");
        again.select_variant(Some(b));
        assert_eq!(again.finishes[0].foil, Foil::Silver);
        assert!(!again.finishes.iter().find(|f| f.id == emboss).unwrap().hidden, "B ではエンボスが見える");
        // まとめて書き出すときは、バリエーションごとの加工。
        again.output.all_variants = true;
        let runs = again.variant_runs();
        let foils: Vec<_> = runs.iter().map(|r| (r.name.clone().unwrap(), r.finishes[0].hidden, r.finishes[0].foil, r.finishes.iter().find(|f| f.id == emboss).unwrap().hidden)).collect();
        assert_eq!(foils, [("A".to_owned(), true, Foil::Gold, true), ("B".to_owned(), false, Foil::Silver, false)]);
        // B のエンボスを、すべてに出す。
        let index = again.finishes.iter().position(|f| f.id == emboss).unwrap();
        again.show_finish_in_every_variant(index);
        again.select_variant(Some(a));
        assert!(!again.finishes.iter().find(|f| f.id == emboss).unwrap().hidden);
        // A の箔の「共通に戻す」。
        again.reset_finish_to_common(0);
        assert!(!again.finishes[0].hidden);
    }

    #[test]
    fn すべてのバリエーションを_1_つずつ別のファイルに書き出す() {
        let mut app = App::new(&super::super::Initial::default());
        app.decals = vec![placed(1, false, 1), placed(2, false, 2)];
        app.add_variant(Some("EU".into()));
        app.decals[0].layer.hidden = true;
        app.add_variant(Some("JP".into()));
        // 足したバリエーションは、いまの見た目（1 を隠した）から始まる。
        assert!(app.decals[0].layer.hidden);
        app.decals[0].layer.hidden = false;
        app.decals[1].layer.hidden = true;
        // 表示中のものだけ。
        assert_eq!(app.variant_runs().len(), 1);
        app.output.all_variants = true;
        let runs = app.variant_runs();
        let shown: Vec<_> = runs.iter().map(|r| (r.name.clone().unwrap_or_default(), r.decals[0].layer.hidden, r.decals[1].layer.hidden)).collect();
        assert_eq!(shown, [("EU".to_owned(), true, false), ("JP".to_owned(), false, true)]);

        let dir = std::env::temp_dir().join(format!("pakenoba-variants-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        app.output.dpi = 100;
        app.start_export(super::super::export::ExportKind::Psd, dir.join("box.psd"));
        let job = app.export_job.take().expect("export started");
        let message = job.handle.join().unwrap().expect("saved");
        assert!(message.contains("box_EU.psd") && message.contains("box_JP.psd"), "{message}");
        assert!(dir.join("box_EU.psd").is_file() && dir.join("box_JP.psd").is_file());
        assert!(!dir.join("box.psd").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn バリエーションの名前を_ファイルの名前に足す() {
        let path = std::path::Path::new("/tmp/box_dieline.psd");
        assert_eq!(super::super::export::variant_path(path, "EU / CE"), std::path::Path::new("/tmp/box_dieline_EU _ CE.psd"));
        assert_eq!(super::super::export::variant_path(path, "日本向け."), std::path::Path::new("/tmp/box_dieline_日本向け.psd"));
    }

    #[test]
    fn コマンドでバリエーションを作って切り替える() {
        use serde_json::json;
        let mut app = App::new(&super::super::Initial::default());
        app.decals = vec![placed(1, false, 1), placed(2, false, 2)];
        let id = app.run_command("person", "variant.add", json!({ "name": "EU" })).unwrap()["id"].as_u64().unwrap();
        app.run_command("person", "layer.visible", json!({ "ids": [2], "visible": false })).unwrap();
        let list = app.run_command("person", "variant.list", json!({})).unwrap();
        assert_eq!(list["active"], json!(id));
        assert_eq!(list["variants"][0]["changes"], json!([{ "layer": 2, "hidden": true, "content_changed": false }]));
        app.run_command("person", "variant.select", json!({ "id": null })).unwrap();
        assert!(!app.decals[1].layer.hidden, "共通では見えている");
        app.run_command("person", "variant.select", json!({ "id": id })).unwrap();
        assert!(app.decals[1].layer.hidden);
        assert!(app.run_command("person", "variant.select", json!({ "id": 99 })).is_err());
        app.run_command("person", "edit.undo", json!({})).unwrap();
        assert!(!app.decals[1].layer.hidden, "切り替えは元に戻せる");
    }
}
