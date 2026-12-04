//! 書き出す絵と動画の場面: 箱を置く場所（店の棚、テーブル）と、いっしょに置く 3D の物（カメラの箱の前のカメラ など）。
//!
//! 場面は案件といっしょに保存する（`[scene]` と、物のファイル）。描き方は画面の側（`pakenoba-app`）で決める。
//! 物の場所は、箱の足元の真ん中から測る（mm）。`x` は棚やテーブルの横（右が正）、`z` は手前（正が手前）、`y` は上。

use crate::project::Asset;

/// 棚やテーブルの材質。描く側は `id` で色と模様を決める。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Material {
    /// 白い化粧板。
    White,
    /// 明るい木（オーク）。
    Oak,
    /// 濃い木（ウォルナット）。
    Walnut,
    /// 黒。
    Black,
    /// 金属（ヘアライン）。
    Metal,
    /// 白い大理石。
    Marble,
    /// 黒い石。
    Stone,
    /// 生成りの布。
    Linen,
    /// 明るい灰色（壁）。
    LightGray,
    /// 濃い灰色（壁）。
    DarkGray,
    /// コンクリート。
    Concrete,
    /// クラフト紙の色。
    Kraft,
    /// 赤（値札の帯など）。
    Red,
}

impl Material {
    pub const ALL: [Material; 13] = [
        Material::White,
        Material::Oak,
        Material::Walnut,
        Material::Black,
        Material::Metal,
        Material::Marble,
        Material::Stone,
        Material::Linen,
        Material::LightGray,
        Material::DarkGray,
        Material::Concrete,
        Material::Kraft,
        Material::Red,
    ];

    /// ファイルでの名前。
    pub fn key(self) -> &'static str {
        match self {
            Material::White => "white",
            Material::Oak => "oak",
            Material::Walnut => "walnut",
            Material::Black => "black",
            Material::Metal => "metal",
            Material::Marble => "marble",
            Material::Stone => "stone",
            Material::Linen => "linen",
            Material::LightGray => "light_gray",
            Material::DarkGray => "dark_gray",
            Material::Concrete => "concrete",
            Material::Kraft => "kraft",
            Material::Red => "red",
        }
    }

    pub fn from_key(key: &str) -> Option<Material> {
        Material::ALL.into_iter().find(|m| m.key() == key.trim())
    }

    /// 画面に出す名前（英語。訳は `tr` で）。
    pub fn label(self) -> &'static str {
        match self {
            Material::White => "White",
            Material::Oak => "Light wood (oak)",
            Material::Walnut => "Dark wood (walnut)",
            Material::Black => "Black",
            Material::Metal => "Metal",
            Material::Marble => "White marble",
            Material::Stone => "Black stone",
            Material::Linen => "Linen",
            Material::LightGray => "Light gray",
            Material::DarkGray => "Dark gray",
            Material::Concrete => "Concrete",
            Material::Kraft => "Kraft",
            Material::Red => "Red",
        }
    }

    /// 描く側での番号（並びの順）。
    pub fn id(self) -> u32 {
        Material::ALL.iter().position(|&m| m == self).unwrap_or(0) as u32
    }
}

/// 店の棚の見た目と、並べる数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shelf {
    /// 棚板。
    pub board: Material,
    /// 背板。
    pub back: Material,
    /// 手前の値札の帯（None なら付けない）。
    pub rail: Option<Material>,
    /// 次の段の棚板を描くか。
    pub upper: bool,
    /// 横に並べる数（1〜9）と、奥へ並べる数（1〜4）。
    pub across: usize,
    pub deep: usize,
    /// 上の段に並べる数（横 0〜9。0 なら並べない）と、奥へ並べる数（1〜4）。上の段に並べるときは、上の段の棚板も描く。
    pub upper_across: usize,
    pub upper_deep: usize,
    /// 上の段に並べるバリエーション（印）。None なら、いま選んでいるもの（下の段と同じ）。
    pub upper_variant: Option<u32>,
}

impl Shelf {
    /// 上の段の棚板があるか。
    pub fn has_upper(&self) -> bool {
        self.upper || self.upper_across > 0
    }
}

impl Default for Shelf {
    fn default() -> Self {
        Shelf { board: Material::White, back: Material::LightGray, rail: Some(Material::Black), upper: true, across: 3, deep: 2, upper_across: 0, upper_deep: 1, upper_variant: None }
    }
}

/// テーブルの見た目。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Table {
    /// 天板。
    pub top: Material,
    /// 奥の壁（None なら壁なし。背景の色が見える）。
    pub wall: Option<Material>,
}

impl Default for Table {
    fn default() -> Self {
        Table { top: Material::Oak, wall: Some(Material::LightGray) }
    }
}

/// 箱を置く場所。
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Backdrop {
    /// 何も置かない（背景の色だけ）。
    #[default]
    None,
    /// 店の棚に、同じ箱を並べる。
    Shelf(Shelf),
    /// テーブルの上に置く。
    Table(Table),
}

impl Backdrop {
    pub fn key(&self) -> &'static str {
        match self {
            Backdrop::None => "none",
            Backdrop::Shelf(_) => "shelf",
            Backdrop::Table(_) => "table",
        }
    }
}

/// 場面に置く 3D の物 1 つ。
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// 物のファイル（GLB）。名前は、取り込んだファイルの名前。
    pub file: Asset,
    /// 置く場所（mm。箱の足元の真ん中から。`x` は横、`y` は上、`z` は手前）。物の底の真ん中が、ここに来る。
    pub at: [f32; 3],
    /// 左右の向き（度。0 で、物の正面（+Z）が手前を向く）。
    pub turn: f32,
    /// 起こす角度（度。横の軸のまわり。Z が上の作りの物を立てるときに -90 など）。
    pub tilt: f32,
    /// 大きさ（mm。いちばん長い辺）。
    pub size: f32,
    pub hidden: bool,
    /// 棚の上の段に置くか（棚のときだけ。`at` の高さは、その段の棚板から測る）。
    pub upper: bool,
}

/// 場面。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Scene {
    pub backdrop: Backdrop,
    pub objects: Vec<Object>,
}

impl Scene {
    pub fn is_empty(&self) -> bool {
        self.backdrop == Backdrop::None && self.objects.is_empty()
    }
}

/// 物の大きさの範囲（mm）。
pub const OBJECT_SIZE: std::ops::RangeInclusive<f32> = 1.0..=5000.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 材質の名前は行き来できる() {
        for m in Material::ALL {
            assert_eq!(Material::from_key(m.key()), Some(m));
        }
        assert_eq!(Material::from_key("nope"), None);
        let ids: std::collections::HashSet<u32> = Material::ALL.iter().map(|m| m.id()).collect();
        assert_eq!(ids.len(), Material::ALL.len());
    }
}
