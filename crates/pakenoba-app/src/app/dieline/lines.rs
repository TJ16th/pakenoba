//! 型の線を 1 本ずつ直す画面。読み込みの欄から開く、大きな窓。
//!
//! - 線をクリックで選ぶ（Shift で足す、外す）。何もないところをドラッグすると、囲んだ線を選ぶ。
//! - ホイールで拡大、縮小。右ボタンか真ん中のボタンでドラッグすると、動かす。
//! - 選んだ線を、切り線（C）、折り線（F）、ミシン目（P）、使わない（X、Delete）、自動（A、まとまりの種類に戻す）にする。
//! - Ctrl+Z で戻し、Ctrl+Shift+Z（Ctrl+Y）でやり直し。Ctrl+A ですべて選ぶ。Esc は、選んでいれば選ぶのをやめ、なければ取り消し。
//! - 切り線と折り線が重なるところは黄色で示し、どちらにするかを決められる。

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui;
use pakenoba_core::dieline::LineKind;
use pakenoba_i18n::t;

use super::{DielineImport, kind_color, paint_panels};
use crate::app::theme;

/// 線の上とみなす、画面での距離（px）。
const HIT: f32 = 6.0;

/// 線を直す画面の状態。
pub(in crate::app) struct Editor {
    /// ぴったり入る大きさに対する倍率。
    zoom: f32,
    /// 画面での、真ん中からのずれ。
    pan: egui::Vec2,
    selected: BTreeSet<usize>,
    /// 囲んで選ぶときの、ドラッグを始めた点。
    drag: Option<egui::Pos2>,
    undo: Vec<BTreeMap<usize, LineKind>>,
    redo: Vec<BTreeMap<usize, LineKind>>,
    /// 開いたときの手直し（取り消しで戻す）。
    before: (BTreeMap<usize, LineKind>, bool),
    show_ignored: bool,
}

impl Editor {
    pub(super) fn new(session: &DielineImport) -> Editor {
        Editor {
            zoom: 1.0,
            pan: egui::Vec2::ZERO,
            selected: BTreeSet::new(),
            drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
            before: (session.settings.paths.clone(), session.settings.crease_wins),
            show_ignored: true,
        }
    }
}

/// 画面の中の、型紙の座標（mm）と画面の点の対応。
struct View {
    center: egui::Pos2,
    mid: [f32; 2],
    scale: f32,
}

impl View {
    fn to_screen(&self, p: [f32; 2]) -> egui::Pos2 {
        egui::pos2(self.center.x + (p[0] - self.mid[0]) * self.scale, self.center.y - (p[1] - self.mid[1]) * self.scale)
    }

    fn to_paper(&self, s: egui::Pos2) -> [f32; 2] {
        [self.mid[0] + (s.x - self.center.x) / self.scale, self.mid[1] - (s.y - self.center.y) / self.scale]
    }
}

/// 点と線分の距離。
fn distance(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let l = ab.length_sq();
    let k = if l < 1e-9 { 0.0 } else { ((p - a).dot(ab) / l).clamp(0.0, 1.0) };
    (a + ab * k - p).length()
}

impl DielineImport {
    /// 線の種類（手で決めていれば、それ。なければ、まとまりの種類）。
    pub(super) fn path_kind(&self, index: usize) -> LineKind {
        let group = self.drawing.paths[index].group;
        self.settings.paths.get(&index).or(self.settings.kinds.get(group)).copied().unwrap_or(LineKind::Ignore)
    }

    /// 型紙の座標（mm）にした線。
    pub(super) fn paper_paths(&self) -> Vec<Vec<[f32; 2]>> {
        let (min, max) = self.drawing.bounds();
        let unit = self.settings.unit_mm;
        let mirror = self.settings.mirror;
        let place = |p: [f32; 2]| {
            let x = if mirror { max[0] - p[0] } else { p[0] - min[0] };
            [x * unit, (p[1] - min[1]) * unit]
        };
        self.drawing.paths.iter().map(|path| path.points.iter().map(|&p| place(p)).collect()).collect()
    }

