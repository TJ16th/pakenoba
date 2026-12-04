//! 加工のレイヤー（箔押し）。
//!
//! 形は、つないだ柄の形を借りる（柄を動かすと、加工も付いてくる）。柄を隠しても、形には使う。
//! 描くときは、表と裏それぞれに「加工の版の絵」を作って GPU へ送る（R が箔の量、G が箔の種類）。
//! くわしくは `docs/finishes.md`。

use pakenoba_i18n::t;

use eframe::egui;
use pakenoba_core::material::{EMBOSS_EDGE, EMBOSS_HEIGHT, Finish, FinishKind, Foil};
use pakenoba_core::project::{Blend, Layer};
use serde_json::{Value, json};

use std::sync::Arc;

use super::App;
use crate::paint::{Canvas, Marks, is_artwork, paint};

/// 展開図の表示で、箔の場所を見せる色。
pub(crate) fn foil_swatch(foil: Foil) -> [u8; 3] {
    match foil {
        Foil::Gold | Foil::MatteGold => [212, 175, 55],
        Foil::Silver | Foil::MatteSilver => [192, 196, 202],
        Foil::Copper => [196, 120, 84],
        Foil::RedGold => [214, 140, 70],
        Foil::Hologram => [170, 200, 230],
    }
}

/// 版の名前（印刷所が読むので英語）と、画面で見せる色。
pub(crate) fn plate_name(finish: &Finish) -> (String, [u8; 3]) {
    match finish.kind {
        FinishKind::Foil => {
            let name = match finish.foil {
                Foil::Gold => "Foil Gold",
                Foil::Silver => "Foil Silver",
                Foil::Copper => "Foil Copper",
                Foil::RedGold => "Foil Red Gold",
                Foil::MatteGold => "Foil Matte Gold",
                Foil::MatteSilver => "Foil Matte Silver",
                Foil::Hologram => "Foil Hologram",
            };
            (name.to_owned(), foil_swatch(finish.foil))
        }
        FinishKind::Emboss if finish.deboss => ("Deboss".to_owned(), [120, 90, 200]),
        FinishKind::Emboss => ("Emboss".to_owned(), [230, 60, 160]),
        FinishKind::SpotUv if finish.matte => ("Spot UV Matte".to_owned(), [60, 170, 120]),
        FinishKind::SpotUv => ("Spot UV".to_owned(), [40, 160, 230]),
        FinishKind::White => ("White".to_owned(), [255, 255, 255]),
    }
}

/// 加工の版の絵の A に入れる高さの、いちばん高い値（mm）。A は 128 が高さ 0。
pub(crate) const MAX_RELIEF_MM: f32 = 2.0;

/// 横と縦に、幅 `r` の箱ぼかしを 2 回かける（縁の坂を作る）。
fn soften(values: &mut [f32], w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    let mut line = Vec::new();
    for _ in 0..2 {
        for y in 0..h {
            line.clear();
            line.extend_from_slice(&values[y * w..(y + 1) * w]);
            blur_line(&line, &mut values[y * w..(y + 1) * w], r);
        }
        let mut column = vec![0.0f32; h];
        let mut out = vec![0.0f32; h];
        for x in 0..w {
            for y in 0..h {
                column[y] = values[y * w + x];
            }
            blur_line(&column, &mut out, r);
            for y in 0..h {
                values[y * w + x] = out[y];
            }
        }
    }
}

fn blur_line(src: &[f32], dst: &mut [f32], r: usize) {
    let n = src.len();
    let at = |i: isize| if i < 0 || i >= n as isize { 0.0 } else { src[i as usize] };
    let width = (2 * r + 1) as f32;
    let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
    for (i, out) in dst.iter_mut().enumerate().take(n) {
        *out = sum / width;
        sum += at(i as isize + r as isize + 1) - at(i as isize - r as isize);
    }
}

/// 加工の版の絵の G に入れる、箔の種類の値。
pub(crate) fn foil_code(foil: Foil) -> u8 {
    (foil.index() * 32 + 16) as u8
}

