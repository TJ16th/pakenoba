//! 表示データと表示枠（製品の情報を、パッケージに載せる仕組み）。
//!
//! - **表示データ**（`InfoData`）: 項目（品名、型番、定格、事業者、バーコードの番号…）の並び。案件に 1 つ。
//!   バリエーションごとに、項目の値だけを変えられる（`InfoValue`）。
//! - **表示枠**（`InfoSlot`）: 展開図の上の四角。どの項目を、どんな文字で入れるか。場所と大きさは、柄と同じく置いた場所で持つ。
//!
//! 枠の中の組み方（表の形、折り返し、収まらないときに文字を縮める）は、アプリの側がする。ここは、データと、
//! バーコードの符号（JAN/EAN-13、EAN-8、UPC-A）を作る計算だけ。

use pakenoba_i18n::t;
use std::ops::RangeInclusive;

/// 表示データ。項目の並びは、表示枠に入れる順。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InfoData {
    pub fields: Vec<InfoField>,
}

/// 表示データの項目 1 つ。
#[derive(Clone, Debug, PartialEq)]
pub struct InfoField {
    /// 項目の決まった名前（英小文字、数字、`_`）。コマンドや流し込みで、項目を指すのに使う。
    pub key: String,
    /// 見出し（表示枠の左の列に出す言葉。「定格」「製造者」など）。
    pub label: String,
    /// 値（改行で行を分ける）。バーコードなら番号。
    pub value: String,
    pub kind: FieldKind,
    /// 必須の項目（空なら表示の検査で「問題」）。
    pub required: bool,
}

/// 項目の種類。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldKind {
    /// 文字。
    #[default]
    Text,
    /// バーコード（値は番号）。
    Barcode(Symbology),
    /// QR コード（値は URL か文字）。
    Qr,
    /// 表示マーク（値は、素材の名前を 1 行に 1 つ）。
    Marks,
}

impl FieldKind {
    pub fn name(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Barcode(Symbology::Ean13) => "ean13",
            FieldKind::Barcode(Symbology::Ean8) => "ean8",
            FieldKind::Barcode(Symbology::UpcA) => "upca",
            FieldKind::Qr => "qr",
            FieldKind::Marks => "marks",
        }
    }

    pub fn from_name(name: &str) -> Option<FieldKind> {
        Some(match name {
            "text" => FieldKind::Text,
            "ean13" | "jan" => FieldKind::Barcode(Symbology::Ean13),
            "ean8" => FieldKind::Barcode(Symbology::Ean8),
            "upca" | "upc" => FieldKind::Barcode(Symbology::UpcA),
            "qr" => FieldKind::Qr,
            "marks" => FieldKind::Marks,
            _ => return None,
        })
    }
}

/// バリエーションでの、項目 1 つの値。
#[derive(Clone, Debug, PartialEq)]
pub struct InfoValue {
    pub key: String,
    pub value: String,
}

impl InfoData {
    pub fn field(&self, key: &str) -> Option<&InfoField> {
        self.fields.iter().find(|f| f.key == key)
    }

    pub fn field_mut(&mut self, key: &str) -> Option<&mut InfoField> {
        self.fields.iter_mut().find(|f| f.key == key)
    }

    /// 値を上書きした写し（バリエーションの値を当てたもの）。ない項目を指す値は、使わない。
    pub fn with_values(&self, values: &[InfoValue]) -> InfoData {
        let mut out = self.clone();
        for v in values {
            if let Some(field) = out.field_mut(&v.key) {
                field.value = v.value.clone();
            }
        }
        out
    }

    /// `other` との、値の違い（`other` の側の値）。項目の並びや見出しの違いは見ない。
    pub fn values_differing(&self, other: &InfoData) -> Vec<InfoValue> {
        other
            .fields
            .iter()
            .filter(|f| self.field(&f.key).is_some_and(|mine| mine.value != f.value))
            .map(|f| InfoValue { key: f.key.clone(), value: f.value.clone() })
            .collect()
    }