    /// 選んだ線の種類を変える（None なら、まとまりの種類に戻す）。
    fn set_kind(&mut self, kind: Option<LineKind>) {
        let Some(editor) = self.lines.as_mut() else { return };
        if editor.selected.is_empty() {
            return;
        }
        let mut next = self.settings.paths.clone();
        for &i in &editor.selected {
            match kind {
                Some(k) => {
                    next.insert(i, k);
                }
                None => {
                    next.remove(&i);
                }
            }
        }
        if next != self.settings.paths {
            editor.undo.push(std::mem::replace(&mut self.settings.paths, next));
            editor.redo.clear();
            self.rebuild();
        }
    }

    fn step(&mut self, back: bool) {
        let Some(editor) = self.lines.as_mut() else { return };
        let (from, to) = if back { (&mut editor.undo, &mut editor.redo) } else { (&mut editor.redo, &mut editor.undo) };
        if let Some(paths) = from.pop() {
            to.push(std::mem::replace(&mut self.settings.paths, paths));
            self.rebuild();
        }
    }
}

/// 線を直す画面を出す。閉じたら true（完了でも取り消しでも）。
pub(super) fn show(ctx: &egui::Context, session: &mut DielineImport) -> bool {
    let Some(editor) = session.lines.as_mut() else { return true };
    // Esc は、選んでいれば選ぶのをやめるだけ。
    if !editor.selected.is_empty() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        editor.selected.clear();
    }
    let screen = ctx.content_rect();
    let width = (screen.width() - 64.0).max(640.0);
    let height = (screen.height() - 190.0).max(360.0);
    let buttons = [super::super::dialog::Button::accept(t!("Use these lines"), true), super::super::dialog::Button::cancel(t!("Cancel"))];
    let title = t!("Fix the lines one by one: {}", session.name);
    let picked = super::super::dialog::show(ctx, "dieline-lines", &title, width, &buttons, |ui| {
        ui.horizontal_top(|ui| {
            let side = 250.0;
            canvas(ui, session, egui::vec2(width - 32.0 - side - 12.0, height));
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.set_width(side);
                side_panel(ui, session);
            });
        });
        keys(ui, session);
    });
    match picked {
        Some(0) => {
            session.lines = None;
            true
        }
        Some(_) => {
            if let Some(editor) = session.lines.take() {
                session.settings.paths = editor.before.0;
                session.settings.crease_wins = editor.before.1;
                session.rebuild();
            }
            true
        }
        None => false,
    }
}

/// キーで種類を決める。
fn keys(ui: &egui::Ui, session: &mut DielineImport) {
    let (kind, undo, redo, all) = ui.input(|i| {
        let plain = i.modifiers.is_none() || i.modifiers == egui::Modifiers::SHIFT;
        let kind = if !plain {
            None
        } else if i.key_pressed(egui::Key::C) {
            Some(Some(LineKind::Cut))
        } else if i.key_pressed(egui::Key::F) {
            Some(Some(LineKind::Crease))
        } else if i.key_pressed(egui::Key::P) {
            Some(Some(LineKind::Perforation))
        } else if i.key_pressed(egui::Key::X) || i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace) {
            Some(Some(LineKind::Ignore))
        } else if i.key_pressed(egui::Key::A) {
            Some(None)
        } else {
            None
        };
        let command = i.modifiers.command;
        let undo = command && !i.modifiers.shift && i.key_pressed(egui::Key::Z);
        let redo = command && ((i.modifiers.shift && i.key_pressed(egui::Key::Z)) || i.key_pressed(egui::Key::Y));
        let all = command && i.key_pressed(egui::Key::A);
        (kind, undo, redo, all)
    });
    if let Some(kind) = kind {
        session.set_kind(kind);
    }
    if undo {
        session.step(true);
    }
    if redo {
        session.step(false);
    }
    if all {
        let visible: BTreeSet<usize> = (0..session.drawing.paths.len()).filter(|&i| session.lines.as_ref().is_some_and(|e| e.show_ignored) || session.path_kind(i) != LineKind::Ignore).collect();
        if let Some(editor) = session.lines.as_mut() {
            editor.selected = visible;
        }
    }
}