/// コマンドの引数から、加工の値を変える（箔の種類、うねり、エンボスの高さ、へこませるか、縁の幅）。
fn apply_finish_args(finish: &mut Finish, args: &Value) -> Result<(), String> {
    if let Some(key) = args.get("foil").and_then(Value::as_str) {
        finish.foil = Foil::from_key(key).ok_or_else(|| t!("Unknown foil \"{key}\""))?;
    }
    if let Some(v) = args.get("wave") {
        finish.wave = v.as_u64().filter(|&w| w <= 100).ok_or_else(|| t!("\"wave\" is a number from 0 to 100").to_owned())? as u8;
    }
    let mm = |key: &str, range: &std::ops::RangeInclusive<f32>| -> Result<Option<f32>, String> {
        match args.get(key) {
            None => Ok(None),
            Some(v) => v.as_f64().filter(|v| v.is_finite()).map(|v| Some((v as f32).clamp(*range.start(), *range.end()))).ok_or_else(|| t!("\"{key}\" (a number) is missing")),
        }
    };
    if let Some(v) = mm("height", &EMBOSS_HEIGHT)? {
        finish.height = v;
    }
    if let Some(v) = mm("edge", &EMBOSS_EDGE)? {
        finish.edge = v;
    }
    if let Some(v) = args.get("deboss").and_then(Value::as_bool) {
        finish.deboss = v;
    }
    if let Some(v) = args.get("matte").and_then(Value::as_bool) {
        finish.matte = v;
    }
    Ok(())
}

impl App {
    /// 加工がつながっている柄の番号。つないだ柄がなければ None。
    pub(super) fn finish_link(&self, index: usize) -> Option<usize> {
        let link = self.finishes.get(index)?.link;
        self.decals.iter().position(|d| d.layer.id == link && is_artwork(&d.picture))
    }

    /// 画面に出す名前（名前がなければ「金の箔（ロゴ）」）。
    pub(super) fn finish_label(&self, index: usize) -> String {
        let finish = &self.finishes[index];
        if let Some(name) = &finish.name {
            return name.clone();
        }
        let kind = match (finish.kind, finish.deboss, finish.matte) {
            (FinishKind::Foil, ..) => finish.foil.label(),
            (FinishKind::Emboss, false, _) => t!("Emboss"),
            (FinishKind::Emboss, true, _) => t!("Deboss"),
            (FinishKind::SpotUv, _, false) => t!("Spot UV (gloss)"),
            (FinishKind::SpotUv, _, true) => t!("Spot UV (matte)"),
            (FinishKind::White, ..) => t!("White ink"),
        };
        match self.finish_link(index) {
            Some(i) => format!("{kind}（{}）", self.layer_label(i)),
            None => kind.to_owned(),
        }
    }

    /// 加工の版の絵（表か裏、2 枚 1 組。くわしくは `make_finish_maps`）。
    /// 作った版は、加工とつないだ柄が変わらないかぎり覚えておいて使う（ほかの柄を動かすたびに作り直さない）。
    #[cfg(test)]
    pub(super) fn finish_maps(&self, back: bool) -> Option<Maps> {
        self.finish_maps_live(back, false)
    }

    /// `live` のとき（柄をドラッグしている間）は待たない。版を作り直す必要があれば、別のスレッドで作り、
    /// できるまでは前の版を使う（できたら `maps_arrived` が知らせる）。
    pub(super) fn finish_maps_live(&self, back: bool, live: bool) -> Option<Maps> {
        let (w, h) = (self.sheet.w, self.sheet.h);
        let t = &self.template;
        let mut key = format!("{w}x{h}|{:p}|{:?}{:?}{}|{}|", std::rc::Rc::as_ptr(t), t.min, t.max, t.panels.len(), t.panels.iter().map(|p| p.outline.len()).sum::<usize>());
        for index in 0..self.finishes.len() {
            let finish = &self.finishes[index];
            if let Some(link) = self.finish_link(index).filter(|&i| !finish.hidden && self.decals[i].back == back) {
                key.push_str(&format!("{finish:?}|{}#", crate::paint::item_key(&self.decals[link])));
            }
        }
        let side = usize::from(back);
        collect(side);
        let stale = {
            let kept = lock(&KEPT);
            match &kept[side] {
                Some((kept, maps)) if *kept == key => return maps.clone(),
                Some((_, maps)) => maps.clone(),
                None => None,
            }
        };
        if !live {
            // 同じ形の版を別のスレッドで作っている途中なら、作り直さずに、できるのを待つ。
            let waiting = {
                let mut running = lock(&RUNNING);
                match running[side].take() {
                    Some((running_key, rx)) if running_key == key => Some(rx),
                    other => {
                        running[side] = other;
                        None
                    }
                }
            };
            if let Some(Ok(maps)) = waiting.map(|rx| rx.recv()) {
                lock(&KEPT)[side] = Some((key, maps.clone()));
                return maps;
            }
        }
        let items = self.finish_items(back);
        if live && stale.is_some() {
            let mut running = lock(&RUNNING);
            if running[side].is_none() {
                let (surface, tpl) = (self.surface.clone(), (**t).clone());
                let (tx, rx) = std::sync::mpsc::channel();
                let spawned = std::thread::Builder::new().name("finish-maps".into()).spawn(move || {
                    let _ = tx.send(make_finish_maps(&surface, &tpl, &items, w, h, back, None).map(Arc::new));
                });
                if spawned.is_ok() {
                    running[side] = Some((key, rx));
                }
            }
            return stale;
        }
        let maps = make_finish_maps(&self.surface, t, &items, w, h, back, None).map(Arc::new);
        lock(&KEPT)[side] = Some((key, maps.clone()));
        maps
    }