    /// 見出しから、まだ使っていない項目の名前を作る（英数字以外は `_`、ASCII がなければ `field`、重なれば番号を足す）。
    pub fn new_key(&self, hint: &str) -> String {
        let mut base: String = hint.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
        base = base.split('_').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("_");
        if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) {
            base = format!("field{}", if base.is_empty() { String::new() } else { format!("_{base}") });
        }
        if self.field(&base).is_none() {
            return base;
        }
        (2..).map(|n| format!("{base}_{n}")).find(|k| self.field(k).is_none()).expect("a free key")
    }
}

/// 項目の名前として使えるか（英小文字、数字、`_`。英小文字で始まる。64 文字まで）。
pub fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 64 && key.starts_with(|c: char| c.is_ascii_lowercase()) && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// 表示データのひな形。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InfoPreset {
    /// 家電（日本向け）: 品名、型番、定格、原産国、製造・販売元、住所、問い合わせ先、JAN。
    ApplianceJapan,
    /// 家電（EU 向け、一般製品安全規則の製造者の情報）: 製造者、郵便の住所、電子的な連絡先、EU の責任者、型番、原産国、EAN。
    ApplianceEu,
}

impl InfoPreset {
    pub const ALL: [InfoPreset; 2] = [InfoPreset::ApplianceJapan, InfoPreset::ApplianceEu];

    pub fn name(self) -> &'static str {
        match self {
            InfoPreset::ApplianceJapan => "appliance_jp",
            InfoPreset::ApplianceEu => "appliance_eu",
        }
    }

    pub fn from_name(name: &str) -> Option<InfoPreset> {
        InfoPreset::ALL.into_iter().find(|p| p.name() == name)
    }

    pub fn label(self) -> &'static str {
        match self {
            InfoPreset::ApplianceJapan => t!("Appliance (Japan)"),
            InfoPreset::ApplianceEu => t!("Appliance (EU product safety)"),
        }
    }

    /// ひな形の項目（値は空。バーコードは番号の例を入れない）。
    pub fn fields(self) -> Vec<InfoField> {
        let text = |key: &str, label: &str| InfoField { key: key.to_owned(), label: label.to_owned(), value: String::new(), kind: FieldKind::Text, required: false };
        // 必須の印は、決まりで表示が求められている項目に付ける（日本: 電気用品安全法の表示事項のうち包装で見るもの。
        // EU: 一般製品安全規則 (EU) 2023/988 の第 9 条の製造者の名前、郵便の住所、電子的な連絡先と、型番などの識別）。
        let must = |field: InfoField| InfoField { required: true, ..field };
        match self {
            InfoPreset::ApplianceJapan => vec![
                must(text("product", t!("Product"))),
                must(text("model", t!("Model number"))),
                must(text("rating", t!("Rating"))),
                text("origin", t!("Country of origin")),
                must(text("maker", t!("Manufacturer / seller"))),
                text("address", t!("Address")),
                text("contact", t!("Contact")),
                InfoField { kind: FieldKind::Barcode(Symbology::Ean13), ..text("jan", t!("JAN code")) },
            ],
            // 英語の見出しは、EU の決まりの言葉に合わせる（訳さない。仕向地の言語で直す）。
            InfoPreset::ApplianceEu => vec![
                must(text("eu_manufacturer", "Manufacturer")),
                must(text("eu_address", "Postal address")),
                must(text("eu_contact", "Contact (e-mail / website)")),
                text("eu_responsible", "EU responsible person"),
                must(text("model", "Model")),
                text("origin", "Made in"),
                InfoField { kind: FieldKind::Barcode(Symbology::Ean13), ..text("ean", "EAN") },
            ],
        }
    }
}

impl InfoData {
    /// ひな形の項目を足す（同じ名前の項目があれば、足さない）。足した数を返す。
    pub fn add_preset(&mut self, preset: InfoPreset) -> usize {
        let mut added = 0;
        for field in preset.fields() {
            if self.field(&field.key).is_none() {
                self.fields.push(field);
                added += 1;
            }
        }
        added
    }
}

/// JIS Z 8305 の 1 ポイント（mm）。日本の食品表示基準のポイントは、これで測る。
pub const JIS_POINT: f32 = 0.3514;
/// DTP の 1 ポイント（1/72 インチ、mm）。米国の決まりのポイントは、これで測る。
pub const DTP_POINT: f32 = 0.352_78;