/// 線を描いて、選ぶ所。
fn canvas(ui: &mut egui::Ui, session: &mut DielineImport, size: egui::Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 4.0, theme::SUNKEN);
    let paths = session.paper_paths();
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for p in paths.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if !(lo[0].is_finite() && hi[0] > lo[0]) {
        return;
    }
    let kinds: Vec<LineKind> = (0..paths.len()).map(|i| session.path_kind(i)).collect();
    let Some(editor) = session.lines.as_mut() else { return };
    let fit = ((rect.width() - 40.0) / (hi[0] - lo[0])).min((rect.height() - 40.0) / (hi[1] - lo[1]).max(1e-3));
    let mut view = View { center: rect.center() + editor.pan, mid: [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5], scale: fit * editor.zoom };

    // 拡大と、動かす。
    if let Some(at) = response.hover_pos() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let factor = pinch * (scroll * 0.0025).exp();
        if (factor - 1.0).abs() > 1e-4 {
            let paper = view.to_paper(at);
            editor.zoom = (editor.zoom * factor).clamp(0.2, 200.0);
            view.scale = fit * editor.zoom;
            let moved = at - view.to_screen(paper);
            editor.pan += moved;
            view.center += moved;
        }
    }
    if response.dragged_by(egui::PointerButton::Secondary) || response.dragged_by(egui::PointerButton::Middle) {
        editor.pan += response.drag_delta();
        view.center += response.drag_delta();
    }

    // いちばん近い線。
    let show_ignored = editor.show_ignored;
    let visible = |i: usize| show_ignored || kinds[i] != LineKind::Ignore;
    let screen: Vec<Vec<egui::Pos2>> = paths.iter().map(|path| path.iter().map(|&p| view.to_screen(p)).collect()).collect();
    let nearest = |at: egui::Pos2| -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, pts) in screen.iter().enumerate() {
            if !visible(i) {
                continue;
            }
            for pair in pts.windows(2) {
                let d = distance(at, pair[0], pair[1]);
                if d < HIT && best.is_none_or(|(_, b)| d < b) {
                    best = Some((i, d));
                }
            }
        }
        best.map(|(i, _)| i)
    };
    let hover = if editor.drag.is_none() { response.hover_pos().and_then(nearest) } else { None };
    let shift = ui.input(|i| i.modifiers.shift);

    // クリックで選ぶ。
    if response.clicked_by(egui::PointerButton::Primary) {
        match hover {
            Some(i) if shift => {
                if !editor.selected.remove(&i) {
                    editor.selected.insert(i);
                }
            }
            Some(i) => {
                editor.selected = BTreeSet::from([i]);
            }
            None if !shift => editor.selected.clear(),
            None => {}
        }
    }
    // ドラッグで囲んで選ぶ（線が全部入っていれば選ぶ）。
    if response.drag_started_by(egui::PointerButton::Primary) {
        editor.drag = response.interact_pointer_pos().map(|p| p - response.drag_delta());
    }
    let mut boxed = None;
    if let (Some(start), Some(now)) = (editor.drag, response.interact_pointer_pos().or(response.hover_pos())) {
        boxed = Some(egui::Rect::from_two_pos(start, now));
    }
    if response.drag_stopped_by(egui::PointerButton::Primary) {
        if let Some(area) = boxed {
            let inside: Vec<usize> = (0..screen.len()).filter(|&i| visible(i) && !screen[i].is_empty() && screen[i].iter().all(|&p| area.contains(p))).collect();
            if !shift {
                editor.selected.clear();
            }
            editor.selected.extend(inside);
        }
        editor.drag = None;
        boxed = None;
    }

    // 描く: パネル、選んだ線のふち、線、重なり。
    if let Ok((tpl, report)) = &session.built {
        paint_panels(&painter, tpl, &|p| view.to_screen(p));
        let warn = egui::Color32::from_rgba_unmultiplied(250, 200, 60, 150);
        for &(a, b) in &report.overlaps {
            painter.line_segment([view.to_screen(a), view.to_screen(b)], egui::Stroke::new(7.0, warn));
        }
    }
    let editor = session.lines.as_ref().expect("editor");
    for (i, pts) in screen.iter().enumerate() {
        if !visible(i) {
            continue;
        }
        let halo = if editor.selected.contains(&i) {
            Some(egui::Color32::from_rgba_unmultiplied(120, 180, 255, 150))
        } else if hover == Some(i) {
            Some(egui::Color32::from_rgba_unmultiplied(255, 255, 255, 70))
        } else {
            None
        };
        if let Some(color) = halo {
            painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(6.0, color)));
        }
    }
    for (i, pts) in screen.iter().enumerate() {
        if !visible(i) {
            continue;
        }
        let kind = kinds[i];
        let manual = session.settings.paths.contains_key(&i);
        let width = match (kind, manual) {
            (LineKind::Ignore, _) => 1.0,
            (_, true) => 2.2,
            _ => 1.4,
        };
        if kind == LineKind::Perforation {
            painter.extend(egui::Shape::dashed_line(pts, egui::Stroke::new(width, kind_color(kind)), 5.0, 3.0));
        } else {
            painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(width, kind_color(kind))));
        }
    }
    if let Some(area) = boxed {
        painter.rect(area, 0.0, egui::Color32::from_rgba_unmultiplied(120, 180, 255, 30), egui::Stroke::new(1.0, theme::ACCENT), egui::StrokeKind::Inside);
    }
    // 指している線の名前。
    if let (Some(i), Some(at)) = (hover, response.hover_pos()) {
        let group = &session.drawing.groups[session.drawing.paths[i].group];
        let how = if session.settings.paths.contains_key(&i) { t!("set by hand") } else { t!("from its group") };
        let text = format!("{} · {} ({how})", group.name, pakenoba_i18n::tr(kinds[i].label()));
        let font = egui::TextStyle::Small.resolve(ui.style());
        let galley = painter.layout_no_wrap(text, font, theme::TEXT);
        let pos = at + egui::vec2(14.0, 10.0);
        let back = egui::Rect::from_min_size(pos, galley.size()).expand(4.0);
        painter.rect_filled(back, 3.0, theme::PANEL);
        painter.galley(pos, galley, theme::TEXT);
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(if hover.is_some() { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Crosshair });
    }
}