    /// 加工をつないだ柄の形（隠していても、不透明度や描画モードを変えていても、形はそのまま）。
    fn finish_items(&self, back: bool) -> Vec<(Finish, crate::paint::Placed)> {
        let mut items = Vec::new();
        for index in 0..self.finishes.len() {
            let finish = &self.finishes[index];
            let Some(link) = self.finish_link(index).filter(|&i| !finish.hidden && self.decals[i].back == back) else { continue };
            let mut shape = self.decals[link].clone();
            // ベクターの色ごと・パスごとの表示（隠した所には加工しない）と、タイルの並びは、形として引き継ぐ。
            shape.layer = Layer { id: shape.layer.id, mask: shape.layer.mask.clone(), opacity: 100, fill: 100, blend: Blend::Normal, vector: shape.layer.vector.clone(), tile: shape.layer.tile, ..Layer::default() };
            items.push((finish.clone(), shape));
        }
        items
    }

    /// 書き出しに入れる、加工の版（同じ名前の版は 1 枚にまとめる）。版の形はぼかさない（縁の坂は、印刷所の型が作る）。
    /// 並びは、はじめに出てきた順。展開図の表の向き（裏の版は、書き出すときに裏返す）。
    pub(crate) fn finish_plates(&self, back: bool, frame: crate::art::Frame) -> Vec<crate::art::Plate> {
        let (w, h) = (frame.w, frame.h);
        let mut plates: Vec<crate::art::Plate> = Vec::new();
        for index in 0..self.finishes.len() {
            let finish = &self.finishes[index];
            let Some(link) = self.finish_link(index).filter(|&i| !finish.hidden && self.decals[i].back == back) else { continue };
            let mut shape = self.decals[link].clone();
            // ベクターの色ごと・パスごとの表示（隠した所には加工しない）と、タイルの並びは、形として引き継ぐ。
            shape.layer = Layer { id: shape.layer.id, mask: shape.layer.mask.clone(), opacity: 100, fill: 100, blend: Blend::Normal, vector: shape.layer.vector.clone(), tile: shape.layer.tile, ..Layer::default() };
            let mut layer = vec![0u8; w * h * 4];
            paint(&self.surface, &self.template, std::slice::from_ref(&shape), Marks::default(), back, Canvas::at(frame, &mut layer));
            let (name, rgb) = plate_name(finish);
            let at = match plates.iter().position(|p| p.name == name) {
                Some(at) => at,
                None => {
                    plates.push(crate::art::Plate { name, rgb, ink: vec![0; w * h] });
                    plates.len() - 1
                }
            };
            for (v, p) in plates[at].ink.iter_mut().zip(layer.chunks_exact(4)) {
                *v = (*v).max(p[3]);
            }
        }
        plates
    }

    /// 印刷所へ渡す、加工の指示書（版の名前と、高さ、縁の幅、元の柄）。
    pub(crate) fn finish_notes(&self) -> String {
        let mut text = t!("Finishes for this dieline (PAKENOBA)").to_owned();
        text.push_str("\n\n");
        for index in 0..self.finishes.len() {
            let finish = &self.finishes[index];
            let Some(link) = self.finish_link(index).filter(|_| !finish.hidden) else { continue };
            let (plate, _) = plate_name(finish);
            let side = if self.decals[link].back { t!("Back") } else { t!("Front") };
            let shape = self.layer_label(link);
            text.push_str(&format!("- {plate} ({side}): {}\n", self.finish_label(index)));
            text.push_str(&t!("    shape: {shape}\n"));
            if finish.kind == FinishKind::Emboss {
                text.push_str(&t!("    height: {height:.2} mm, edge: {edge:.1} mm\n", height = finish.height, edge = finish.edge));
            }
        }
        text.push('\n');
        text.push_str(t!("Each plate is a spot color channel in the PSD (and a spot color with overprint in the print-ready PDF). Black in the channel is where the finish goes."));
        text.push('\n');
        text
    }

