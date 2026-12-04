//! 書き出す絵と動画の場面: 店の棚に、同じ箱を並べる。
//!
//! 箱の形（三角形）をそのまま写して横と奥に並べ、その下に棚板、奥に背板、上に次の段の棚板、手前に値札の帯を置く。
//! 棚は、箱と同じ描き方（同じ照明と景色の映り込み）で描く。三角形の種類（`Vertex::kind`）を 3 から上にして、
//! 色は描く側（シェーダー）で決める。UV の x には、影の濃さ（1 で影なし）を入れる。y は面の外（5）にして、
//! 抜き穴の判定にかからないようにする。
//! 棚の手前は、箱の正面が向いている横の軸（いちばん近いもの）にする。正面が分からなければ、視点の向きから決める。

use pakenoba_core::template::Vertex;

/// 棚板（白い化粧板）。
pub(super) const KIND_BOARD: f32 = 3.0;
/// 背板（明るい灰色）。
pub(super) const KIND_BACK: f32 = 4.0;
/// 値札の帯（濃い灰色）。
pub(super) const KIND_RAIL: f32 = 5.0;

/// 棚の設定。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shelf {
    /// 横に並べる数（奇数にすると、真ん中が元の箱）。
    pub across: usize,
    /// 奥へ並べる数。
    pub deep: usize,
}

