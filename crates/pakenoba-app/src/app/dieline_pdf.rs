//! 印刷用の版下（PDF と、PDF 互換の Illustrator の .ai）から、型の線を読む。
//!
//! 版下には、型の線（切り線、折り線、ミシン目）と、絵柄、トンボ、寸法、注意書きがいっしょに入っている。
//! 読むのは VectorCraft の PDF の読み込みで、Illustrator のレイヤー（PDF のオプションコンテンツ）と、特色の名前、
//! 線の色、太さ、破線をそのまま受け取る。
//!
//! 1. 塗りのない線（線だけのパス）を、型の線の候補にする。塗りのあるもの、画像、文字は絵柄なので使わない。
//! 2. 候補を「レイヤー × インク（特色の名前か色）× 破線かどうか」のまとまりに分ける。
//! 3. まとまりごとに種類を当てる（上から順に）:
//!    - 特色やレイヤーの名前の言葉（カット、抜き、cut、die → 切り。スジ、折、crease、fold → 折り。ミシン → ミシン目。
//!      トンボ、寸法、塗り足し、Registration → 使わない）。
//!    - 形: つながった線で、いちばん大きく囲むまとまりが切り線。破線は折り線。切り線の内側で、線の端が切り線や
//!      ほかの線につながっているまとまりは折り線。外側にあるもの、ばらばらの短い線（トンボ）は使わない。
//!    - 色: 赤やマゼンタは切り、緑、青、シアンは折り。
//! 4. まとまりをレイヤーに分けた DXF（mm）にして、今の DXF の読み込みに渡す。案件に入るのもこの DXF なので、
//!    版下そのもの（絵柄を含む）は案件に入らない。

use std::collections::HashMap;

use pakenoba_core::dieline::{Drawing, Group, LineKind, P2, Path};
use pakenoba_i18n::t;
use vectorcraft_doc::color::{Color, Paint};
use vectorcraft_doc::{AppearanceItem, Node, NodeKind};

/// 版下として読むファイルの拡張子。
pub(super) const EXTENSIONS: [&str; 2] = ["pdf", "ai"];

/// 1 pt の mm。
const PT_MM: f32 = 25.4 / 72.0;

/// 曲線を折れ線にするときの、ずれの上限（pt）。
const FLATTEN_PT: f64 = 0.05;

/// 端どうしが「つながっている」とみなす距離（pt）。
const JOIN_PT: f32 = 1.0;

/// 折り線の端が、切り線の「近く」にあるとみなす距離（pt、約 4 mm）。折り線は、切り線の手前で止めて描くことが多い。
const NEAR_PT: f32 = 11.5;