    /// 書き出す版の名前（描かずに、並びだけ）。
    pub(crate) fn plate_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for index in 0..self.finishes.len() {
            let finish = &self.finishes[index];
            if finish.hidden || self.finish_link(index).is_none() {
                continue;
            }
            let (name, _) = plate_name(finish);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    /// 入稿用の PDF の指示のページに刷る行（英数字だけ。柄の名前は刷らない）。
    pub(crate) fn finish_notes_ascii(&self) -> Vec<String> {
        let mut lines = vec![format!("Resolution: {:.0} dpi (artwork and plates). The artwork is RGB. Bleed: {:.1} mm outside the cut lines (no bleed on the finish plates).", self.export_frame().dpi_value(), self.output.bleed.max(0.0)), String::new()];
        for index in 0..self.finishes.len() {
            let finish = &self.finishes[index];
            let Some(link) = self.finish_link(index).filter(|_| !finish.hidden) else { continue };
            let (plate, _) = plate_name(finish);
            let side = if self.decals[link].back { "back" } else { "front" };
            let mut line = format!("- {plate} ({side}, layer {})", self.decals[link].layer.id);
            if finish.kind == FinishKind::Emboss {
                line.push_str(&format!(": height {:.2} mm, edge {:.1} mm", finish.height, finish.edge));
            }
            lines.push(line);
        }
        if lines.len() == 2 {
            lines.push("- No finishes.".to_owned());
        }
        lines.push(String::new());
        for note in [
            "Each finish is a spot color plate (Separation) set to overprint. Full tint = where the finish goes.",
            "Plates with the same name are one plate. Emboss / Deboss plates show the top of the relief;",
            "the slope (edge width) and height are listed above.",
            "Die Cut = cut lines, Crease = fold lines (spot colors, overprint; not to be printed).",
            "The back page is seen from the back (mirrored left to right).",
            "Made with PAKENOBA. Check the die line against the printer's own die before production.",
        ] {
            lines.push(note.to_owned());
        }
        lines
    }

    /// 展開図の表示の絵に、加工の場所を重ねて見せる（箔はその箔の色、部分 UV ニスは薄い水色、白版は白）。
    /// 加工の版を、書き出しの細かさ `frame` で作る（覚えておかない。3D の書き出しなど）。
    pub(super) fn finish_maps_at(&self, back: bool, frame: crate::art::Frame) -> Option<[Vec<u8>; 2]> {
        make_finish_maps(&self.surface, &self.template, &self.finish_items(back), frame.w, frame.h, back, Some(frame))
    }

    pub(super) fn overlay_finishes(&self, flat: &mut [u8], maps: &[Vec<u8>; 2]) {
        overlay_finishes(flat, maps);
    }
}

/// 加工の版を、展開図の表示の絵に重ねる（箔の色、ニスと白版の印、浮き出しの明暗）。
pub(super) fn overlay_finishes(flat: &mut [u8], maps: &[Vec<u8>; 2]) {
    {
        let [map, extra] = maps;
        for (p, e) in flat.chunks_exact_mut(4).zip(extra.chunks_exact(4)) {
            if e[2] > 0 {
                let a = e[2] as f32 / 255.0 * 0.6;
                for c in &mut p[..3] {
                    *c = (*c as f32 * (1.0 - a) + 255.0 * a).round() as u8;
                }
            }
            if e[0] > 0 {
                let a = e[0] as f32 / 255.0 * 0.3;
                for (c, tint) in p[..3].iter_mut().zip([120.0f32, 200.0, 255.0]) {
                    *c = (*c as f32 * (1.0 - a) + tint * a).round() as u8;
                }
            }
        }
        for (p, m) in flat.chunks_exact_mut(4).zip(map.chunks_exact(4)) {
            // 浮き出しは少し明るく、へこみは少し暗く。
            if m[3] != 128 {
                let k = 1.0 + (m[3] as f32 - 128.0) / 127.0 * MAX_RELIEF_MM * 0.35;
                for c in &mut p[..3] {
                    *c = (*c as f32 * k).round().clamp(0.0, 255.0) as u8;
                }
            }
            if m[0] == 0 {
                continue;
            }
            let foil = Foil::ALL[(m[1] as usize / 32).min(Foil::ALL.len() - 1)];
            let swatch = foil_swatch(foil);
            let a = m[0] as f32 / 255.0;
            for c in 0..3 {
                p[c] = (p[c] as f32 * (1.0 - a) + swatch[c] as f32 * a).round() as u8;
            }
            p[3] = p[3].max(m[0]);
        }
    }
}

impl App {
    /// 印（id）のない加工に、印を付ける。柄のレイヤーの印と重ならない数にする。
    pub(super) fn ensure_finish_ids(&mut self) {
        let commons = self.variants.common.iter().flatten().map(|d| d.layer.id).chain(self.variants.common_finishes.iter().flatten().map(|f| f.id));
        let mut next = self.decals.iter().map(|d| d.layer.id).chain(self.finishes.iter().map(|f| f.id)).chain(commons).max().unwrap_or(0);
        let mut seen = std::collections::HashSet::new();
        for finish in &mut self.finishes {
            if finish.id == 0 || !seen.insert(finish.id) || self.decals.iter().any(|d| d.layer.id == finish.id) {
                next += 1;
                finish.id = next;
                seen.insert(next);
            }
        }
    }