/// 右の欄: 選んだ線の種類のボタン、重なりの決め方、結果。
fn side_panel(ui: &mut egui::Ui, session: &mut DielineImport) {
    let selected = session.lines.as_ref().map_or(0, |e| e.selected.len());
    ui.label(egui::RichText::new(t!("{} line(s) selected", selected)).strong());
    ui.small(egui::RichText::new(t!("Click a line to select it (Shift adds). Drag around lines to select them. Scroll to zoom, drag with the right button to move.")).color(theme::MUTED));
    ui.add_space(6.0);
    let mut pick = None;
    ui.add_enabled_ui(selected > 0, |ui| {
        for (kind, key) in [(LineKind::Cut, "C"), (LineKind::Crease, "F"), (LineKind::Perforation, "P"), (LineKind::Ignore, "X")] {
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                ui.painter().line_segment([dot.left_center(), dot.right_center()], egui::Stroke::new(2.5, kind_color(kind)));
                if ui.add_sized([180.0, 24.0], egui::Button::new(pakenoba_i18n::tr(kind.label()))).on_hover_text(t!("Key: {key}")).clicked() {
                    pick = Some(Some(kind));
                }
            });
        }
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            if ui.add_sized([180.0, 24.0], egui::Button::new(t!("Back to automatic"))).on_hover_text(t!("Use the kind of the line's group again. Key: A")).clicked() {
                pick = Some(None);
            }
        });
    });
    if let Some(kind) = pick {
        session.set_kind(kind);
    }
    ui.horizontal(|ui| {
        let (can_undo, can_redo) = session.lines.as_ref().map_or((false, false), |e| (!e.undo.is_empty(), !e.redo.is_empty()));
        if ui.add_enabled(can_undo, egui::Button::new(t!("Undo"))).clicked() {
            session.step(true);
        }
        if ui.add_enabled(can_redo, egui::Button::new(t!("Redo"))).clicked() {
            session.step(false);
        }
        if ui.button(t!("Fit")).on_hover_text(t!("Show the whole dieline")).clicked()
            && let Some(editor) = session.lines.as_mut()
        {
            editor.zoom = 1.0;
            editor.pan = egui::Vec2::ZERO;
        }
    });
    ui.separator();

    // 重なり。
    let overlaps = session.built.as_ref().map_or(0, |(_, r)| r.overlaps.len());
    ui.label(egui::RichText::new(t!("Where cut and crease lines overlap")).strong());
    if overlaps > 0 || session.settings.crease_wins {
        ui.small(egui::RichText::new(t!("{} place(s), shown in yellow.", overlaps)).color(theme::WARN));
    } else {
        ui.small(egui::RichText::new(t!("None.")).color(theme::MUTED));
    }
    let mut wins = session.settings.crease_wins;
    if ui.radio_value(&mut wins, false, t!("Make them cut lines")).changed() | ui.radio_value(&mut wins, true, t!("Make them crease lines")).on_hover_text(t!("Use this when a panel is drawn as its own closed cut shape over a crease, for example a glue flap.")).changed() {
        session.settings.crease_wins = wins;
        session.rebuild();
    }
    ui.separator();

    let manual = session.settings.paths.len();
    ui.label(t!("{} line(s) set by hand", manual));
    if ui.add_enabled(manual > 0, egui::Button::new(t!("Clear all hand settings"))).clicked()
        && let Some(editor) = session.lines.as_mut()
    {
        editor.undo.push(std::mem::take(&mut session.settings.paths));
        editor.redo.clear();
        session.rebuild();
    }
    if let Some(editor) = session.lines.as_mut() {
        ui.checkbox(&mut editor.show_ignored, t!("Show lines that are not used"));
    }
    ui.separator();
    match &session.built {
        Ok((_, report)) => {
            ui.label(t!("{} panels, {} folds. Flat size {:.0} × {:.0} mm.", report.panels, report.folds.len(), report.size[0], report.size[1]));
            if report.dropped > 0 {
                ui.small(egui::RichText::new(t!("{} piece(s) not joined by a fold were left out (waste, holes).", report.dropped)).color(theme::MUTED));
            }
        }
        Err(e) => {
            ui.colored_label(theme::BAD, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 画面と型紙の座標は行き来できる() {
        let view = View { center: egui::pos2(300.0, 200.0), mid: [50.0, 40.0], scale: 2.5 };
        let p = [12.0, 77.0];
        let back = view.to_paper(view.to_screen(p));
        assert!((back[0] - p[0]).abs() < 1e-4 && (back[1] - p[1]).abs() < 1e-4);
        assert!((distance(egui::pos2(5.0, 3.0), egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0)) - 3.0).abs() < 1e-5);
        assert!((distance(egui::pos2(14.0, 3.0), egui::pos2(0.0, 0.0), egui::pos2(10.0, 0.0)) - 5.0).abs() < 1e-5);
    }
}