/// 版下として読むファイルか（拡張子で）。
pub(super) fn is_print_file(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// 版下から読んだ型の線。
#[derive(Debug)]
pub(super) struct PrintDieline {
    /// まとまりと線（座標は mm、上が +Y）。
    pub drawing: Drawing,
    /// 型の線の候補にしなかったもの（塗りのある絵柄、画像、文字）の数。
    pub art: usize,
    /// 読み込みの注意（ページが複数あった、など）。
    pub notes: Vec<String>,
}

/// まとまりの見分けに使う、線の性質。
#[derive(Clone, Debug, PartialEq)]
struct Look {
    /// いちばん上のレイヤーの名前（なければ空）。
    layer: String,
    /// 特色の名前。なければ None。
    ink: Option<String>,
    /// 線の色（sRGB、0〜1）。
    rgb: [f32; 3],
    /// 色を言葉にしたもの（「C0 M100 Y100 K0」など）。
    color: String,
    dashed: bool,
}

impl Look {
    fn key(&self) -> String {
        format!("{}\u{1}{}\u{1}{}\u{1}{}", self.layer, self.ink.as_deref().unwrap_or(""), self.color, self.dashed)
    }

    /// まとまりの名前（読み込みの欄に出る）。
    fn name(&self) -> String {
        let mut parts = Vec::new();
        if !self.layer.is_empty() {
            parts.push(self.layer.clone());
        }
        parts.push(self.ink.clone().unwrap_or_else(|| self.color.clone()));
        if self.dashed {
            parts.push(t!("dashed").to_owned());
        }
        parts.join(" · ")
    }
}

/// 版下を読む。`ai` は Illustrator のファイルか（色の扱いが少し違う）。
pub(super) fn read_print(bytes: &[u8], ai: bool) -> Result<PrintDieline, String> {
    let (walk, notes, _) = walk_print(bytes, ai, vectorcraft_pdf::TextAs::Text)?;
    let (walk, kinds) = walk.classified();
    Ok(walk.finish(kinds, notes).0)
}

/// 版下を読んで、線を集める。`text_as` は文字の読み方（絵柄を描くときは輪郭にする）。
fn walk_print(bytes: &[u8], ai: bool, text_as: vectorcraft_pdf::TextAs) -> Result<(Walk, Vec<String>, vectorcraft_doc::Document), String> {
    let opts = vectorcraft_pdf::ImportOptions {
        pages: Some(vec![0]),
        max_pages: Some(1),
        crop: vectorcraft_pdf::CropTo::Media,
        text_as,
        layers: true,
        uncalibrated_rgb: ai,
        ..Default::default()
    };
    let report = vectorcraft_pdf::import_with_report(bytes, &opts).map_err(|e| {
        if ai {
            t!("Could not read this Illustrator file. Save it with \"Create PDF Compatible File\" on, or save a PDF: {e}").to_owned()
        } else {
            t!("Could not read the PDF: {e}").to_owned()
        }
    })?;
    if report.only_text {
        return Err(t!("This Illustrator file was saved without its PDF part. Save it again with \"Create PDF Compatible File\" on.").to_owned());
    }
    let mut notes = Vec::new();
    let pages = vectorcraft_pdf::info(bytes, None).map(|i| i.pages.len()).unwrap_or(1);
    if pages > 1 {
        notes.push(t!("The file has {pages} pages; only the first page was read.").to_owned());
    }
    let mut walk = Walk::default();
    for layer in &report.document.layers {
        walk.node(layer, "", None);
    }
    if walk.paths.is_empty() {
        return Err(t!("No lines (strokes without a fill) were found. The dieline may be filled shapes or a picture.").to_owned());
    }
    Ok((walk, notes, report.document))
}

/// 文書をたどって、線だけのパスを集める。
#[derive(Default)]
struct Walk {
    looks: Vec<Look>,
    index: HashMap<String, usize>,
    /// まとまりの番号と、折れ線（pt、文書の座標）。
    paths: Vec<(usize, Vec<P2>)>,
    /// 折れ線ごとの、元のオブジェクト（複合パスなら、その親）。絵柄を取り出すとき、型の線を消すのに使う。
    owners: Vec<vectorcraft_doc::NodeId>,
    /// まとまりが、型ではない「線の印」（見当合わせの色、型の外の線）か。絵柄にも入れない。
    marks: Vec<bool>,
    art: usize,
}

impl Walk {
    /// `layer` はいちばん上のレイヤーの名前。`inherited` は、複合パスのように、子に見た目を渡す親の見た目。
    fn node(&mut self, node: &Node, layer: &str, inherited: Option<(&vectorcraft_doc::Appearance, vectorcraft_doc::NodeId)>) {
        match &node.kind {
            NodeKind::Layer { children, .. } => {
                // いちばん上のレイヤーの名前で分ける（サブレイヤーは、親の名前のまま）。
                // レイヤーのない PDF は、ページが「Page 1」のようなレイヤーになる。その名前は出さない。
                let own = node.name.clone().unwrap_or_default();
                let own = if own.strip_prefix("Page ").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())) { String::new() } else { own };
                let name = if layer.is_empty() { own } else { layer.to_owned() };
                for child in children {
                    self.node(child, &name, None);
                }
            }
            NodeKind::Group { children, clip } => {
                for (i, child) in children.iter().enumerate() {
                    // クリップグループのいちばん下はクリップの形（描かれない）。
                    if *clip && i == 0 {
                        continue;
                    }
                    self.node(child, layer, None);
                }
            }
            NodeKind::Compound { children, .. } => {
                for child in children {
                    self.node(child, layer, Some((&node.appearance, node.id)));
                }
            }
            NodeKind::Path { path, clipping, guide, .. } => {
                if *clipping || *guide {
                    return;
                }
                let own = &node.appearance;
                let look = if own.items.is_empty() { inherited.map_or(&**own, |(a, _)| a) } else { &**own };
                let owner = inherited.map_or(node.id, |(_, id)| id);
                let filled = look.items.iter().any(|i| matches!(i, AppearanceItem::Fill(f) if f.visible && !matches!(f.paint, Paint::None)));
                let stroke = look.items.iter().find_map(|i| match i {
                    AppearanceItem::Stroke(s) if s.visible && !matches!(s.paint, Paint::None) => Some(s),
                    _ => None,
                });
                let Some(stroke) = stroke else {
                    self.art += 1;
                    return;
                };
                // 塗りのあるものは絵柄。ただし、特色の線は型の線のことがある（白い塗りの切り抜きなど）。
                let ink = match &stroke.paint {
                    Paint::Solid { swatch, .. } => swatch.clone(),
                    _ => None,
                };
                if filled && ink.is_none() {
                    self.art += 1;
                    return;
                }
                let color = match &stroke.paint {
                    Paint::Solid { color, .. } => *color,
                    _ => Color::BLACK,
                };
                let dashed = stroke.dash.as_ref().is_some_and(|d| d.pattern.iter().any(|&v| v > 0.0) && d.pattern.len() >= 2);
                let look = Look { layer: layer.to_owned(), ink, rgb: srgb(&color), color: describe(&color), dashed };
                let key = look.key();
                let registration = look.ink.as_deref().is_some_and(|i| kind_from_words(i) == Some(LineKind::Ignore) && (i.eq_ignore_ascii_case("all") || i.to_lowercase().contains("registration")));
                let group = *self.index.entry(key).or_insert_with(|| {
                    self.looks.push(look);
                    self.marks.push(registration);
                    self.looks.len() - 1
                });
                for line in flatten(&path.to_bezpath()) {
                    self.paths.push((group, line));
                    self.owners.push(owner);
                }
            }
            NodeKind::Text(_) | NodeKind::Image(_) => self.art += 1,
            _ => {}
        }
    }

    /// 種類を当て、型の外の線と内側の離れた形を分ける。
    fn classified(mut self) -> (Walk, Vec<LineKind>) {
        let mut kinds = classify(&self.looks, &self.paths);
        self.split_outside(&mut kinds);
        (self, kinds)
    }

    fn finish(self, kinds: Vec<LineKind>, notes: Vec<String>) -> (PrintDieline, Walk) {
        // mm にして、上を +Y に（PDF の読み込みは、上が -Y）。
        let paths: Vec<Path> = self.paths.iter().map(|(g, pts)| Path { group: *g, points: pts.iter().map(|p| [p[0] * PT_MM, -p[1] * PT_MM]).collect() }).collect();
        let groups = self
            .looks
            .iter()
            .enumerate()
            .map(|(i, look)| Group { name: look.name(), color: aci(kinds[i], look.rgb), count: self.paths.iter().filter(|(g, _)| *g == i).count(), guess: kinds[i] })
            .collect();
        let art = self.art;
        (PrintDieline { drawing: Drawing { groups, paths, unit_mm: Some(1.0), skipped: art }, art, notes }, self)
    }
}