    fn finish_index(&self, id: i64) -> Result<usize, String> {
        self.finishes.iter().position(|f| i64::from(f.id) == id).ok_or_else(|| t!("There is no finish layer with id {id}"))
    }

    pub(super) fn finishes_json(&self) -> Value {
        Value::Array(
            self.finishes
                .iter()
                .enumerate()
                .map(|(i, f)| match f.kind {
                    FinishKind::Foil => json!({ "id": f.id, "kind": "foil", "foil": f.foil.key(), "artwork": f.link, "artwork_found": self.finish_link(i).is_some(), "name": f.name, "hidden": f.hidden, "wave": f.wave }),
                    FinishKind::SpotUv => json!({ "id": f.id, "kind": "spot_uv", "matte": f.matte, "artwork": f.link, "artwork_found": self.finish_link(i).is_some(), "name": f.name, "hidden": f.hidden }),
                    FinishKind::White => json!({ "id": f.id, "kind": "white", "artwork": f.link, "artwork_found": self.finish_link(i).is_some(), "name": f.name, "hidden": f.hidden }),
                    FinishKind::Emboss => json!({ "id": f.id, "kind": "emboss", "deboss": f.deboss, "height_mm": f.height, "edge_mm": f.edge, "artwork": f.link, "artwork_found": self.finish_link(i).is_some(), "name": f.name, "hidden": f.hidden }),
                })
                .collect(),
        )
    }

    /// 加工のコマンド。知らない名前なら None。
    pub(super) fn dispatch_finish(&mut self, name: &str, args: &Value) -> Option<Result<Value, String>> {
        let result = match name {
            "finish.add" => (|| -> Result<Value, String> {
                self.ensure_ids();
                let id = args.get("id").and_then(Value::as_i64).ok_or_else(|| t!("\"id\" is missing").to_owned())?;
                let index = self.index_of(id)?;
                if !is_artwork(&self.decals[index].picture) {
                    return Err(t!("Foil can only be added to artwork (an image, text or shape), not to a group or adjustment layer").to_owned());
                }
                let link = self.decals[index].layer.id;
                let kind = match args.get("kind").and_then(Value::as_str) {
                    Some(key) => FinishKind::from_key(key).ok_or_else(|| t!("Unknown finish \"{key}\" (foil, emboss, spot_uv, white)"))?,
                    None => FinishKind::Foil,
                };
                let mut finish = match kind {
                    FinishKind::Foil => Finish::foil(Foil::Gold, link),
                    FinishKind::Emboss => Finish::emboss(link, false),
                    FinishKind::SpotUv => Finish::spot_uv(link, false),
                    FinishKind::White => Finish::white(link),
                };
                apply_finish_args(&mut finish, args)?;
                self.checkpoint();
                self.finishes.push(finish);
                self.ensure_finish_ids();
                let new = self.finishes.len() - 1;
                self.select_finish(Some(new));
                (self.art_dirty, self.back_dirty) = (true, true);
                Ok(json!({ "id": self.finishes[new].id }))
            })(),
            "finish.set" => (|| -> Result<Value, String> {
                let index = self.finish_index(args.get("id").and_then(Value::as_i64).ok_or_else(|| t!("\"id\" is missing").to_owned())?)?;
                let mut next = self.finishes[index].clone();
                apply_finish_args(&mut next, args)?;
                if let Some(hidden) = args.get("visible").and_then(Value::as_bool) {
                    next.hidden = !hidden;
                }
                if let Some(name) = args.get("name").and_then(Value::as_str) {
                    let name = name.trim();
                    next.name = (!name.is_empty()).then(|| name.to_owned());
                }
                if next != self.finishes[index] {
                    self.checkpoint();
                    self.finishes[index] = next;
                    (self.art_dirty, self.back_dirty) = (true, true);
                }
                Ok(json!({ "id": self.finishes[index].id }))
            })(),
            "finish.delete" => (|| -> Result<Value, String> {
                let index = self.finish_index(args.get("id").and_then(Value::as_i64).ok_or_else(|| t!("\"id\" is missing").to_owned())?)?;
                self.checkpoint();
                self.finishes.remove(index);
                self.finish_selected = None;
                (self.art_dirty, self.back_dirty) = (true, true);
                Ok(json!({ "deleted": 1 }))
            })(),
            _ => return None,
        };
        Some(result)
    }

