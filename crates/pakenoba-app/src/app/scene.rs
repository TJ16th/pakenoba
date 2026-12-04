//! 書き出す絵と動画の場面: 店の棚に同じ箱を並べる、テーブルの上に置く。いっしょに置く 3D の物は `objects` で。
//!
//! 箱の形（三角形）をそのまま写して横と奥に並べ、その下に棚板、奥に背板、上に次の段の棚板、手前に値札の帯を置く。
//! テーブルは、箱を 1 つ天板に載せ、奥に壁を立てる。
//! 場面は、箱と同じ描き方（同じ照明と景色の映り込み）で描く。三角形の種類（`Vertex::kind`）を 10 + 材質の番号にして、
//! 色と模様は描く側（シェーダー）で決める。UV の x には影の濃さ（1 で影なし）、y には木目の向き（1 で奥行きの軸）を入れる。
//! 場面の手前は、箱の正面が向いている横の軸（いちばん近いもの）にする。正面が分からなければ、視点の向きから決める。

use pakenoba_core::scene::{Backdrop, Material, Shelf, Table};
use pakenoba_core::template::Vertex;

/// 材質の、三角形の種類。
pub(super) fn kind_of(m: Material) -> f32 {
    10.0 + m.id() as f32
}

/// 箱どうしのすき間（mm）。
const GAP: f32 = 4.0;
/// 棚板の厚さ、背板の厚さ、値札の帯の高さ（mm）。
const BOARD: f32 = 18.0;
const BACK: f32 = 8.0;
const RAIL: f32 = 32.0;
/// 箱の上から、次の段の棚板までのあき（mm）。
const HEADROOM: f32 = 45.0;
/// 影のぼかしの幅（mm）と、いちばん濃い所の暗さ。
const SHADOW_SOFT: f32 = 14.0;
const SHADOW_DARK: f32 = 0.55;

/// 視点の左右の向き `yaw` から、棚の手前の向きと横の向き（見ている側を手前に）。
#[cfg(test)]
fn axes(yaw: f32) -> ([f32; 3], [f32; 3]) {
    let (s, c) = yaw.sin_cos();
    axes_toward(s, c)
}

/// 箱の正面（展開図の `outline` の面）が外へ向いている向き。外側の三角形のうち、UV の真ん中がその面の中にあるものの、
/// 面積で重みを付けた向きの平均。`uv_of` は、展開図の点を UV に直すもの。
pub(super) fn facing(mesh: &[Vertex], outline: &[[f32; 2]], uv_of: impl Fn([f32; 2]) -> [f32; 2]) -> Option<[f32; 3]> {
    let shape: Vec<[f32; 2]> = outline.iter().map(|&p| uv_of(p)).collect();
    let mut sum = [0.0f32; 3];
    for tri in mesh.chunks_exact(3) {
        if tri[0].kind != 0.0 {
            continue;
        }
        let c = [(tri[0].uv[0] + tri[1].uv[0] + tri[2].uv[0]) / 3.0, (tri[0].uv[1] + tri[1].uv[1] + tri[2].uv[1]) / 3.0];
        if !pakenoba_core::template::inside(&shape, c) {
            continue;
        }
        let (a, b, d) = (tri[0].pos, tri[1].pos, tri[2].pos);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [d[0] - a[0], d[1] - a[1], d[2] - a[2]]);
        let area = 0.5 * ((u[1] * v[2] - u[2] * v[1]).powi(2) + (u[2] * v[0] - u[0] * v[2]).powi(2) + (u[0] * v[1] - u[1] * v[0]).powi(2)).sqrt();
        for (total, n) in sum.iter_mut().zip(tri[0].normal) {
            *total += n * area;
        }
    }
    (sum[0].abs() + sum[2].abs() > 1e-6).then_some(sum)
}

/// 三角形の頂点の、外接する箱（いちばん小さい点と大きい点）。
fn bounds(mesh: &[Vertex]) -> ([f32; 3], [f32; 3]) {
    mesh.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), v| {
        (std::array::from_fn(|k| lo[k].min(v.pos[k])), std::array::from_fn(|k| hi[k].max(v.pos[k])))
    })
}