impl Default for Shelf {
    fn default() -> Self {
        Shelf { across: 3, deep: 2 }
    }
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
fn quad(out: &mut Vec<Vertex>, p: [[f32; 3]; 4], normal: [f32; 3], kind: f32, shade: [f32; 4]) {
    for i in [0, 1, 2, 0, 2, 3] {
        out.push(Vertex { pos: p[i], normal, uv: [shade[i], 5.0], kind });
    }
}

/// 直方体（手前・横の向きで見た、手前・横・上の範囲）を、6 つの面で足す。
fn cuboid(out: &mut Vec<Vertex>, (front, side): ([f32; 3], [f32; 3]), f: [f32; 2], s: [f32; 2], y: [f32; 2], kind: f32) {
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

/// 棚の場面。`main` は真ん中の手前に置く箱（開けているかもしれない）、`closed` はほかの場所に置く閉じた箱。
/// `toward` は棚の手前にしたい向き（箱の正面の向き。横の成分だけを使う）。
/// 返すのは、描く三角形のすべてと、視点を合わせるための三角形（並べた箱だけ）。
pub(super) fn shelf(main: &[Vertex], closed: &[Vertex], toward: [f32; 3], shelf: Shelf) -> (Vec<Vertex>, Vec<Vertex>) {
    let (lo, hi) = bounds(closed);
    let (front, side) = axes_toward(toward[0], toward[2]);
    // 閉じた箱の、手前・横の大きさと、真ん中。
    let center = scale(add(lo, hi), 0.5);
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let depth = dot(size, front.map(f32::abs));
    let width = dot(size, side.map(f32::abs));
    let height = size[1];
    let (across, deep) = (shelf.across.clamp(1, 9), shelf.deep.clamp(1, 4));
    let mut all = Vec::with_capacity(main.len() + closed.len() * (across * deep) + 20_000);
    let mut fit = Vec::new();
    // 並べる場所（真ん中の手前が 0 番）。箱の足元の高さは、閉じた箱の底。
    let mut footprints = Vec::new();
    for j in 0..deep {
        for i in 0..across {
            let s = (i as f32 - (across - 1) as f32 / 2.0) * (width + GAP);
            let f = -(j as f32) * (depth + GAP);
            let shift = add(scale(front, f), scale(side, s));
            let mesh = if i == across / 2 && j == 0 { main } else { closed };
            for v in mesh {
                all.push(Vertex { pos: add(v.pos, shift), ..*v });
            }
            for v in closed {
                fit.push(Vertex { pos: add(v.pos, shift), ..*v });
            }
            let c = add(center, shift);
            footprints.push((dot(c, front), dot(c, side)));
        }
    }
    // 棚の広さ（手前・横の範囲。真ん中の箱の中心から測る）。
    let f0 = dot(center, front);
    let s0 = dot(center, side);
    let margin = width * 0.75 + 30.0;
    let s_span = [s0 - (across as f32 * (width + GAP)) / 2.0 - margin, s0 + (across as f32 * (width + GAP)) / 2.0 + margin];
    let f_span = [f0 - (deep as f32 - 0.5) * (depth + GAP) - 30.0, f0 + depth / 2.0 + 25.0];
    let floor = lo[1];
    let origin = [0.0; 3];
    // 棚板（上の面は、影のために細かく分ける）。
    cuboid(&mut all, (front, side), f_span, s_span, [floor - BOARD, floor - 0.6], KIND_BOARD);
    let cell = 8.0;
    let (nf, ns) = (((f_span[1] - f_span[0]) / cell).ceil().max(1.0) as usize, ((s_span[1] - s_span[0]) / cell).ceil().max(1.0) as usize);
    let shade = |f: f32, s: f32| {
        // いちばん近い箱の足元までの距離で、やわらかく暗くする。
        let mut d = f32::MAX;
        for &(cf, cs) in &footprints {
            let df = ((f - cf).abs() - depth / 2.0).max(0.0);
            let ds = ((s - cs).abs() - width / 2.0).max(0.0);
            d = d.min((df * df + ds * ds).sqrt());
        }
        1.0 - SHADOW_DARK * (-d / SHADOW_SOFT).exp()
    };
    for a in 0..nf {
        for b in 0..ns {
            let fa = f_span[0] + (f_span[1] - f_span[0]) * a as f32 / nf as f32;
            let fb = f_span[0] + (f_span[1] - f_span[0]) * (a + 1) as f32 / nf as f32;
            let sa = s_span[0] + (s_span[1] - s_span[0]) * b as f32 / ns as f32;
            let sb = s_span[0] + (s_span[1] - s_span[0]) * (b + 1) as f32 / ns as f32;
            let p = |f: f32, s: f32| at(origin, front, side, f, s, floor - 0.5);
            quad(&mut all, [p(fb, sa), p(fb, sb), p(fa, sb), p(fa, sa)], [0.0, 1.0, 0.0], KIND_BOARD, [shade(fb, sa), shade(fb, sb), shade(fa, sb), shade(fa, sa)]);
        }
    }
    // 手前の値札の帯（棚板の前に付く）。
    cuboid(&mut all, (front, side), [f_span[1], f_span[1] + 3.0], s_span, [floor - BOARD - 6.0, floor - BOARD - 6.0 + RAIL], KIND_RAIL);
    // 背板（棚板の奥から、次の段の上まで）。
    let top = floor + height + HEADROOM;
    cuboid(&mut all, (front, side), [f_span[0] - BACK, f_span[0]], s_span, [floor - BOARD - 60.0, top + BOARD + 40.0], KIND_BACK);
    // 次の段の棚板（値札の帯は付けない。上の端が重くならないように）。
    cuboid(&mut all, (front, side), f_span, s_span, [top, top + BOARD], KIND_BOARD);
    (all, fit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_box() -> Vec<Vertex> {
        // 幅 60、高さ 100、奥行き 40 の直方体（外側の面として）。
        let mut out = Vec::new();
        cuboid(&mut out, ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), [-20.0, 20.0], [-30.0, 30.0], [0.0, 100.0], 0.0);
        out
    }

    #[test]
    fn 棚には箱を横と奥に並べ_真ん中の手前は元の箱() {
        let main = unit_box();
        let (all, fit) = shelf(&main, &main, [0.0, 0.0, 1.0], Shelf { across: 3, deep: 2 });
        let boxes: Vec<&Vertex> = all.iter().filter(|v| v.kind < 2.5).collect();
        assert_eq!(boxes.len(), main.len() * 6);
        assert_eq!(fit.len(), main.len() * 6);
        // 真ん中の手前の箱は、動かさない。
        assert_eq!(boxes[main.len()].pos, main[0].pos);
        // 棚板、背板、帯がある。
        for kind in [KIND_BOARD, KIND_BACK, KIND_RAIL] {
            assert!(all.iter().any(|v| v.kind == kind));
        }
        // 棚板の上面は、箱の底の高さのすぐ下。
        let top = all.iter().filter(|v| v.kind == KIND_BOARD && v.normal[1] > 0.5).map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!(top > 100.0, "上の段の棚板もある");
        let lower = all.iter().filter(|v| v.kind == KIND_BOARD && v.normal[1] > 0.5 && v.pos[1] < 1.0).map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!((-1.0..0.0).contains(&lower), "{lower}");
    }

    #[test]
    fn 箱の足元の近くは影で暗く_離れると明るい() {
        let main = unit_box();
        let (all, _) = shelf(&main, &main, [0.0, 0.0, 1.0], Shelf { across: 1, deep: 1 });
        let top: Vec<&Vertex> = all.iter().filter(|v| v.kind == KIND_BOARD && v.uv[0] < 1.0 && v.normal[1] > 0.5).collect();
        let near = top.iter().filter(|v| v.pos[0].abs() < 35.0 && v.pos[2].abs() < 25.0).map(|v| v.uv[0]).fold(1.0, f32::min);
        let far = top.iter().filter(|v| v.pos[0].abs() > 80.0).map(|v| v.uv[0]).fold(0.0, f32::max);
        assert!(near < 0.6 && far > 0.95, "near {near} far {far}");
        // 抜き穴の判定にかからないよう、UV の y は面の外。
        assert!(all.iter().filter(|v| v.kind > 2.5).all(|v| v.uv[1] == 5.0));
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
