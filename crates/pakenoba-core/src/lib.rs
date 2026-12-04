//! パケノバの中核。画面や描画に依存しない計算をまとめる。
//!
//! - `template`: 型紙（パネルと折り線）と、厚みのある紙を折る・丸める計算。型（寸法から型紙を作る関数）もここ。
//! - `surface`: 面のつながり（折り線と合わせ目）と、立体の上で置く柄の割り振り。
//! - `dieline`: 型の線のファイル（DXF）の読み込み。
//! - `check`: 型紙が箱として成り立つかの検査（閉じているか、開けられるか）。
//! - `math`: 最小限のベクトルと変換。
//! - `material`: 紙とコート（箱全体の素材）の種類。
//! - `project`: 案件のファイル（`.pknb`）の読み書き。
//!
//! このソフトが出す型紙はデザイン確認用で、製造用のデータではない。

pub mod check;
pub mod dieline;
pub mod ecma;
pub mod info;
pub mod series;
pub mod material;
pub mod math;
pub mod project;
pub mod scene;
pub mod surface;
pub mod template;