/// 表示の文字の大きさの決まり（表示の検査で使う。案件ごとに 1 つ選ぶ）。
/// 値は、出典の本文で確かめたもの（`source` に出典と確かめた日）。決まりは変わるので、ここを直せば検査も変わる。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SizeRule {
    /// 文字の大きさは確かめない（必須の項目だけ）。
    #[default]
    Off,
    /// 日本の食品表示基準: 8 ポイント以上。表示可能面積がおおむね 150 cm² 以下なら 5.5 ポイント以上（JIS Z 8305）。
    JapanFood,
    /// EU の規則 (EU) No 1169/2011 第 13 条: x ハイト 1.2 mm 以上。いちばん大きい面が 80 cm² 未満なら 0.9 mm 以上。
    EuFood,
    /// 米国カリフォルニア州 Proposition 65 の警告（27 CCR 25602）: 6 ポイント以上（ほかの消費者向けの情報の、いちばん大きい文字より小さくしない）。
    UsProp65,
    /// 自分で決めた大きさ（ポイント。DTP のポイント）。
    Custom(f32),
}

/// 何で測るか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// 文字の大きさ（全角 1 文字の高さ。活字の大きさ）。
    Em,
    /// 小文字 x の高さ。
    XHeight,
}

/// 決まりから出した下限。
#[derive(Clone, Debug, PartialEq)]
pub struct SizeLimit {
    pub measure: Measure,
    /// 下限（mm）。
    pub min_mm: f32,
    /// 下限を、決まりの言葉で（「8 ポイント」「x ハイト 1.2 mm」）。
    pub label: String,
    /// 面積で下限が変わる決まりなら、どの面積を使い、どちらに入ったか（注意として出す）。
    pub area_note: Option<String>,
}

impl SizeRule {
    pub const CHOICES: [SizeRule; 5] = [SizeRule::Off, SizeRule::JapanFood, SizeRule::EuFood, SizeRule::UsProp65, SizeRule::Custom(6.0)];

    /// ファイルに書く名前。
    pub fn key(self) -> &'static str {
        match self {
            SizeRule::Off => "",
            SizeRule::JapanFood => "jp_food",
            SizeRule::EuFood => "eu_food",
            SizeRule::UsProp65 => "us_prop65",
            SizeRule::Custom(_) => "custom",
        }
    }

    pub fn from_key(key: &str, pt: f32) -> Option<SizeRule> {
        Some(match key {
            "" => SizeRule::Off,
            "jp_food" => SizeRule::JapanFood,
            "eu_food" => SizeRule::EuFood,
            "us_prop65" => SizeRule::UsProp65,
            "custom" => SizeRule::Custom(if pt.is_finite() && pt > 0.0 { pt.clamp(2.0, 72.0) } else { 6.0 }),
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            SizeRule::Off => t!("Do not check text size"),
            SizeRule::JapanFood => t!("Japan, food labelling standard (8 pt / 5.5 pt)"),
            SizeRule::EuFood => t!("EU, Regulation 1169/2011 (x-height 1.2 mm / 0.9 mm)"),
            SizeRule::UsProp65 => t!("US California, Proposition 65 warning (6 pt)"),
            SizeRule::Custom(_) => t!("Your own minimum (pt)"),
        }
    }

    /// 出典と、確かめた日。
    pub fn source(self) -> Option<&'static str> {
        match self {
            SizeRule::Off | SizeRule::Custom(_) => None,
            SizeRule::JapanFood => Some(t!("Food Labelling Standards (Cabinet Office Ordinance No. 10 of 2015), Article 8 and Article 19 (checked 2026-11-26)")),
            SizeRule::EuFood => Some(t!("Regulation (EU) No 1169/2011, Article 13(2) and (3), Annex IV (checked 2026-11-26)")),
            SizeRule::UsProp65 => Some(t!("27 CCR 25602(a) and 25603 (checked 2026-11-26)")),
        }
    }

    /// 下限。`printable` は表示可能面積の見積もり（cm²。外側の面の合計）、`largest` はいちばん大きい面（cm²）。
    pub fn limit(self, printable: f32, largest: f32) -> Option<SizeLimit> {
        match self {
            SizeRule::Off => None,
            SizeRule::JapanFood => {
                let small = printable <= 150.0;
                let pt = if small { 5.5 } else { 8.0 };
                let note = if small {
                    t!("The printable area was estimated at {printable:.0} cm² (the outer faces), 150 cm² or less, so 5.5 pt applies")
                } else {
                    t!("The printable area was estimated at {printable:.0} cm² (the outer faces), over 150 cm², so 8 pt applies")
                };
                Some(SizeLimit { measure: Measure::Em, min_mm: pt * JIS_POINT, label: t!("{pt} pt (JIS)"), area_note: Some(note) })
            }
            SizeRule::EuFood => {
                let small = largest < 80.0;
                let mm = if small { 0.9 } else { 1.2 };
                let note = if small {
                    t!("The largest surface was estimated at {largest:.0} cm², under 80 cm², so an x-height of 0.9 mm applies")
                } else {
                    t!("The largest surface was estimated at {largest:.0} cm², 80 cm² or more, so an x-height of 1.2 mm applies")
                };
                Some(SizeLimit { measure: Measure::XHeight, min_mm: mm, label: t!("x-height {mm} mm"), area_note: Some(note) })
            }
            SizeRule::UsProp65 => Some(SizeLimit { measure: Measure::Em, min_mm: 6.0 * DTP_POINT, label: t!("6 pt").to_owned(), area_note: None }),
            SizeRule::Custom(pt) => Some(SizeLimit { measure: Measure::Em, min_mm: pt * DTP_POINT, label: t!("{pt} pt"), area_note: None }),
        }
    }
}