/// 手前にしたい向き（横の成分 `x` と `z`）から、棚の手前の向き（いちばん近い横の軸）と、横の向き。
fn axes_toward(x: f32, z: f32) -> ([f32; 3], [f32; 3]) {
    let front = if x.abs() > z.abs() { [x.signum(), 0.0, 0.0] } else { [0.0, 0.0, z.signum()] };
    // 横は、上と手前に直角（手前を向いて右）。
    let side = [front[2], 0.0, -front[0]];
    (front, side)
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// 点 `p` を、手前・横・上の量で表した場所から、元の座標に。
fn at(origin: [f32; 3], front: [f32; 3], side: [f32; 3], f: f32, s: f32, y: f32) -> [f32; 3] {
    add(add(origin, scale(front, f)), add(scale(side, s), [0.0, y, 0.0]))
}

/// 四角を 2 つの三角形で足す（`shade` は 4 つの角の影の濃さ）。
fn quad(out: &mut Vec<Vertex>, p: [[f32; 3]; 4], normal: [f32; 3], paint: Paint, shade: [f32; 4]) {
    for i in [0, 1, 2, 0, 2, 3] {
        out.push(Vertex { pos: p[i], normal, uv: [shade[i], paint.along], kind: paint.kind });
    }
}

/// 三角形の種類と、木目の向き（1 で奥行きの軸）。
#[derive(Clone, Copy)]
pub(super) struct Paint {
    kind: f32,
    along: f32,
}

/// 直方体（手前・横の向きで見た、手前・横・上の範囲）を、6 つの面で足す。
fn cuboid(out: &mut Vec<Vertex>, (front, side): ([f32; 3], [f32; 3]), f: [f32; 2], s: [f32; 2], y: [f32; 2], kind: Paint) {
    let p = |a: usize, b: usize, c: usize| at([0.0; 3], front, side, f[a], s[b], y[c]);
    let up = [0.0, 1.0, 0.0];
    let one = [1.0; 4];
    quad(out, [p(1, 0, 1), p(1, 1, 1), p(0, 1, 1), p(0, 0, 1)], up, kind, one);
    quad(out, [p(0, 0, 0), p(0, 1, 0), p(1, 1, 0), p(1, 0, 0)], [0.0, -1.0, 0.0], kind, one);
    quad(out, [p(1, 0, 0), p(1, 1, 0), p(1, 1, 1), p(1, 0, 1)], front, kind, one);
    quad(out, [p(0, 1, 0), p(0, 0, 0), p(0, 0, 1), p(0, 1, 1)], scale(front, -1.0), kind, one);
    quad(out, [p(0, 1, 0), p(0, 1, 1), p(1, 1, 1), p(1, 1, 0)], side, kind, one);
    quad(out, [p(1, 0, 0), p(1, 0, 1), p(0, 0, 1), p(0, 0, 0)], scale(side, -1.0), kind, one);
}

/// 場面の向き: 手前と横の向き、真ん中の箱の足元の真ん中（物を置く場所の元）。
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub front: [f32; 3],
    pub side: [f32; 3],
    pub origin: [f32; 3],
}

impl Frame {
    /// 手前・横・上の量で表した場所を、元の座標に。
    pub(super) fn point(&self, f: f32, s: f32, y: f32) -> [f32; 3] {
        add(self.origin, at([0.0; 3], self.front, self.side, f, s, y))
    }
}

/// 閉じた箱と、手前にしたい向きから、場面の向き。
pub(super) fn frame_of(closed: &[Vertex], toward: [f32; 3]) -> Frame {
    let (lo, hi) = bounds(closed);
    let (front, side) = axes_toward(toward[0], toward[2]);
    Frame { front, side, origin: [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0] }
}

/// 影を落とすものの足元（手前・横の真ん中と、半分の奥行き・幅）。
#[derive(Clone, Copy, Debug)]
struct Foot {
    f: f32,
    s: f32,
    half_f: f32,
    half_s: f32,
    dark: f32,
}

/// 足元の近くを、やわらかく暗くする影の濃さ（1 で影なし）。
fn shade_at(feet: &[Foot], f: f32, s: f32) -> f32 {
    let mut light = 1.0;
    for foot in feet {
        let df = ((f - foot.f).abs() - foot.half_f).max(0.0);
        let ds = ((s - foot.s).abs() - foot.half_s).max(0.0);
        let d = (df * df + ds * ds).sqrt();
        light *= 1.0 - foot.dark * (-d / SHADOW_SOFT).exp();
    }
    light
}