impl Walk {
    /// 切り線の外にある線（同じ色で描いたトンボ、寸法など）を、型の線のまとまりから「型の外の線」のまとまりへ分ける。
    fn split_outside(&mut self, kinds: &mut Vec<LineKind>) {
        let Some((lo, hi)) = cut_frame(kinds, &self.paths) else { return };
        let inside = |pts: &[P2]| pts.iter().all(|p| p[0] >= lo[0] - 2.0 && p[1] >= lo[1] - 2.0 && p[0] <= hi[0] + 2.0 && p[1] <= hi[1] + 2.0);
        let mut moved: HashMap<usize, usize> = HashMap::new();
        for i in 0..self.paths.len() {
            let g = self.paths[i].0;
            if kinds[g] == LineKind::Ignore || inside(&self.paths[i].1) {
                continue;
            }
            let new = *moved.entry(g).or_insert_with(|| {
                let mut look = self.looks[g].clone();
                look.layer = if look.layer.is_empty() { t!("outside the dieline").to_owned() } else { format!("{} · {}", look.layer, t!("outside the dieline")) };
                self.looks.push(look);
                self.marks.push(true);
                kinds.push(LineKind::Ignore);
                self.looks.len() - 1
            });
            self.paths[i].0 = new;
        }
        // 切り線のまとまりで、型の外形とつながっていない内側の形（窓の穴、または同じ色で描いた絵柄の線）は、
        // 別のまとまりにして選べるようにする（はじめは切り線のまま）。
        for g in 0..kinds.len() {
            if kinds[g] != LineKind::Cut {
                continue;
            }
            let idx: Vec<usize> = (0..self.paths.len()).filter(|&i| self.paths[i].0 == g).collect();
            let lines: Vec<&Vec<P2>> = idx.iter().map(|&i| &self.paths[i].1).collect();
            let comps = components(&lines);
            let Some(main) = comps.iter().max_by(|a, b| {
                let f = |c: &Vec<usize>| area(c.iter().map(|&k| bounds(lines[k])).fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), (a, b)| ([lo[0].min(a[0]), lo[1].min(a[1])], [hi[0].max(b[0]), hi[1].max(b[1])])));
                f(a).total_cmp(&f(b))
            }) else {
                continue;
            };
            let apart: Vec<usize> = comps.iter().filter(|c| !std::ptr::eq(*c, main)).flatten().map(|&k| idx[k]).collect();
            if apart.is_empty() {
                continue;
            }
            let mut look = self.looks[g].clone();
            look.layer = if look.layer.is_empty() { t!("separate shapes inside").to_owned() } else { format!("{} · {}", look.layer, t!("separate shapes inside")) };
            self.looks.push(look);
            self.marks.push(false);
            kinds.push(LineKind::Cut);
            let new = self.looks.len() - 1;
            for i in apart {
                self.paths[i].0 = new;
            }
        }
    }
}

/// つながった線のかたまり（線の番号の集まり）。端が、ほかの線の端か途中に `JOIN_PT` より近ければつながっている。
fn components(lines: &[&Vec<P2>]) -> Vec<Vec<usize>> {
    let n = lines.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let boxes: Vec<(P2, P2)> = lines.iter().map(|l| bounds(l)).collect();
    for a in 0..n {
        for b in a + 1..n {
            let (la, ha) = boxes[a];
            let (lb, hb) = boxes[b];
            if la[0] > hb[0] + JOIN_PT || lb[0] > ha[0] + JOIN_PT || la[1] > hb[1] + JOIN_PT || lb[1] > ha[1] + JOIN_PT {
                continue;
            }
            let (x, y) = (lines[a], lines[b]);
            let touch = [x[0], x[x.len() - 1]].iter().any(|&e| touches(e, y)) || [y[0], y[y.len() - 1]].iter().any(|&e| touches(e, x));
            if touch {
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                parent[ra] = rb;
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    groups.into_values().collect()
}

fn bounds(pts: &[P2]) -> (P2, P2) {
    pts.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]))
}

/// いちばん大きく囲む、つながった線のかたまりの外接する四角（`lines` の中で）。
fn main_frame(lines: &[&Vec<P2>]) -> Option<(P2, P2)> {
    components(lines)
        .into_iter()
        .map(|c| c.iter().map(|&i| bounds(lines[i])).fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), (a, b)| ([lo[0].min(a[0]), lo[1].min(a[1])], [hi[0].max(b[0]), hi[1].max(b[1])])))
        .max_by(|a, b| area(*a).total_cmp(&area(*b)))
}

fn area((lo, hi): (P2, P2)) -> f32 {
    (hi[0] - lo[0]).max(0.0) * (hi[1] - lo[1]).max(0.0)
}