/// 表示枠の文字の大きさ（mm）の範囲。
pub const INFO_SIZE: RangeInclusive<f32> = 0.8..=20.0;

/// 表示枠（どの項目を、どう入れるか）。場所と大きさは、置いた柄と同じく持つ。
#[derive(Clone, Debug, PartialEq)]
pub struct InfoSlot {
    /// 入れる項目の名前（並びは入れる順）。空なら、すべての項目を、表示データの順で。
    pub fields: Vec<String>,
    /// いちばん上の見出し（空なら出さない）。
    pub title: String,
    /// フォントの名前（ファミリー名）と、スタイル。
    pub font: String,
    pub style: String,
    /// 文字の大きさ（mm。全角 1 文字の高さ）。収まらないときは、`min_size` まで縮める。
    pub size: f32,
    /// 縮めてよい、いちばん小さい文字の大きさ（mm）。これでも収まらなければ、はみ出しとして知らせる。
    pub min_size: f32,
    pub color: [u8; 3],
    /// 枠線と、行の区切りの線を引く。
    pub frame: bool,
    /// 表示マークの高さ（mm）。文字の大きさとは別に決める（マークには、決まりの最小の大きさがあるため。CE は 5 mm 以上）。
    pub mark_size: f32,
    /// 枠全体の地の塗り（None は塗らない。紙が見える）。
    pub fill: Option<[u8; 3]>,
    /// 見出しの列（左の列のセル）の塗り。
    pub head_fill: Option<[u8; 3]>,
    /// いちばん上の見出しの帯の塗り。
    pub title_fill: Option<[u8; 3]>,
    /// 見出しの列の幅（mm。枠の左端から、列の区切りの線まで）。None なら、いちばん長い見出しに合わせる。
    pub label_width: Option<f32>,
    /// QR コードの作り方と見せ方。
    pub qr: QrStyle,
}

/// QR コードの誤り訂正のレベル（汚れや欠けに、どれだけ強いか）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum QrEcc {
    /// 約 7 % まで読める。ドットがいちばん少ない。
    Low,
    /// 約 15 %。
    #[default]
    Medium,
    /// 約 25 %。
    Quartile,
    /// 約 30 %。ドットがいちばん多い。
    High,
}

impl QrEcc {
    pub const ALL: [QrEcc; 4] = [QrEcc::Low, QrEcc::Medium, QrEcc::Quartile, QrEcc::High];