/// 影の付く上の面を、細かい四角に分けて足す（四角は多くても 2 万ほど）。
#[allow(clippy::too_many_arguments)]
fn shaded_top(out: &mut Vec<Vertex>, axes: ([f32; 3], [f32; 3]), f_span: [f32; 2], s_span: [f32; 2], y: f32, paint: Paint, feet: &[Foot]) {
    let (front, side) = axes;
    let area = (f_span[1] - f_span[0]) * (s_span[1] - s_span[0]);
    let cell = (area / 20_000.0).sqrt().max(8.0);
    let (nf, ns) = (((f_span[1] - f_span[0]) / cell).ceil().max(1.0) as usize, ((s_span[1] - s_span[0]) / cell).ceil().max(1.0) as usize);
    let shade = |f: f32, s: f32| shade_at(feet, f, s);
    for a in 0..nf {
        for b in 0..ns {
            let fa = f_span[0] + (f_span[1] - f_span[0]) * a as f32 / nf as f32;
            let fb = f_span[0] + (f_span[1] - f_span[0]) * (a + 1) as f32 / nf as f32;
            let sa = s_span[0] + (s_span[1] - s_span[0]) * b as f32 / ns as f32;
            let sb = s_span[0] + (s_span[1] - s_span[0]) * (b + 1) as f32 / ns as f32;
            let p = |f: f32, s: f32| at([0.0; 3], front, side, f, s, y);
            quad(out, [p(fb, sa), p(fb, sb), p(fa, sb), p(fa, sa)], [0.0, 1.0, 0.0], paint, [shade(fb, sa), shade(fb, sb), shade(fa, sb), shade(fa, sa)]);
        }
    }
}

/// 組んだ場面。
#[derive(Default)]
pub(super) struct Built {
    /// 描く三角形（箱と、棚やテーブル）。
    pub all: Vec<Vertex>,
    /// 視点を合わせるための三角形（並べた箱だけ。場面がなければ空）。
    pub fit: Vec<Vertex>,
    /// 棚の上の段に並べた閉じた箱（別のバリエーションの絵で描くことがあるので、`all` には入れない）。
    pub upper: Vec<Vertex>,
}

/// 棚の上の段の棚板の上面が、下の段の棚板の上面からどれだけ上か（mm）。上の段がなければ 0。
pub(super) fn upper_lift(closed: &[Vertex], backdrop: &Backdrop) -> f32 {
    match backdrop {
        Backdrop::Shelf(shelf) if shelf.has_upper() => {
            let (lo, hi) = bounds(closed);
            hi[1] - lo[1] + HEADROOM + BOARD
        }
        _ => 0.0,
    }
}

/// 場面を組む。`main` は真ん中の手前に置く箱（開けているかもしれない）、`closed` はほかの場所に置く閉じた箱。
/// `toward` は場面の手前にしたい向き（箱の正面の向き。横の成分だけを使う）。`others` は、いっしょに置く物の外接する箱（影を落とす）。
/// 場面がなければ、箱だけ。
pub(super) fn build(main: &[Vertex], closed: &[Vertex], toward: [f32; 3], backdrop: &Backdrop, others: &[([f32; 3], [f32; 3])]) -> Built {
    match backdrop {
        Backdrop::None => Built { all: main.to_vec(), ..Built::default() },
        Backdrop::Shelf(shelf) => build_shelf(main, closed, toward, shelf, others),
        Backdrop::Table(table) => build_table(main, closed, toward, table, others),
    }
}

/// 物の外接する箱から、床（高さ `floor`）に載っているものの足元。
fn feet_of(others: &[([f32; 3], [f32; 3])], front: [f32; 3], side: [f32; 3], floor: f32) -> Vec<Foot> {
    others
        .iter()
        .filter(|(lo, _)| (lo[1] - floor).abs() < 6.0)
        .map(|&(lo, hi)| {
            let c = scale(add(lo, hi), 0.5);
            let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            Foot { f: dot(c, front), s: dot(c, side), half_f: dot(size, front.map(f32::abs)) / 2.0, half_s: dot(size, side.map(f32::abs)) / 2.0, dark: SHADOW_DARK * 0.85 }
        })
        .collect()
}