    /// 加工を選ぶ（柄の選びは外す。プロパティに加工の設定を出す）。
    pub(super) fn select_finish(&mut self, index: Option<usize>) {
        self.finish_selected = index;
        if index.is_some() {
            self.selected = None;
            self.extra.clear();
            (self.art_dirty, self.back_dirty) = (true, true);
        }
    }

    /// 選んでいる柄に、箔押しを付ける。
    /// 加工を足す先の柄: 選んでいる柄。加工を選んでいるときは、その加工の元の柄
    /// （白押しを付けたあとに、続けて同じ柄へエンボスを足せるように）。
    pub(super) fn finish_target(&self) -> Option<usize> {
        match self.selected.filter(|&i| i < self.decals.len()) {
            Some(i) => Some(i),
            None => self.finish_selected.filter(|&f| f < self.finishes.len()).and_then(|f| self.finish_link(f)),
        }
    }

    pub(super) fn add_foil(&mut self, foil: Foil) {
        let Some(index) = self.finish_target() else { return };
        self.ensure_ids();
        let id = self.decals[index].layer.id;
        self.person("finish.add", json!({ "id": id, "kind": "foil", "foil": foil.key() }));
    }

    /// 選んでいる柄の形で、部分 UV ニスか白版を付ける。
    pub(super) fn add_finish(&mut self, kind: FinishKind, matte: bool) {
        let Some(index) = self.finish_target() else { return };
        self.ensure_ids();
        let id = self.decals[index].layer.id;
        self.person("finish.add", json!({ "id": id, "kind": kind.key(), "matte": matte }));
    }

    /// 選んでいる柄の形で、エンボス（`deboss` が真ならデボス）を付ける。
    pub(super) fn add_emboss(&mut self, deboss: bool) {
        let Some(index) = self.finish_target() else { return };
        self.ensure_ids();
        let id = self.decals[index].layer.id;
        self.person("finish.add", json!({ "id": id, "kind": "emboss", "deboss": deboss }));
    }