    /// ファイルとコマンドでの名前（L、M、Q、H）。
    pub fn code(self) -> &'static str {
        match self {
            QrEcc::Low => "L",
            QrEcc::Medium => "M",
            QrEcc::Quartile => "Q",
            QrEcc::High => "H",
        }
    }

    pub fn from_code(code: &str) -> Option<QrEcc> {
        QrEcc::ALL.into_iter().find(|e| e.code().eq_ignore_ascii_case(code.trim()))
    }

    fn lib(self) -> qrcodegen::QrCodeEcc {
        match self {
            QrEcc::Low => qrcodegen::QrCodeEcc::Low,
            QrEcc::Medium => qrcodegen::QrCodeEcc::Medium,
            QrEcc::Quartile => qrcodegen::QrCodeEcc::Quartile,
            QrEcc::High => qrcodegen::QrCodeEcc::High,
        }
    }
}

/// QR コードの作り方と見せ方。
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct QrStyle {
    /// 1 辺の長さ（mm。まわりの余白を含む）。None なら、項目の列の幅に合わせて自動（25 mm まで）。
    pub size: Option<f32>,
    /// 誤り訂正のレベル。
    pub ecc: QrEcc,
    /// 型番（1〜40。1 辺のドットの数は 17 + 4 × 型番）。0 なら、文字が入るいちばん小さい型番。
    /// 文字が入らなければ、入る型番まで大きくする。
    pub version: u8,
    /// 地を白く塗らない（紙や下の絵が見える。地が明るいときだけ使う）。
    pub clear: bool,
}

/// QR コードの 1 辺の長さ（mm）の範囲。
pub const QR_SIZE: RangeInclusive<f32> = 5.0..=100.0;

/// 型番 `version` の、1 辺のドットの数。
pub fn qr_modules_of(version: u8) -> usize {
    17 + 4 * version as usize
}

/// 塗りの上に置く文字の色: 塗りが暗ければ白、そうでなければ `ink`。
pub fn ink_on(fill: Option<[u8; 3]>, ink: [u8; 3]) -> [u8; 3] {
    match fill {
        Some([r, g, b]) if 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 <= 110.0 => [255, 255, 255],
        _ => ink,
    }
}

/// バーコードと QR コードの色: 文字の色が暗く、赤みがなければ、その色。そうでなければ黒
/// （読み取りの機械は赤い光で見るので、明るい色と赤い色のバーは読めない。GS1 の色の目安）。
pub fn code_ink(color: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = color.map(f32::from);
    let dark = 0.299 * r + 0.587 * g + 0.114 * b <= 110.0;
    let reddish = r > g.max(b) * 1.3 + 20.0;
    if dark && !reddish { color } else { [0, 0, 0] }
}

/// 表示マークの高さ（mm）の範囲。
pub const MARK_SIZE: RangeInclusive<f32> = 2.0..=60.0;

impl Default for InfoSlot {
    fn default() -> Self {
        // 2.5 mm は約 7 ポイント。1.94 mm（5.5 ポイント）は、日本の食品表示の、小さい包装での下限。
        InfoSlot { fields: Vec::new(), title: String::new(), font: String::new(), style: String::new(), size: 2.5, min_size: 1.94, color: [0, 0, 0], frame: true, mark_size: 8.0, fill: None, head_fill: None, title_fill: None, label_width: None, qr: QrStyle::default() }
    }
}

impl InfoSlot {
    /// 枠に入れる項目（表示データの中で、見つかったもの）。
    pub fn pick<'a>(&self, data: &'a InfoData) -> Vec<&'a InfoField> {
        if self.fields.is_empty() {
            return data.fields.iter().collect();
        }
        self.fields.iter().filter_map(|key| data.field(key)).collect()
    }
}

/// バーコードの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Symbology {
    /// JAN/EAN-13（13 桁）。
    Ean13,
    /// JAN/EAN-8（短縮、8 桁）。
    Ean8,
    /// UPC-A（米国、12 桁）。
    UpcA,
}

impl Symbology {
    /// チェックディジットを含めた桁数。
    pub fn digits(self) -> usize {
        match self {
            Symbology::Ean13 => 13,
            Symbology::Ean8 => 8,
            Symbology::UpcA => 12,
        }
    }

    /// まわりの余白（クワイエットゾーン、モジュールの数）。左と右。
    pub fn quiet(self) -> [usize; 2] {
        match self {
            Symbology::Ean13 => [11, 7],
            Symbology::Ean8 => [7, 7],
            Symbology::UpcA => [9, 9],
        }
    }