/// 箱を横 `across`、奥 `deep` に並べる（真ん中の手前が `first`、ほかは `closed`）。足元の影を `feet` に足す。
#[allow(clippy::too_many_arguments)]
fn line_up(out: &mut Vec<Vertex>, fit: &mut Vec<Vertex>, feet: &mut Vec<Foot>, first: &[Vertex], closed: &[Vertex], axes: ([f32; 3], [f32; 3]), (across, deep): (usize, usize), (width, depth, lift): (f32, f32, f32), center: [f32; 3]) {
    let (front, side) = axes;
    for j in 0..deep {
        for i in 0..across {
            let s = (i as f32 - (across - 1) as f32 / 2.0) * (width + GAP);
            let f = -(j as f32) * (depth + GAP);
            let shift = add(add(scale(front, f), scale(side, s)), [0.0, lift, 0.0]);
            let mesh = if i == across / 2 && j == 0 { first } else { closed };
            for v in mesh {
                out.push(Vertex { pos: add(v.pos, shift), ..*v });
            }
            for v in closed {
                fit.push(Vertex { pos: add(v.pos, shift), ..*v });
            }
            let c = add(center, shift);
            feet.push(Foot { f: dot(c, front), s: dot(c, side), half_f: depth / 2.0, half_s: width / 2.0, dark: SHADOW_DARK });
        }
    }
}

fn build_shelf(main: &[Vertex], closed: &[Vertex], toward: [f32; 3], shelf: &Shelf, others: &[([f32; 3], [f32; 3])]) -> Built {
    let (lo, hi) = bounds(closed);
    let (front, side) = axes_toward(toward[0], toward[2]);
    let axes = (front, side);
    let along = if side[2].abs() > 0.5 { 1.0 } else { 0.0 };
    let paint = |m: Material| Paint { kind: kind_of(m), along };
    // 閉じた箱の、手前・横の大きさと、真ん中。
    let center = scale(add(lo, hi), 0.5);
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let depth = dot(size, front.map(f32::abs));
    let width = dot(size, side.map(f32::abs));
    let height = size[1];
    let (across, deep) = (shelf.across.clamp(1, 9), shelf.deep.clamp(1, 4));
    let (upper_across, upper_deep) = (shelf.upper_across.min(9), shelf.upper_deep.clamp(1, 4));
    let mut built = Built { all: Vec::with_capacity(main.len() + closed.len() * (across * deep) + 260_000), ..Built::default() };
    // 下の段（箱の足元の高さは、閉じた箱の底）。
    let floor = lo[1];
    let mut feet = Vec::new();
    line_up(&mut built.all, &mut built.fit, &mut feet, main, closed, axes, (across, deep), (width, depth, 0.0), center);
    feet.extend(feet_of(others, front, side, floor));
    // 上の段。
    let lift = height + HEADROOM + BOARD;
    let mut upper_feet = Vec::new();
    if upper_across > 0 {
        line_up(&mut built.upper, &mut built.fit, &mut upper_feet, closed, closed, axes, (upper_across, upper_deep), (width, depth, lift), center);
    }
    if shelf.has_upper() {
        upper_feet.extend(feet_of(others, front, side, floor + lift));
    }
    // 棚の広さ（手前・横の範囲。真ん中の箱の中心から測る）。
    let f0 = dot(center, front);
    let s0 = dot(center, side);
    let margin = width * 0.75 + 30.0;
    let wide = across.max(upper_across) as f32 * (width + GAP) / 2.0;
    let mut s_span = [s0 - wide - margin, s0 + wide + margin];
    let mut f_span = [f0 - (deep.max(if upper_across > 0 { upper_deep } else { 1 }) as f32 - 0.5) * (depth + GAP) - 30.0, f0 + depth / 2.0 + 25.0];
    // 棚に置いた物も、棚板に載るように広げる（上の段も同じ広さ）。
    for foot in feet.iter().chain(&upper_feet) {
        f_span[1] = f_span[1].max(foot.f + foot.half_f + 15.0);
        s_span[0] = s_span[0].min(foot.s - foot.half_s - 30.0);
        s_span[1] = s_span[1].max(foot.s + foot.half_s + 30.0);
    }
    let all = &mut built.all;
    // 棚板（上の面は、影のために細かく分ける）。
    cuboid(all, axes, f_span, s_span, [floor - BOARD, floor - 0.6], paint(shelf.board));
    shaded_top(all, axes, f_span, s_span, floor - 0.5, paint(shelf.board), &feet);
    // 手前の値札の帯（棚板の前に付く）。
    if let Some(rail) = shelf.rail {
        cuboid(all, axes, [f_span[1], f_span[1] + 3.0], s_span, [floor - BOARD - 6.0, floor - BOARD - 6.0 + RAIL], paint(rail));
    }
    // 背板（棚板の奥から、上の段の上まで。上の段に箱を並べるなら、その箱の上まで）。
    let top = floor + height + HEADROOM;
    let back_top = if upper_across > 0 { top + BOARD + height + 60.0 } else { top + BOARD + 40.0 };
    cuboid(all, axes, [f_span[0] - BACK, f_span[0]], s_span, [floor - BOARD - 60.0, back_top], Paint { kind: kind_of(shelf.back), along: 0.0 });
    // 上の段の棚板。物や箱を載せるときは、上の面にも影を付け、帯も付ける。
    if shelf.has_upper() {
        cuboid(all, axes, f_span, s_span, [top, top + BOARD - 0.6], paint(shelf.board));
        if upper_feet.is_empty() {
            quad(all, [at([0.0; 3], front, side, f_span[1], s_span[0], top + BOARD), at([0.0; 3], front, side, f_span[1], s_span[1], top + BOARD), at([0.0; 3], front, side, f_span[0], s_span[1], top + BOARD), at([0.0; 3], front, side, f_span[0], s_span[0], top + BOARD)], [0.0, 1.0, 0.0], paint(shelf.board), [1.0; 4]);
        } else {
            shaded_top(all, axes, f_span, s_span, top + BOARD - 0.5, paint(shelf.board), &upper_feet);
            if let Some(rail) = shelf.rail {
                cuboid(all, axes, [f_span[1], f_span[1] + 3.0], s_span, [top - 6.0, top - 6.0 + RAIL], paint(rail));
            }
        }
    }
    built
}