    /// 加工を選んだときのプロパティ。
    pub(super) fn finish_properties(&mut self, ui: &mut egui::Ui, index: usize) {
        let id = self.finishes[index].id;
        let kind = self.finishes[index].kind;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 20.0), egui::Sense::hover());
            super::icons::draw_foil(ui.painter(), rect.center(), egui::Stroke::new(1.2, super::theme::TEXT));
            ui.label(egui::RichText::new(self.finish_label(index)).strong());
            let what = match kind {
                FinishKind::Foil => t!("Foil stamping"),
                FinishKind::Emboss => t!("Embossing"),
                FinishKind::SpotUv => t!("Spot UV varnish"),
                FinishKind::White => t!("White ink"),
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(what));
        });
        egui::Grid::new("finish").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            match kind {
                FinishKind::Foil => {
                    let mut foil = self.finishes[index].foil;
                    ui.label(egui::RichText::new(t!("Foil")).color(super::theme::MUTED));
                    egui::ComboBox::from_id_salt("foil").width(170.0).selected_text(foil.label()).show_ui(ui, |ui| {
                        for f in Foil::ALL {
                            ui.selectable_value(&mut foil, f, f.label());
                        }
                    });
                    ui.end_row();
                    if foil != self.finishes[index].foil {
                        self.person("finish.set", json!({ "id": id, "foil": foil.key() }));
                    }
                    ui.label(egui::RichText::new(t!("Waviness")).color(super::theme::MUTED));
                    let mut wave = self.finishes[index].wave as f32;
                    let r = ui.add(egui::Slider::new(&mut wave, 0.0..=100.0).fixed_decimals(0).suffix(" %")).on_hover_text(t!("Small waves in the pressed foil. 0 is flat like a mirror. More waves make the reflection break up and glitter"));
                    self.finish_slider(r, index, id, "wave", wave);
                    ui.end_row();
                }
                FinishKind::SpotUv => {
                    ui.label(egui::RichText::new(t!("Finish")).color(super::theme::MUTED));
                    let matte = self.finishes[index].matte;
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::selectable(!matte, t!("Gloss"))).clicked() && matte {
                            self.person("finish.set", json!({ "id": id, "matte": false }));
                        }
                        if ui.add(egui::Button::selectable(matte, t!("Matte"))).clicked() && !matte {
                            self.person("finish.set", json!({ "id": id, "matte": true }));
                        }
                    });
                    ui.end_row();
                }
                FinishKind::White => {}
                FinishKind::Emboss => {
                    ui.label(egui::RichText::new(t!("Direction")).color(super::theme::MUTED));
                    let deboss = self.finishes[index].deboss;
                    // 横に並べると、言語によっては欄の幅を超える（超えると右の欄が広がり、左の端が立体の表示に隠れる）。縦に並べる。
                    ui.vertical(|ui| {
                        if ui.add(egui::Button::selectable(!deboss, t!("Raise (emboss)"))).clicked() && deboss {
                            self.person("finish.set", json!({ "id": id, "deboss": false }));
                        }
                        if ui.add(egui::Button::selectable(deboss, t!("Press in (deboss)"))).clicked() && !deboss {
                            self.person("finish.set", json!({ "id": id, "deboss": true }));
                        }
                    });
                    ui.end_row();
                    ui.label(egui::RichText::new(t!("Height")).color(super::theme::MUTED));
                    let mut height = self.finishes[index].height;
                    let r = ui.add(egui::Slider::new(&mut height, EMBOSS_HEIGHT).fixed_decimals(2).suffix(" mm")).on_hover_text(t!("How high the pattern is raised (or how deep it is pressed). Usually 0.2 to 1 mm"));
                    self.finish_slider(r, index, id, "height", height);
                    ui.end_row();
                    ui.label(egui::RichText::new(t!("Edge width")).color(super::theme::MUTED));
                    let mut edge = self.finishes[index].edge;
                    let r = ui.add(egui::Slider::new(&mut edge, EMBOSS_EDGE).fixed_decimals(1).suffix(" mm")).on_hover_text(t!("Width of the slope at the edge. Smaller makes a sharp step, larger a soft rounded rise"));
                    self.finish_slider(r, index, id, "edge", edge);
                    ui.end_row();
                }
            }
            ui.label(egui::RichText::new(t!("Shape from")).color(super::theme::MUTED));
            match self.finish_link(index) {
                Some(link) => {
                    let label = self.layer_label(link);
                    if ui.link(label).on_hover_text(t!("Select this artwork")).clicked() {
                        self.select_only(Some(link));
                        self.finish_selected = None;
                    }
                }
                None => {
                    ui.colored_label(super::theme::WARN, t!("The artwork it was linked to is gone"));
                }
            }
            ui.end_row();
        });
        ui.small(match kind {
            FinishKind::Foil => t!("The foil takes the shape of the linked artwork and moves with it. Hide the artwork's layer to stamp foil without ink."),
            FinishKind::Emboss => t!("The relief takes the shape of the linked artwork and moves with it. Hide the artwork's layer for blind embossing (no ink). Add foil to the same artwork for raised foil."),
            FinishKind::SpotUv => t!("A clear varnish only in the shape of the linked artwork, on top of the overall coating. Gloss on matte PP makes the shape shine."),
            FinishKind::White => t!("White ink under the colours in the shape of the linked artwork. On kraft or coloured paper, the colours come out bright where the white is."),
        });
        let remove = match kind {
            FinishKind::Foil => t!("Remove the foil"),
            FinishKind::Emboss => t!("Remove the embossing"),
            FinishKind::SpotUv => t!("Remove the spot UV"),
            FinishKind::White => t!("Remove the white ink"),
        };
        if ui.button(remove).on_hover_text(t!("Ctrl+Z undoes this")).clicked() {
            self.person("finish.delete", json!({ "id": id }));
        }
    }

    /// 加工の数値のつまみ。引いている間は見た目だけ変え、離したときに 1 回の操作として記録する。
    fn finish_slider(&mut self, r: egui::Response, index: usize, id: u32, key: &str, value: f32) {
        let get = |f: &Finish| match key {
            "wave" => f.wave as f32,
            "height" => f.height,
            _ => f.edge,
        };
        let set = |f: &mut Finish, v: f32| match key {
            "wave" => f.wave = v.round().clamp(0.0, 100.0) as u8,
            "height" => f.height = v,
            _ => f.edge = v,
        };
        if r.drag_started() {
            self.slider_before = Some(get(&self.finishes[index]));
        }
        if value != get(&self.finishes[index]) {
            if r.dragged() {
                set(&mut self.finishes[index], value);
                (self.art_dirty, self.back_dirty) = (true, true);
            } else {
                self.person("finish.set", json!({ "id": id, key: value }));
            }
        }
        if r.drag_stopped()
            && let Some(before) = self.slider_before.take()
        {
            let after = get(&self.finishes[index]);
            set(&mut self.finishes[index], before);
            if after != before {
                self.person("finish.set", json!({ "id": id, key: after }));
            }
        }
    }
}