    /// 100 % の大きさでの、バーの高さ（mm。ガードバーでないバー）。
    pub fn bar_height(self) -> f32 {
        match self {
            Symbology::Ean13 | Symbology::UpcA => 22.85,
            Symbology::Ean8 => 18.23,
        }
    }
}

/// 100 % の大きさでの、1 モジュールの幅（mm）。決まりでは 80〜200 % に拡大・縮小してよい。
pub const MODULE_MM: f32 = 0.33;

/// 作ったバーコード。
#[derive(Clone, Debug, PartialEq)]
pub struct Barcode {
    pub symbology: Symbology,
    /// チェックディジットを含めた番号。
    pub digits: String,
    /// モジュールの並び（真が黒いバー）。余白は含まない。
    pub modules: Vec<bool>,
    /// ガードバー（下へ長く伸ばすバー）のモジュールか。
    pub guard: Vec<bool>,
}

const L: [&str; 10] = ["0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011", "0110111", "0001011"];
const G: [&str; 10] = ["0100111", "0110011", "0011011", "0100001", "0011101", "0111001", "0000101", "0010001", "0001001", "0010111"];
const R: [&str; 10] = ["1110010", "1100110", "1101100", "1000010", "1011100", "1001110", "1010000", "1000100", "1001000", "1110100"];
/// EAN-13 の、1 桁目で決まる左半分の符号の組み（L か G か）。
const PARITY: [&str; 10] = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"];

/// チェックディジット（右から 3、1、3… の重みで足し、10 の倍数までの残り）。`digits` はチェックディジットを含まない。
pub fn check_digit(digits: &[u8]) -> u8 {
    let sum: u32 = digits.iter().rev().enumerate().map(|(i, &d)| d as u32 * if i % 2 == 0 { 3 } else { 1 }).sum();
    ((10 - sum % 10) % 10) as u8
}

/// 番号からバーコードを作る。空白と `-` は読み飛ばす。チェックディジットがなければ足し、あれば確かめる。
pub fn barcode(symbology: Symbology, input: &str) -> Result<Barcode, String> {
    let text: String = input.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if text.is_empty() {
        return Err(t!("The barcode number is empty").to_owned());
    }
    if !text.chars().all(|c| c.is_ascii_digit()) {
        return Err(t!("A barcode number has only digits: {}", text));
    }
    let mut digits: Vec<u8> = text.bytes().map(|b| b - b'0').collect();
    let full = symbology.digits();
    if digits.len() == full - 1 {
        digits.push(check_digit(&digits));
    } else if digits.len() == full {
        let expected = check_digit(&digits[..full - 1]);
        if digits[full - 1] != expected {
            return Err(t!("The check digit of {} should be {}", text, expected));
        }
    } else {
        return Err(t!("A {} barcode has {} digits ({} without the check digit), not {}", symbology_label(symbology), full, full - 1, digits.len()));
    }
    // UPC-A は、先頭に 0 を足した EAN-13 と同じ並び。
    let ean: Vec<u8> = if symbology == Symbology::UpcA { std::iter::once(0).chain(digits.iter().copied()).collect() } else { digits.clone() };
    let mut modules = Vec::new();
    let mut guard = Vec::new();
    let mut push = |code: &str, is_guard: bool| {
        for c in code.chars() {
            modules.push(c == '1');
            guard.push(is_guard);
        }
    };
    match symbology {
        Symbology::Ean13 | Symbology::UpcA => {
            push("101", true);
            let parity = PARITY[ean[0] as usize].as_bytes();
            for (i, &d) in ean[1..7].iter().enumerate() {
                // UPC-A では、はじめの桁（ここでは 2 桁目）のバーもガードと同じ長さにする。
                let long = symbology == Symbology::UpcA && i == 0;
                push(if parity[i] == b'L' { L[d as usize] } else { G[d as usize] }, long);
            }
            push("01010", true);
            for (i, &d) in ean[7..13].iter().enumerate() {
                let long = symbology == Symbology::UpcA && i == 5;
                push(R[d as usize], long);
            }
            push("101", true);
        }
        Symbology::Ean8 => {
            push("101", true);
            for &d in &ean[0..4] {
                push(L[d as usize], false);
            }
            push("01010", true);
            for &d in &ean[4..8] {
                push(R[d as usize], false);
            }
            push("101", true);
        }
    }
    Ok(Barcode { symbology, digits: digits.iter().map(|d| (b'0' + d) as char).collect(), modules, guard })
}