/// 切り線のまとまりの、いちばん大きなかたまりの外接する四角（型の範囲）。
fn cut_frame(kinds: &[LineKind], paths: &[(usize, Vec<P2>)]) -> Option<(P2, P2)> {
    let cut: Vec<&Vec<P2>> = paths.iter().filter(|(g, _)| kinds.get(*g) == Some(&LineKind::Cut)).map(|(_, p)| p).collect();
    main_frame(&cut)
}

/// 曲線を折れ線にする（部分パスごと）。
fn flatten(path: &vectorcraft_doc::geom::kurbo::BezPath) -> Vec<Vec<P2>> {
    let mut out: Vec<Vec<P2>> = Vec::new();
    let mut start = None;
    vectorcraft_doc::geom::kurbo::flatten(path, FLATTEN_PT, |el| match el {
        vectorcraft_doc::geom::kurbo::PathEl::MoveTo(p) => {
            out.push(vec![[p.x as f32, p.y as f32]]);
            start = Some(p);
        }
        vectorcraft_doc::geom::kurbo::PathEl::LineTo(p) => {
            if let Some(line) = out.last_mut() {
                line.push([p.x as f32, p.y as f32]);
            }
        }
        vectorcraft_doc::geom::kurbo::PathEl::ClosePath => {
            if let (Some(line), Some(s)) = (out.last_mut(), start) {
                let first = [s.x as f32, s.y as f32];
                if line.last() != Some(&first) {
                    line.push(first);
                }
            }
        }
        _ => {}
    });
    out.retain(|l| l.len() >= 2);
    out
}

// ---- 種類を当てる ----

/// 名前の言葉から当てる。分からなければ None。
fn kind_from_words(text: &str) -> Option<LineKind> {
    let lower = text.trim().to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    // 見当合わせの色（トンボ）。
    if lower == "all" || lower == "[registration]" || has(&["registration", "レジストレーション"]) {
        return Some(LineKind::Ignore);
    }
    // 使わないものを先に（「cutmark」はトンボ、「bleed」は塗り足し）。
    if has(&["トンボ", "とんぼ", "crop", "trim mark", "cutmark", "cut mark", "bleed", "塗り足し", "寸法", "dimension", "dim ", "text", "文字", "注意", "note", "safe", "guide", "ガイド", "glue", "のり", "糊", "artwork", "design", "デザイン", "絵柄", "白版", "white", "varnish", "ニス", "emboss", "foil", "箔"]) {
        // 「cut」を含む「cutcontour」を、「all」の誤判定で使わないにしないよう、型の言葉が強いときは型を優先する。
        if !has(&["cutcontour", "dieline", "die line", "die-line", "抜き型", "カット線"]) {
            return Some(LineKind::Ignore);
        }
    }
    if has(&["perf", "zipper", "tear", "ミシン", "ジッパー", "目打"]) {
        return Some(LineKind::Perforation);
    }
    if has(&["half", "ハーフ"]) {
        // ハーフカットは折りの形には使わない（ミシン目と同じく、線としてだけ出す）。
        return Some(LineKind::Perforation);
    }
    if has(&["crease", "fold", "score", "bend", "creasing", "折", "スジ", "すじ", "筋", "罫"]) {
        return Some(LineKind::Crease);
    }
    if has(&["cut", "knife", "die", "contour", "outline", "切", "抜", "カット", "トムソン", "型"]) {
        return Some(LineKind::Cut);
    }
    None
}

/// まとまりの線の外接する四角。
fn shapes(count: usize, paths: &[(usize, Vec<P2>)]) -> Vec<(P2, P2)> {
    let mut out = vec![([f32::MAX; 2], [f32::MIN; 2]); count];
    for (g, pts) in paths {
        let (lo, hi) = bounds(pts);
        let s = &mut out[*g];
        *s = ([s.0[0].min(lo[0]), s.0[1].min(lo[1])], [s.1[0].max(hi[0]), s.1[1].max(hi[1])]);
    }
    out
}

/// 点が、折れ線の端か途中に（`JOIN_PT` より近く）あるか。
fn touches(p: P2, line: &[P2]) -> bool {
    line.windows(2).any(|w| segment_distance(p, w[0], w[1]) < JOIN_PT)
}

fn segment_distance(p: P2, a: P2, b: P2) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 < 1e-12 { 0.0 } else { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0) };
    dist(p, [a[0] + d[0] * t, a[1] + d[1] * t])
}

