//! 色覚の見え方の模擬（カラーユニバーサルデザインの確かめ）。
//!
//! P 型（1 型）、D 型（2 型）、T 型（3 型）の 2 色覚の見え方を、Machado, Oliveira, Fernandes (2009)
//! "A Physiologically-based Model for Simulation of Color Vision Deficiency" の重さ 1.0 の行列で模擬する。
//! 行列は、線形の RGB に掛ける。白黒は、明るさ（Rec. 709 の重み）だけにする。
//! 模擬は目安で、実際の見え方は人によって違う。

use std::sync::atomic::{AtomicU8, Ordering};

use pakenoba_i18n::t;

/// 見え方。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Vision {
    /// そのまま（一般の色覚）。
    #[default]
    Normal,
    /// P 型（1 型）。赤が暗く、赤と緑が見分けにくい。
    Protan,
    /// D 型（2 型）。赤と緑が見分けにくい。いちばん多い。
    Deutan,
    /// T 型（3 型）。青と緑、黄と白が見分けにくい。
    Tritan,
    /// 白黒（明るさだけ）。白黒のコピーや、色がほとんど分からない見え方の目安。
    Gray,
}

impl Vision {
    pub const ALL: [Vision; 5] = [Vision::Normal, Vision::Protan, Vision::Deutan, Vision::Tritan, Vision::Gray];
    /// 模擬する見え方（そのままを除く）。
    pub const SIMULATED: [Vision; 4] = [Vision::Protan, Vision::Deutan, Vision::Tritan, Vision::Gray];

    pub fn key(self) -> &'static str {
        match self {
            Vision::Normal => "normal",
            Vision::Protan => "protan",
            Vision::Deutan => "deutan",
            Vision::Tritan => "tritan",
            Vision::Gray => "gray",
        }
    }

    pub fn from_key(key: &str) -> Option<Vision> {
        Vision::ALL.into_iter().find(|v| v.key() == key)
    }

    /// 短い名前（並べた絵の見出し、検査の結果）。
    pub fn short(self) -> &'static str {
        match self {
            Vision::Normal => t!("As is"),
            Vision::Protan => t!("P type"),
            Vision::Deutan => t!("D type"),
            Vision::Tritan => t!("T type"),
            Vision::Gray => t!("Grayscale"),
        }
    }

    /// メニューの名前。
    pub fn name(self) -> &'static str {
        match self {
            Vision::Normal => t!("As is (common color vision)"),
            Vision::Protan => t!("P type (protan): red looks dark, red and green look alike"),
            Vision::Deutan => t!("D type (deutan): red and green look alike"),
            Vision::Tritan => t!("T type (tritan): blue and green, yellow and white look alike"),
            Vision::Gray => t!("Grayscale (lightness only)"),
        }
    }

    /// 線形の RGB に掛ける行列（行ごと）。
    pub fn matrix(self) -> [[f32; 3]; 3] {
        match self {
            Vision::Normal => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            Vision::Protan => [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
            Vision::Deutan => [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
            Vision::Tritan => [[1.255528, -0.076749, -0.178779], [-0.078411, 0.930809, 0.147602], [0.004733, 0.691367, 0.303900]],
            Vision::Gray => {
                let y = [0.2126, 0.7152, 0.0722];
                [y, y, y]
            }
        }
    }

    /// 線形の RGB の色を、この見え方にする（0〜1 に収める）。
    pub fn linear(self, c: [f32; 3]) -> [f32; 3] {
        let m = self.matrix();
        m.map(|row| (row[0] * c[0] + row[1] * c[1] + row[2] * c[2]).clamp(0.0, 1.0))
    }

    /// sRGB の色を、この見え方にする。
    pub fn srgb(self, c: [u8; 3]) -> [u8; 3] {
        if self == Vision::Normal {
            return c;
        }
        let lin = c.map(|v| TO_LINEAR.with(|t| t[v as usize]));
        self.linear(lin).map(to_srgb8)
    }

    /// RGBA の画素の並びを、この見え方にする（アルファはそのまま）。
    pub fn apply_rgba(self, rgba: &mut [u8]) {
        if self == Vision::Normal {
            return;
        }
        let m = self.matrix();
        // 線形の値を 4096 段で持ち、sRGB へ戻す表を引く。
        let back: Vec<u8> = (0..=4096).map(|i| to_srgb8(i as f32 / 4096.0)).collect();
        TO_LINEAR.with(|lin| {
            for px in rgba.chunks_exact_mut(4) {
                let c = [lin[px[0] as usize], lin[px[1] as usize], lin[px[2] as usize]];
                for (k, row) in m.iter().enumerate() {
                    let v = (row[0] * c[0] + row[1] * c[1] + row[2] * c[2]).clamp(0.0, 1.0);
                    px[k] = back[(v * 4096.0 + 0.5) as usize];
                }
            }
        });
    }
}

thread_local! {
    static TO_LINEAR: [f32; 256] = {
        let mut t = [0.0; 256];
        for (i, v) in t.iter_mut().enumerate() {
            *v = srgb_to_linear(i as f32 / 255.0);
        }
        t
    };
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb8(c: f32) -> u8 {
    let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// 画面の見え方（アプリ全体で 1 つ。案件には保存しない）。
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Vision {
    Vision::ALL.get(CURRENT.load(Ordering::Relaxed) as usize).copied().unwrap_or_default()
}

pub fn set(vision: Vision) {
    let index = Vision::ALL.iter().position(|v| *v == vision).unwrap_or(0);
    CURRENT.store(index as u8, Ordering::Relaxed);
}

/// 相対輝度（WCAG 2 の式。sRGB から）。
pub fn luminance(c: [u8; 3]) -> f32 {
    let l = c.map(|v| srgb_to_linear(v as f32 / 255.0));
    0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
}

/// コントラスト比（WCAG 2。1〜21）。
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// CIE L*a*b*（D65）。
pub fn lab(c: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = c.map(|v| srgb_to_linear(v as f32 / 255.0));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// 2 つの色の違い（CIE76 の ΔE。目安で、2〜3 で分かる、10 を超えるとはっきり違う）。
pub fn delta_e(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (p, q) = (lab(a), lab(b));
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 灰色は変わらない() {
        for v in Vision::ALL {
            let g = v.srgb([128, 128, 128]);
            assert!(g.iter().all(|&c| (c as i32 - 128).abs() <= 2), "{v:?} {g:?}");
        }
    }

    #[test]
    fn 赤と緑は_d_型で近づく() {
        let (red, green) = ([200, 40, 40], [40, 160, 40]);
        let before = delta_e(red, green);
        let after = delta_e(Vision::Deutan.srgb(red), Vision::Deutan.srgb(green));
        assert!(after < before * 0.6, "{before} {after}");
        // 青と黄は、D 型でも見分けられる。
        let (blue, yellow) = ([40, 60, 200], [230, 210, 40]);
        assert!(delta_e(Vision::Deutan.srgb(blue), Vision::Deutan.srgb(yellow)) > 50.0);
    }

    #[test]
    fn コントラスト比() {
        assert!((contrast([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 0.01);
        assert!((contrast([118, 118, 118], [255, 255, 255]) - 4.54).abs() < 0.05);
    }

    #[test]
    fn 画素の並びにも同じく効く() {
        let mut px = vec![200, 40, 40, 255, 40, 160, 40, 128];
        Vision::Protan.apply_rgba(&mut px);
        let a = Vision::Protan.srgb([200, 40, 40]);
        assert!((px[0] as i32 - a[0] as i32).abs() <= 1 && px[3] == 255 && px[7] == 128);
    }
}