/// 作った QR コード。
#[derive(Clone, Debug, PartialEq)]
pub struct Qr {
    /// 1 辺のモジュールの数（余白は含まない）。
    pub size: usize,
    /// モジュール（行ごと、真が黒）。
    pub modules: Vec<bool>,
}

/// QR コードのまわりの余白（モジュールの数。規格の決まり）。
pub const QR_QUIET: usize = 4;

/// 文字から QR コードを作る（誤り訂正は M。汚れや印刷のかすれに、ある程度強い）。
pub fn qr(text: &str) -> Result<Qr, String> {
    qr_with(text, &QrStyle::default())
}

/// 文字から、`style` の誤り訂正と型番で QR コードを作る。型番が小さすぎて入らなければ、入る型番まで大きくする。
/// 誤り訂正は、決めたレベルのまま（型番に余りがあっても、勝手に上げない）。
pub fn qr_with(text: &str, style: &QrStyle) -> Result<Qr, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(t!("The QR code text is empty").to_owned());
    }
    let segments = qrcodegen::QrSegment::make_segments(text);
    let min = qrcodegen::Version::new(style.version.clamp(1, 40));
    let code = qrcodegen::QrCode::encode_segments_advanced(&segments, style.ecc.lib(), min, qrcodegen::Version::MAX, None, false).map_err(|_| t!("The text is too long for a QR code").to_owned())?;
    let size = code.size() as usize;
    let modules = (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).map(|(x, y)| code.get_module(x as i32, y as i32)).collect();
    Ok(Qr { size, modules })
}