/// 加工の版の絵（`back` が真なら紙の裏）。2 枚 1 組。加工がなければ None。
///
/// 1 枚目: R が箔の量、G が箔の種類、B が箔のうねり、A が浮き出しの高さ（128 が 0、255 が `MAX_RELIEF_MM`、0 がその逆）。
/// 2 枚目: R が部分 UV ニスの量、G がそのつや消しの度合い（0 がグロス、255 がマット）、B が白版の量、A は使わない。
/// `frame` があれば、その細かさで（書き出し）。なければ画面の細かさで、大きさは `w`、`h`。
fn make_finish_maps(surface: &pakenoba_core::surface::Surface, tpl: &pakenoba_core::template::Template, items: &[(Finish, crate::paint::Placed)], w: usize, h: usize, back: bool, frame: Option<crate::art::Frame>) -> Option<[Vec<u8>; 2]> {
    let ppm = frame.map_or(crate::art::PX_PER_MM, |f| f.ppm);
    let mut map: Option<Vec<u8>> = None;
    let mut extra: Option<Vec<u8>> = None;
    let mut relief: Option<Vec<f32>> = None;
    for (finish, shape) in items {
        let mut layer = vec![0u8; w * h * 4];
        let canvas = match frame {
            Some(frame) => Canvas::at(frame, &mut layer),
            None => Canvas::screen(w, h, &mut layer),
        };
        paint(surface, tpl, std::slice::from_ref(shape), Marks::default(), back, canvas);
        let map = map.get_or_insert_with(|| [0u8, 0, 0, 128].repeat(w * h));
        let extra = extra.get_or_insert_with(|| [0u8, 0, 0, 255].repeat(w * h));
        match finish.kind {
            FinishKind::SpotUv => {
                let rough = if finish.matte { 255 } else { 0 };
                for (m, p) in extra.chunks_exact_mut(4).zip(layer.chunks_exact(4)) {
                    if p[3] > 0 {
                        m[0] = m[0].max(p[3]);
                        m[1] = rough;
                    }
                }
                continue;
            }
            FinishKind::White => {
                for (m, p) in extra.chunks_exact_mut(4).zip(layer.chunks_exact(4)) {
                    m[2] = m[2].max(p[3]);
                }
                continue;
            }
            _ => {}
        }
        if finish.kind == FinishKind::Emboss {
            // 形を、縁の幅だけぼかして坂にし、高さを掛けて足す（重なったエンボスは足し合わせる）。
            let mut cover: Vec<f32> = layer.chunks_exact(4).map(|p| p[3] as f32 / 255.0).collect();
            let r = (finish.edge * ppm * 0.5).round() as usize;
            soften(&mut cover, w, h, r.max(1));
            let sign = if finish.deboss { -1.0 } else { 1.0 };
            let heights = relief.get_or_insert_with(|| vec![0.0f32; w * h]);
            for (v, c) in heights.iter_mut().zip(&cover) {
                *v += sign * finish.height * c;
            }
            continue;
        }
        let code = foil_code(finish.foil);
        let wave = (finish.wave.min(100) as u32 * 255 / 100) as u8;
        for (m, p) in map.chunks_exact_mut(4).zip(layer.chunks_exact(4)) {
            if p[3] > 0 {
                // 上に重ねた加工が勝つ（量は大きいほう）。
                m[0] = m[0].max(p[3]);
                m[1] = code;
                m[2] = wave;
            }
        }
    }
    if let (Some(map), Some(relief)) = (&mut map, &relief) {
        for (m, v) in map.chunks_exact_mut(4).zip(relief) {
            m[3] = (128.0 + v / MAX_RELIEF_MM * 127.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some([map?, extra?])
}

type Maps = Arc<[Vec<u8>; 2]>;
/// 最後に作った版（表と裏）と、その元の形と加工を表す文字列。
type Kept = [Option<(String, Option<Maps>)>; 2];
static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new([None, None]);
/// 別のスレッドで作っている版。
type Running = [Option<(String, std::sync::mpsc::Receiver<Option<Maps>>)>; 2];
static RUNNING: std::sync::Mutex<Running> = std::sync::Mutex::new([None, None]);

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 別のスレッドで作り終えた版を、とっておく。作り終えていたら true。
fn collect(side: usize) -> bool {
    let mut running = lock(&RUNNING);
    let Some((_, rx)) = &running[side] else { return false };
    match rx.try_recv() {
        Ok(maps) => {
            let (key, _) = running[side].take().expect("作っている版");
            lock(&KEPT)[side] = Some((key, maps));
            true
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => false,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            running[side] = None;
            false
        }
    }
}

/// 別のスレッドで作っていた版ができたか（できたら、表と裏のどちらか）。作っている途中なら、画面を描き直し続けるよう頼む。
pub(super) fn maps_arrived(ctx: &egui::Context) -> [bool; 2] {
    let arrived = [collect(0), collect(1)];
    if lock(&RUNNING).iter().any(Option::is_some) {
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
    }
    arrived
}