fn dist(a: P2, b: P2) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// まとまりごとに種類を当てる。
fn classify(looks: &[Look], paths: &[(usize, Vec<P2>)]) -> Vec<LineKind> {
    let shapes = shapes(looks.len(), paths);
    // 1. 名前の言葉（特色の名前を先に、次にレイヤーの名前）。
    let mut kinds: Vec<Option<LineKind>> = looks.iter().map(|l| l.ink.as_deref().and_then(kind_from_words).or_else(|| kind_from_words(&l.layer))).collect();
    // 2. 形: 切り線がまだなければ、つながった線でいちばん大きく囲むまとまり。
    //    （まとまりの中で、つながった線のいちばん大きなかたまりで比べる。同じ色のトンボが混ざっていてもよいように）
    if !kinds.contains(&Some(LineKind::Cut)) {
        let outer = (0..looks.len())
            .filter(|&i| kinds[i].is_none() && !looks[i].dashed)
            .filter_map(|i| {
                let lines: Vec<&Vec<P2>> = paths.iter().filter(|(g, _)| *g == i).map(|(_, p)| p).collect();
                main_frame(&lines).map(|f| (i, area(f)))
            })
            .filter(|&(_, a)| a > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = outer {
            kinds[i] = Some(LineKind::Cut);
        }
    }
    // 切り線の囲む範囲。
    let cut: Vec<usize> = (0..looks.len()).filter(|&i| kinds[i] == Some(LineKind::Cut)).collect();
    let resolved: Vec<LineKind> = kinds.iter().map(|k| k.unwrap_or(LineKind::Ignore)).collect();
    let frame = cut_frame(&resolved, paths);
    let cut_lines: Vec<&Vec<P2>> = paths.iter().filter(|(g, _)| cut.contains(g)).map(|(_, p)| p).collect();
    for i in 0..looks.len() {
        if kinds[i].is_some() {
            continue;
        }
        let (min, max) = shapes[i];
        let inside = frame.is_some_and(|(lo, hi)| min[0] >= lo[0] - 2.0 && min[1] >= lo[1] - 2.0 && max[0] <= hi[0] + 2.0 && max[1] <= hi[1] + 2.0);
        if frame.is_some() && !inside {
            // 切り線の外（トンボ、寸法、注意書き）。
            kinds[i] = Some(LineKind::Ignore);
            continue;
        }
        if looks[i].dashed {
            kinds[i] = Some(LineKind::Crease);
            continue;
        }
        // 内側の線: 端の多くが切り線か、ほかの線につながっていれば折り線。
        let mine: Vec<&Vec<P2>> = paths.iter().filter(|(g, _)| *g == i).map(|(_, p)| p).collect();
        let mut ends = 0;
        let mut on_cut = 0;
        for line in &mine {
            for end in [line[0], line[line.len() - 1]] {
                ends += 1;
                let near = |l: &[P2]| l.windows(2).any(|w| segment_distance(end, w[0], w[1]) < NEAR_PT);
                if cut_lines.iter().any(|c| near(c)) || mine.iter().any(|o| !std::ptr::eq(*o, *line) && near(o)) {
                    on_cut += 1;
                }
            }
        }
        if frame.is_some() && ends > 0 && on_cut as f32 / ends as f32 >= 0.6 {
            kinds[i] = Some(LineKind::Crease);
        }
    }
    // 3. 色: 赤やマゼンタは切り、緑、青、シアンは折り。それでも分からなければ使わない。
    looks
        .iter()
        .zip(kinds)
        .map(|(look, kind)| {
            kind.unwrap_or_else(|| {
                let [r, g, b] = look.rgb;
                if r > 0.6 && g < 0.4 {
                    LineKind::Cut
                } else if (g > 0.5 || b > 0.5) && r < 0.4 {
                    LineKind::Crease
                } else {
                    LineKind::Ignore
                }
            })
        })
        .collect()
}

// ---- 色 ----

/// 色の、だいたいの sRGB。
fn srgb(color: &Color) -> [f32; 3] {
    match *color {
        Color::Rgb { r, g, b } => [r, g, b],
        Color::Cmyk { c, m, y, k } => [(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)],
        Color::Gray { k } => [1.0 - k; 3],
        Color::Lab { l, .. } => [l / 100.0; 3],
    }
}

/// 色を言葉に（CMYK は % の値）。
fn describe(color: &Color) -> String {
    let pct = |v: f32| (v * 100.0).round() as i32;
    match *color {
        Color::Rgb { r, g, b } => format!("RGB {} {} {}", (r * 255.0).round() as i32, (g * 255.0).round() as i32, (b * 255.0).round() as i32),
        Color::Cmyk { c, m, y, k } => format!("C{} M{} Y{} K{}", pct(c), pct(m), pct(y), pct(k)),
        Color::Gray { k } => format!("K{}", pct(k)),
        Color::Lab { l, a, b } => format!("Lab {} {} {}", l.round(), a.round(), b.round()),
    }
}

/// 読み込みの欄の、まとまりの印の色（AutoCAD の色の番号）。線の色に近いものを選ぶ。
fn aci(kind: LineKind, rgb: [f32; 3]) -> i32 {
    let table = [(1, [1.0, 0.0, 0.0]), (2, [1.0, 1.0, 0.0]), (3, [0.0, 1.0, 0.0]), (4, [0.0, 1.0, 1.0]), (5, [0.0, 0.0, 1.0]), (6, [1.0, 0.0, 1.0]), (8, [0.5, 0.5, 0.5]), (7, [0.0, 0.0, 0.0])];
    let near = table.iter().min_by(|a, b| d3(a.1, rgb).total_cmp(&d3(b.1, rgb))).map_or(7, |t| t.0);
    // 黒や灰色は、種類の色にする（読み込みの欄で見分けやすく）。
    if matches!(near, 7 | 8) {
        return match kind {
            LineKind::Cut => 1,
            LineKind::Crease => 3,
            LineKind::Perforation => 5,
            LineKind::Ignore => 8,
        };
    }
    near
}

fn d3(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// DXF にして読み直した図面の、まとまりごとの種類（名前で版下のまとまりに合わせる。合わなければ、名前と色から当てたもの）。
pub(super) fn kinds_for(print: &PrintDieline, drawing: &Drawing) -> Vec<LineKind> {
    drawing
        .groups
        .iter()
        .map(|g| print.drawing.groups.iter().find(|p| dxf_name(&p.name) == g.name).map_or(g.guess, |p| p.guess))
        .collect()
}

// ---- 絵柄 ----

/// 版下の絵柄を、型の線を消して、展開図の範囲の SVG にする。
/// `kind_of` は、読み込みの欄で決めたまとまりの種類（まとまりの名前から。分からなければ None）。
/// `region` は、型の線の座標（mm、上が +Y。`to_dxf` と同じ）での、描く範囲（左下と右上）。
pub(super) fn artwork_svg(bytes: &[u8], ai: bool, kind_of: &dyn Fn(&str) -> Option<LineKind>, region: (P2, P2)) -> Result<String, String> {
    let (walk, _, document) = walk_print(bytes, ai, vectorcraft_pdf::TextAs::Outlines)?;
    let (walk, kinds) = walk.classified();
    // 消すもの: 型の線（切り、折り、ミシン目）と、線の印（見当合わせの色、型の外の線）。
    let erase: std::collections::HashSet<vectorcraft_doc::NodeId> = walk
        .paths
        .iter()
        .zip(&walk.owners)
        .filter(|((g, _), _)| {
            let kind = kind_of(&dxf_name(&walk.looks[*g].name())).unwrap_or(kinds[*g]);
            kind != LineKind::Ignore || walk.marks[*g]
        })
        .map(|(_, id)| *id)
        .collect();
    let mut doc = document;
    let layers: Vec<std::sync::Arc<Node>> = doc.layers.iter().filter_map(|l| prune(l, &erase).map(std::sync::Arc::new)).collect();
    doc.layers = layers;
    let opts = vectorcraft_svg::ExportOptions { artboard: Some(0), object_ids: vectorcraft_svg::ObjectIds::Minimal, outline_text: true, ..Default::default() };
    let svg = vectorcraft_svg::export(&doc, &opts);
    // 描く範囲（pt、文書の座標。上が -Y なので、上の端は -上の値）。
    let (lo, hi) = region;
    let view = [lo[0] / PT_MM, -hi[1] / PT_MM, (hi[0] - lo[0]) / PT_MM, (hi[1] - lo[1]) / PT_MM];
    Ok(reframe(&svg, view, [hi[0] - lo[0], hi[1] - lo[1]]))
}

/// オブジェクトの写しから、`erase` のものを除く（入れ物の中も）。
fn prune(node: &Node, erase: &std::collections::HashSet<vectorcraft_doc::NodeId>) -> Option<Node> {
    if erase.contains(&node.id) {
        return None;
    }
    let mut out = node.clone();
    let keep = |children: &Vec<std::sync::Arc<Node>>| children.iter().filter_map(|c| prune(c, erase).map(std::sync::Arc::new)).collect::<Vec<_>>();
    match &mut out.kind {
        NodeKind::Layer { children, .. } | NodeKind::Group { children, .. } => *children = keep(children),
        _ => {}
    }
    Some(out)
}

/// SVG のいちばん外の要素の、見る範囲（viewBox、pt）と大きさ（mm）を替える。
fn reframe(svg: &str, view: [f32; 4], size_mm: [f32; 2]) -> String {
    let Some(start) = svg.find("<svg") else { return svg.to_owned() };
    let Some(end) = svg[start..].find('>').map(|e| start + e) else { return svg.to_owned() };
    let mut tag = svg[start..end].to_owned();
    for attr in ["viewBox", "width", "height", "preserveAspectRatio"] {
        if let Some(i) = tag.find(&format!(" {attr}=\"")) {
            let rest = &tag[i + attr.len() + 3..];
            if let Some(j) = rest.find('"') {
                tag.replace_range(i..i + attr.len() + 4 + j, "");
            }
        }
    }
    tag.push_str(&format!(" viewBox=\"{:.3} {:.3} {:.3} {:.3}\" width=\"{:.3}mm\" height=\"{:.3}mm\" preserveAspectRatio=\"none\"", view[0], view[1], view[2], view[3], size_mm[0], size_mm[1]));
    format!("{}{}{}", &svg[..start], tag, &svg[end..])
}

// ---- DXF に書く ----

/// まとまりをレイヤーにした DXF（mm、ASCII）。今の DXF の読み込みで、同じまとまりに読める。
pub(super) fn to_dxf(drawing: &Drawing) -> Vec<u8> {
    let mut s = String::new();
    let mut pair = |code: i32, value: &str| {
        s.push_str(&format!("{code}\n{value}\n"));
    };
    pair(0, "SECTION");
    pair(2, "HEADER");
    pair(9, "$INSUNITS");
    pair(70, "4");
    pair(0, "ENDSEC");
    pair(0, "SECTION");
    pair(2, "ENTITIES");
    for (g, group) in drawing.groups.iter().enumerate() {
        let layer = dxf_name(&group.name);
        for path in drawing.paths.iter().filter(|p| p.group == g) {
            pair(0, "LWPOLYLINE");
            pair(8, &layer);
            pair(62, &group.color.to_string());
            pair(90, &path.points.len().to_string());
            pair(70, "0");
            for p in &path.points {
                pair(10, &format!("{:.4}", p[0]));
                pair(20, &format!("{:.4}", p[1]));
            }
        }
    }
    pair(0, "ENDSEC");
    pair(0, "EOF");
    s.into_bytes()
}

/// DXF のレイヤー名に使えない文字を置き換える。
fn dxf_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if "<>/\\\":;?*|=`".contains(c) || c.is_control() { '_' } else { c }).collect();
    let cleaned = cleaned.split('_').filter(|p| !p.trim().is_empty()).map(str::trim).collect::<Vec<_>>().join(" _ ");
    if cleaned.is_empty() { "0".to_owned() } else { cleaned }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pacxio(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spikes/dielines/pacxio").join(name);
        std::fs::read(path).unwrap()
    }

    fn print(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spikes/dielines/print").join(name);
        std::fs::read(path).unwrap()
    }

    /// まとまりの名前と種類（名前に `word` を含むもの）。
    fn kind_of(read: &PrintDieline, word: &str) -> Vec<LineKind> {
        read.drawing.groups.iter().filter(|g| g.name.contains(word)).map(|g| g.guess).collect()
    }

    /// 型の線（切り・折り）だけを DXF にして、今の読み込みで型にできるか。
    fn builds(read: &PrintDieline) -> usize {
        let dxf = to_dxf(&read.drawing);
        let drawing = pakenoba_core::dieline::read_dxf(&dxf).unwrap();
        let mut settings = pakenoba_core::template::ImportSettings::guess(&drawing);
        settings.kinds = kinds_for(read, &drawing);
        let (tpl, _) = pakenoba_core::template::Template::imported(&drawing, &settings, 0.4).unwrap();
        tpl.panels.len()
    }

    #[test]
    fn 特色の名前で_切り線と折り線を見分ける() {
        // 実際の抜き型の PDF（特色 Dieline_Cut と Dieline_Crease）。
        let read = read_print(&pacxio("0215_dieline.pdf"), false).unwrap();
        let names: Vec<(&str, LineKind)> = read.drawing.groups.iter().map(|g| (g.name.as_str(), g.guess)).collect();
        assert_eq!(kind_of(&read, "Cut"), vec![LineKind::Cut], "{names:?}");
        assert_eq!(kind_of(&read, "Crease"), vec![LineKind::Crease], "{names:?}");
        // 版下の形（絵柄、トンボ、文字あり）。特色 CutContour と Crease、トンボは All。
        let read = read_print(&print("0215_spot.pdf"), false).unwrap();
        let names: Vec<(&str, LineKind)> = read.drawing.groups.iter().map(|g| (g.name.as_str(), g.guess)).collect();
        assert_eq!(kind_of(&read, "CutContour"), vec![LineKind::Cut], "{names:?}");
        assert_eq!(kind_of(&read, "Crease"), vec![LineKind::Crease], "{names:?}");
        assert_eq!(kind_of(&read, "Registration"), vec![LineKind::Ignore], "{names:?}");
        // レイヤーのない PDF の「Page 1」は、名前に出さない。
        assert!(read.drawing.groups.iter().all(|g| !g.name.contains("Page")), "{names:?}");
        assert!(read.art >= 3, "絵柄の塗りと文字 {}", read.art);
        assert!(builds(&read) >= 6);
    }

    #[test]
    fn レイヤーの名前で見分け_絵柄の線は使わない() {
        let read = read_print(&print("0215_layers.pdf"), false).unwrap();
        let names: Vec<(&str, LineKind)> = read.drawing.groups.iter().map(|g| (g.name.as_str(), g.guess)).collect();
        assert_eq!(kind_of(&read, "カット線"), vec![LineKind::Cut], "{names:?}");
        assert_eq!(kind_of(&read, "スジ"), vec![LineKind::Crease], "{names:?}");
        assert_eq!(kind_of(&read, "トンボ"), vec![LineKind::Ignore], "{names:?}");
        assert!(kind_of(&read, "デザイン").iter().all(|&k| k == LineKind::Ignore), "{names:?}");
        assert!(builds(&read) >= 6);
        let read = read_print(&print("0427_layers.pdf"), false).unwrap();
        assert!(builds(&read) >= 6);
    }

    #[test]
    fn 名前がなくても_形と破線で見分ける() {
        // 線はすべて黒。切りは実線、折りは破線。トンボと飾りの線も黒の実線。
        let read = read_print(&print("0215_dash.pdf"), false).unwrap();
        let names: Vec<(&str, LineKind, usize)> = read.drawing.groups.iter().map(|g| (g.name.as_str(), g.guess, g.count)).collect();
        let dashed: Vec<LineKind> = read.drawing.groups.iter().filter(|g| g.name.contains(t!("dashed"))).map(|g| g.guess).collect();
        assert_eq!(dashed, vec![LineKind::Crease], "{names:?}");
        // 黒の実線は切り線。トンボは「型の外の線」へ分かれる。
        let cut: Vec<&Group> = read.drawing.groups.iter().filter(|g| g.guess == LineKind::Cut && !g.name.contains(t!("separate shapes inside"))).collect();
        assert_eq!(cut.len(), 1, "{names:?}");
        // 外形とつながっていない内側の形（ここでは絵柄の飾りの四角）は、別のまとまりになる。
        let apart: Vec<usize> = read.drawing.groups.iter().filter(|g| g.name.contains(t!("separate shapes inside"))).map(|g| g.count).collect();
        assert_eq!(apart, vec![1], "{names:?}");
        let outside: Vec<&Group> = read.drawing.groups.iter().filter(|g| g.name.contains(t!("outside the dieline"))).collect();
        assert!(outside.iter().all(|g| g.guess == LineKind::Ignore) && outside.iter().map(|g| g.count).sum::<usize>() >= 8, "{names:?}");
        assert!(builds(&read) >= 6);
    }

    #[test]
    fn 同じ型の_dxf_と同じ向きと大きさで読む() {
        // 折り線の端の位置（左下からの mm、0.5 mm 単位）を、DXF と PDF で比べる（裏返しや上下逆がないこと）。
        fn ends(d: &Drawing, crease: &dyn Fn(&Group) -> bool, unit: f32) -> Vec<(i32, i32)> {
            let (lo, _) = d.bounds();
            let mut out: Vec<(i32, i32)> = d.paths.iter().filter(|p| crease(&d.groups[p.group])).flat_map(|p| [p.points[0], *p.points.last().unwrap()]).map(|q| (((q[0] - lo[0]) * unit * 2.0).round() as i32, ((q[1] - lo[1]) * unit * 2.0).round() as i32)).collect();
            out.sort();
            out.dedup();
            out
        }
        let dxf = pakenoba_core::dieline::read_dxf(&pacxio("0215_dieline.dxf")).unwrap();
        let pdf = read_print(&pacxio("0215_dieline.pdf"), false).unwrap();
        let a = ends(&dxf, &|g| g.name == "CREASE", dxf.guess_unit_mm());
        let b = ends(&pdf.drawing, &|g| g.guess == LineKind::Crease, 1.0);
        assert!(!a.is_empty());
        let close = a.iter().filter(|p| b.iter().any(|q| (p.0 - q.0).abs() <= 1 && (p.1 - q.1).abs() <= 1)).count();
        assert!(close * 10 >= a.len() * 9, "{a:?}\n{b:?}");
    }

    #[test]
    fn 絵柄は_型の線を消して_同じ向きで描く() {
        let bytes = print("0215_spot.pdf");
        let read = read_print(&bytes, false).unwrap();
        let region = read.drawing.bounds();
        let svg = artwork_svg(&bytes, false, &|_| None, region).unwrap();
        let (w, h, rgba) = crate::vector::decode_svg_long(svg.as_bytes(), 1200.0).unwrap();
        let size = [region.1[0] - region.0[0], region.1[1] - region.0[1]];
        assert!(((w as f32 / h as f32) - size[0] / size[1]).abs() < 0.02, "{w}x{h} {size:?}");
        let px = |x: f32, y: f32| {
            // 型の座標（mm、上が +Y）から、絵の画素へ。
            let (u, v) = ((x - region.0[0]) / size[0], (region.1[1] - y) / size[1]);
            let i = ((v * h as f32) as usize).min(h - 1) * w + ((u * w as f32) as usize).min(w - 1);
            [rgba[i * 4], rgba[i * 4 + 1], rgba[i * 4 + 2], rgba[i * 4 + 3]]
        };
        // 真ん中は、絵柄のオレンジの四角。
        let c = px((region.0[0] + region.1[0]) / 2.0, (region.0[1] + region.1[1]) / 2.0);
        assert!(c[0] > 200 && c[1] < 120 && c[3] > 200, "{c:?}");
        // 文字（黒）は、真ん中の上にある（上下が逆なら下に出る）。
        let dark = |y0: f32, y1: f32| {
            let mut n = 0;
            for k in 0..200 {
                for j in 0..20 {
                    let x = (region.0[0] + region.1[0]) / 2.0 - 12.0 + 30.0 * k as f32 / 200.0;
                    let y = y0 + (y1 - y0) * j as f32 / 20.0;
                    let p = px(x, y);
                    if p[3] > 200 && p[0] < 60 && p[1] < 60 && p[2] < 60 {
                        n += 1;
                    }
                }
            }
            n
        };
        let mid = (region.0[1] + region.1[1]) / 2.0;
        let (above, below) = (dark(mid + 13.0, mid + 20.0), dark(mid - 20.0, mid - 13.0));
        assert!(above > 20 && below == 0, "above {above} below {below}");
        // 折り線の上（絵柄の塗りの中）は、折り線の色（緑）ではなく、絵柄の色。
        let crease = read.drawing.groups.iter().position(|g| g.guess == LineKind::Crease).unwrap();
        let path = read.drawing.paths.iter().filter(|p| p.group == crease).max_by(|a, b| dist(a.points[0], *a.points.last().unwrap()).total_cmp(&dist(b.points[0], *b.points.last().unwrap()))).unwrap();
        let m = [(path.points[0][0] + path.points.last().unwrap()[0]) / 2.0, (path.points[0][1] + path.points.last().unwrap()[1]) / 2.0];
        let p = px(m[0], m[1]);
        assert!(!(p[1] > 150 && p[0] < 100), "折り線が残っている {p:?}");
    }

    #[test]
    fn 言葉から当てる() {
        assert_eq!(kind_from_words("CutContour"), Some(LineKind::Cut));
        assert_eq!(kind_from_words("Dieline_Crease"), Some(LineKind::Crease));
        assert_eq!(kind_from_words("All"), Some(LineKind::Ignore));
        assert_eq!(kind_from_words("Small"), None);
        assert_eq!(kind_from_words("トンボ"), Some(LineKind::Ignore));
        assert_eq!(kind_from_words("ミシン目"), Some(LineKind::Perforation));
        assert_eq!(kind_from_words("抜き"), Some(LineKind::Cut));
        assert_eq!(kind_from_words("塗り足し"), Some(LineKind::Ignore));
    }

    #[test]
    fn dxf_のレイヤー名に使えない文字を置き換える() {
        assert_eq!(dxf_name("カット / CutContour"), "カット _ CutContour");
        assert_eq!(dxf_name(""), "0");
    }
}