/// 表示マークの項目の値から、マーク（素材）の名前の並びを取り出す（改行、「,」「、」で区切る）。
pub fn mark_names(value: &str) -> Vec<String> {
    value.split(['\n', ',', '、']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// 公式のマークの入手先（付属には入れていないマーク。決まりの図面は、ここから公式のファイルを取って素材に登録する）。
/// (マーク, 入手先のページ, 付けてよい条件)。
pub const MARK_SOURCES: [(&str, &str, &str); 6] = [
    ("CE", "https://europa.eu/youreurope/business/product/ce-mark/index_en.htm", "Only on products that meet the EU rules that require it. Keep the proportions; at least 5 mm high."),
    ("UKCA", "https://www.gov.uk/guidance/using-the-ukca-marking", "Only on products that meet the UK rules that require it. Keep the proportions."),
    ("PSE", "https://www.meti.go.jp/policy/consumer/seian/denan/procedure_08.html", "Only a notified manufacturer or importer, after the required inspections. Shown with the company name and ratings."),
    ("技適", "https://www.soumu.go.jp/soutsu/hokkaido/K/giteki.html", "Only on radio equipment that has the certification, with its number."),
    ("識別表示（プラ、紙）、小形二次電池", "https://www.meti.go.jp/policy/recycle/main/data/mark/index.html", "Required on packaging and batteries sold in Japan; follow METI's design guide."),
    ("FCC", "https://www.federalregister.gov/documents/2017/11/02/2017-23217/authorization-of-radiofrequency-equipment", "Optional for devices under the Supplier's Declaration of Conformity (47 CFR 2.1074)."),
];

pub fn symbology_label(symbology: Symbology) -> &'static str {
    match symbology {
        Symbology::Ean13 => "JAN/EAN-13",
        Symbology::Ean8 => "JAN/EAN-8",
        Symbology::UpcA => "UPC-A",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn チェックディジットを足し_確かめる() {
        // GS1 の例の番号。
        let code = barcode(Symbology::Ean13, "490123456789").unwrap();
        assert_eq!(code.digits, "4901234567894");
        assert!(barcode(Symbology::Ean13, "4901234567894").is_ok());
        assert!(barcode(Symbology::Ean13, "4901234567890").unwrap_err().contains('4'));
        assert!(barcode(Symbology::Ean13, "49012345").is_err());
        assert!(barcode(Symbology::Ean13, "49O1234567894").is_err());
        assert_eq!(barcode(Symbology::UpcA, "03600029145").unwrap().digits, "036000291452");
        assert_eq!(barcode(Symbology::Ean8, "9638507").unwrap().digits, "96385074");
        assert_eq!(barcode(Symbology::Ean13, "490-1234 567894").unwrap().digits, "4901234567894");
    }

    #[test]
    fn モジュールの数と_はじめと終わりのガード() {
        let ean = barcode(Symbology::Ean13, "4901234567894").unwrap();
        assert_eq!(ean.modules.len(), 95);
        assert_eq!(&ean.modules[..3], &[true, false, true]);
        assert_eq!(&ean.modules[45..50], &[false, true, false, true, false]);
        // 1 桁目 4 → 左の組みは LGLLGG。2 桁目 9 は L の 0001011。
        let bits = |r: std::ops::Range<usize>| ean.modules[r].iter().map(|&b| if b { '1' } else { '0' }).collect::<String>();
        assert_eq!(bits(3..10), "0001011");
        // 3 桁目 0 は G の 0100111。
        assert_eq!(bits(10..17), "0100111");
        assert_eq!(barcode(Symbology::Ean8, "96385074").unwrap().modules.len(), 67);
        let upc = barcode(Symbology::UpcA, "036000291452").unwrap();
        assert_eq!(upc.modules.len(), 95);
        assert_eq!(upc.guard.iter().filter(|&&g| g).count(), 3 + 5 + 3 + 14);
    }

    #[test]
    fn バリエーションの値を当て_違いを取り出す() {
        let mut data = InfoData::default();
        data.add_preset(InfoPreset::ApplianceJapan);
        data.field_mut("model").unwrap().value = "HA-30".into();
        let eu = data.with_values(&[InfoValue { key: "model".into(), value: "HA-30/EU".into() }, InfoValue { key: "nothing".into(), value: "x".into() }]);
        assert_eq!(eu.field("model").unwrap().value, "HA-30/EU");
        assert_eq!(data.values_differing(&eu), [InfoValue { key: "model".into(), value: "HA-30/EU".into() }]);
        assert_eq!(data.add_preset(InfoPreset::ApplianceEu), 5, "model と origin は重なるので足さない");
    }

    #[test]
    fn 項目の名前を作る() {
        let mut data = InfoData::default();
        assert_eq!(data.new_key("Rated power"), "rated_power");
        assert_eq!(data.new_key("定格"), "field");
        assert_eq!(data.new_key("2nd line"), "field_2nd_line");
        data.fields.push(InfoField { key: "rated_power".into(), label: String::new(), value: String::new(), kind: FieldKind::Text, required: false });
        assert_eq!(data.new_key("Rated power"), "rated_power_2");
        assert!(valid_key("eu_contact") && !valid_key("EU") && !valid_key("1a") && !valid_key(""));
    }

    #[test]
    fn qrコードとマークの名前() {
        let code = qr("https://example.com/support").unwrap();
        // 27 バイトは、誤り訂正 M の版 2（26 バイトまで）に入らないので版 3（29 x 29）。
        assert_eq!(code.size, 29);
        assert_eq!(code.modules.len(), 29 * 29);
        // 角の位置合わせの模様（左上の 7 x 7 の外枠は黒、その内側の 1 周は白）。
        assert!(code.modules[0] && code.modules[6] && code.modules[6 * 29] && !code.modules[29 + 1]);
        assert!(qr("  ").is_err());
        assert!(qr(&"x".repeat(5000)).is_err());
        assert_eq!(mark_names("CE\nUKCA, PSE、 \n"), ["CE", "UKCA", "PSE"]);
        assert_eq!(FieldKind::from_name("qr"), Some(FieldKind::Qr));
        assert_eq!(FieldKind::Marks.name(), "marks");
    }

    #[test]
    fn 枠に入れる項目() {
        let mut data = InfoData::default();
        data.add_preset(InfoPreset::ApplianceJapan);
        let all = InfoSlot::default();
        assert_eq!(all.pick(&data).len(), 8);
        let some = InfoSlot { fields: vec!["jan".into(), "nothing".into(), "model".into()], ..InfoSlot::default() };
        assert_eq!(some.pick(&data).iter().map(|f| f.key.as_str()).collect::<Vec<_>>(), ["jan", "model"]);
    }
}