/// テーブルの天板の厚さと、箱の奥の壁までのあき（mm）。
const TABLE_TOP: f32 = 32.0;
const WALL_GAP: f32 = 220.0;

fn build_table(main: &[Vertex], closed: &[Vertex], toward: [f32; 3], table: &Table, others: &[([f32; 3], [f32; 3])]) -> Built {
    let (lo, hi) = bounds(closed);
    let (front, side) = axes_toward(toward[0], toward[2]);
    let along = if side[2].abs() > 0.5 { 1.0 } else { 0.0 };
    let center = scale(add(lo, hi), 0.5);
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let depth = dot(size, front.map(f32::abs));
    let width = dot(size, side.map(f32::abs));
    let floor = lo[1];
    let mut all = Vec::with_capacity(main.len() + 130_000);
    all.extend_from_slice(main);
    let fit = closed.to_vec();
    let (f0, s0) = (dot(center, front), dot(center, side));
    let mut feet = vec![Foot { f: f0, s: s0, half_f: depth / 2.0, half_s: width / 2.0, dark: SHADOW_DARK }];
    feet.extend(feet_of(others, front, side, floor));
    // 天板の広さ: 置いた物もすべて載るように、箱と物の範囲から広げる。
    let (mut f_lo, mut f_hi, mut s_lo, mut s_hi) = (f0 - depth / 2.0, f0 + depth / 2.0, s0 - width / 2.0, s0 + width / 2.0);
    for foot in &feet {
        f_lo = f_lo.min(foot.f - foot.half_f);
        f_hi = f_hi.max(foot.f + foot.half_f);
        s_lo = s_lo.min(foot.s - foot.half_s);
        s_hi = s_hi.max(foot.s + foot.half_s);
    }
    let reach = (width.max(depth) * 2.5).max(420.0);
    let back = f_lo - WALL_GAP.max(depth * 0.8);
    let f_span = [back, f_hi + (depth * 1.6).max(160.0)];
    let s_span = [s_lo - reach, s_hi + reach];
    let axes = (front, side);
    let top = Paint { kind: kind_of(table.top), along };
    cuboid(&mut all, axes, f_span, s_span, [floor - TABLE_TOP, floor - 0.6], top);
    shaded_top(&mut all, axes, f_span, s_span, floor - 0.5, top, &feet);
    if let Some(wall) = table.wall {
        // 壁は、斜めから見ても端が見えないよう、広く高く。
        let rise = (size[1] * 6.0).max(1500.0);
        let wide = (s_span[1] - s_span[0]) * 1.5 + 1500.0;
        cuboid(&mut all, axes, [back - 12.0, back], [s_span[0] - wide, s_span[1] + wide], [floor - TABLE_TOP - 600.0, floor + rise], Paint { kind: kind_of(wall), along: 0.0 });
    }
    Built { all, fit, upper: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_box() -> Vec<Vertex> {
        // 幅 60、高さ 100、奥行き 40 の直方体（外側の面として）。
        let mut out = Vec::new();
        cuboid(&mut out, ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), [-20.0, 20.0], [-30.0, 30.0], [0.0, 100.0], Paint { kind: 0.0, along: 0.0 });
        out
    }

    fn on_shelf(across: usize, deep: usize) -> Backdrop {
        Backdrop::Shelf(Shelf { across, deep, ..Shelf::default() })
    }

    #[test]
    fn 棚には箱を横と奥に並べ_真ん中の手前は元の箱() {
        let main = unit_box();
        let Built { all, fit, .. } = build(&main, &main, [0.0, 0.0, 1.0], &on_shelf(3, 2), &[]);
        let boxes: Vec<&Vertex> = all.iter().filter(|v| v.kind < 2.5).collect();
        assert_eq!(boxes.len(), main.len() * 6);
        assert_eq!(fit.len(), main.len() * 6);
        // 真ん中の手前の箱は、動かさない。
        assert_eq!(boxes[main.len()].pos, main[0].pos);
        // 棚板、背板、帯が、決めた材質で描かれる。
        let shelf = Shelf::default();
        for m in [shelf.board, shelf.back, shelf.rail.unwrap()] {
            assert!(all.iter().any(|v| v.kind == kind_of(m)), "{m:?}");
        }
        let board = kind_of(shelf.board);
        // 棚板の上面は、箱の底の高さのすぐ下。
        let top = all.iter().filter(|v| v.kind == board && v.normal[1] > 0.5).map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!(top > 100.0, "上の段の棚板もある");
        let lower = all.iter().filter(|v| v.kind == board && v.normal[1] > 0.5 && v.pos[1] < 1.0).map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!((-1.0..0.0).contains(&lower), "{lower}");
    }

    #[test]
    fn 棚の帯と上の段は_外せる() {
        let main = unit_box();
        let plain = Backdrop::Shelf(Shelf { board: Material::Oak, rail: None, upper: false, ..Shelf::default() });
        let Built { all, .. } = build(&main, &main, [0.0, 0.0, 1.0], &plain, &[]);
        assert!(!all.iter().any(|v| v.kind == kind_of(Material::Black)));
        let oak = kind_of(Material::Oak);
        let top = all.iter().filter(|v| v.kind == oak && v.normal[1] > 0.5).map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!(top < 1.0, "上の段がない {top}");
        // 木目は横の軸に沿う（手前が +Z なら、横は X）。
        assert!(all.iter().filter(|v| v.kind == oak).all(|v| v.uv[1] == 0.0));
        let Built { all: side, .. } = build(&main, &main, [1.0, 0.0, 0.0], &plain, &[]);
        assert!(side.iter().filter(|v| v.kind == oak).all(|v| v.uv[1] == 1.0));
    }

    #[test]
    fn 箱の足元の近くは影で暗く_離れると明るい() {
        let main = unit_box();
        let Built { all, .. } = build(&main, &main, [0.0, 0.0, 1.0], &on_shelf(1, 1), &[]);
        let board = kind_of(Shelf::default().board);
        let top: Vec<&Vertex> = all.iter().filter(|v| v.kind == board && v.uv[0] < 1.0 && v.normal[1] > 0.5).collect();
        let near = top.iter().filter(|v| v.pos[0].abs() < 35.0 && v.pos[2].abs() < 25.0).map(|v| v.uv[0]).fold(1.0, f32::min);
        let far = top.iter().filter(|v| v.pos[0].abs() > 80.0).map(|v| v.uv[0]).fold(0.0, f32::max);
        assert!(near < 0.6 && far > 0.95, "near {near} far {far}");
    }

    #[test]
    fn テーブルには箱を_1_つ載せ_置いた物にも影が付く() {
        let main = unit_box();
        let table = Backdrop::Table(Table::default());
        // 箱の手前（+Z）150 mm に、幅 40 の物。
        let thing = ([-20.0, 0.0, 130.0], [20.0, 30.0, 170.0]);
        let Built { all, fit, .. } = build(&main, &main, [0.0, 0.0, 1.0], &table, &[thing]);
        assert_eq!(all.iter().filter(|v| v.kind < 2.5).count(), main.len());
        assert_eq!(fit.len(), main.len());
        let t = Table::default();
        let top: Vec<&Vertex> = all.iter().filter(|v| v.kind == kind_of(t.top) && v.normal[1] > 0.5).collect();
        // 天板は、置いた物より手前まである。
        assert!(top.iter().any(|v| v.pos[2] > 200.0));
        let under = top.iter().filter(|v| v.pos[0].abs() < 20.0 && (135.0..165.0).contains(&v.pos[2])).map(|v| v.uv[0]).fold(1.0, f32::min);
        assert!(under < 0.7, "物の下は暗い {under}");
        // 奥に壁が立つ。
        let wall: Vec<&Vertex> = all.iter().filter(|v| v.kind == kind_of(t.wall.unwrap())).collect();
        assert!(wall.iter().all(|v| v.pos[2] < -200.0));
        assert!(wall.iter().any(|v| v.pos[1] > 500.0));
        // 場面なしなら、箱だけ。
        let Built { all: alone, fit: none, .. } = build(&main, &main, [0.0, 0.0, 1.0], &Backdrop::None, &[thing]);
        assert_eq!(alone.len(), main.len());
        assert!(none.is_empty());
    }

    #[test]
    fn 上の段にも箱を並べ_置いた物には影が付く() {
        let main = unit_box();
        let shelf = Shelf { across: 3, deep: 1, upper: false, upper_across: 2, upper_deep: 2, ..Shelf::default() };
        let backdrop = Backdrop::Shelf(shelf);
        let lift = upper_lift(&main, &backdrop);
        assert_eq!(lift, 100.0 + HEADROOM + BOARD);
        // 上の段に置いた物（底が上の段の棚板の上）。
        let thing = ([-10.0, lift, 30.0], [10.0, lift + 20.0, 50.0]);
        let built = build(&main, &main, [0.0, 0.0, 1.0], &backdrop, &[thing]);
        // 上の段の箱は、別に返す（横 2、奥 2）。下の段は横 3。
        assert_eq!(built.upper.len(), main.len() * 4);
        assert_eq!(built.fit.len(), main.len() * 7);
        assert!(built.upper.iter().all(|v| v.pos[1] >= lift - 1e-3));
        // 上の段の棚板が描かれ（上の段だけを決めても）、物の下は暗い。
        let board = kind_of(shelf.board);
        let upper_top: Vec<&Vertex> = built.all.iter().filter(|v| v.kind == board && v.normal[1] > 0.5 && (v.pos[1] - lift).abs() < 1.0).collect();
        assert!(!upper_top.is_empty());
        let under = upper_top.iter().filter(|v| v.pos[0].abs() < 10.0 && (32.0..48.0).contains(&v.pos[2])).map(|v| v.uv[0]).fold(1.0, f32::min);
        assert!(under < 0.7, "{under}");
        // 上の段を使わなければ、持ち上げない。
        assert_eq!(upper_lift(&main, &Backdrop::Shelf(Shelf { upper: false, ..Shelf::default() })), 0.0);
    }

    #[test]
    fn 場面の元は_箱の足元の真ん中() {
        let main = unit_box();
        let frame = frame_of(&main, [1.0, 0.0, 0.2]);
        assert_eq!(frame.origin, [0.0, 0.0, 0.0]);
        assert_eq!(frame.front, [1.0, 0.0, 0.0]);
        // 手前に 10、横に 5、上に 2。
        assert_eq!(frame.point(10.0, 5.0, 2.0), [10.0, 2.0, -5.0]);
    }

    #[test]
    fn 正面の向きは_その面の外側の三角形から() {
        // 手前（+Z）の面だけ UV を面の中に置く。
        let mut mesh = unit_box();
        for v in &mut mesh {
            v.uv = if v.normal[2] > 0.5 { [0.5, 0.5] } else { [2.0, 2.0] };
        }
        let outline = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let n = facing(&mesh, &outline, |p| p).unwrap();
        assert!(n[2] > 0.0 && n[0].abs() < 1e-3);
        assert_eq!(axes_toward(n[0], n[2]).0, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn 棚の手前は_視点の向きにそろう() {
        assert_eq!(axes(0.0).0, [0.0, 0.0, 1.0]);
        assert_eq!(axes(std::f32::consts::FRAC_PI_2).0, [1.0, 0.0, 0.0]);
        assert_eq!(axes(std::f32::consts::PI).0[2], -1.0);
        // 斜め 30 度なら、近いほう（手前は +Z のまま）。
        assert_eq!(axes(0.5).0, [0.0, 0.0, 1.0]);
    }
}
