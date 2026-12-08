//! 案件をまたいで覚えておく設定。コレクション（登録したフォルダ）、最近使った案件、最近取り込んだ画像。
//!
//! 使う人のデータのフォルダの `pakenoba/settings.toml` に、人が読める形で書く。
//! 読めないとき（壊れた、新しい版で書かれた）は、空から始めて、元のファイルは上書きしない。

use pakenoba_i18n::t;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 使う人のデータのフォルダの中の、パケノバの場所。
pub(crate) fn data_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    }?;
    Some(base.join("pakenoba"))
}

/// 最近取り込んだ画像を、いくつ覚えておくか。
const RECENT_ASSETS: usize = 20;

/// 登録したフォルダ 1 つ。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Collection {
    pub path: PathBuf,
}

impl Collection {
    /// 画面に出す名前（フォルダの名前）。
    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    /// 最近使った案件（新しい順）。
    /// 画面の言語（`en`、`ja` など）。書いていなければ、OS の言語に合わせる。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(default)]
    recent: Vec<PathBuf>,
    /// 最近取り込んだ画像（新しい順）。どの案件でも、素材の欄に出す。
    #[serde(default)]
    recent_assets: Vec<PathBuf>,
    #[serde(default)]
    collection: Vec<Collection>,
    /// 柄の素材を直すアプリ（なければ、OS で決まっているアプリ）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    editor: Option<PathBuf>,
    /// ベクターの素材（SVG）を直すアプリ（VectorCraft など。なければ、OS で決まっているアプリ）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vector_editor: Option<PathBuf>,
    /// 操作の記録を残す（書いていなければ残す）。
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    record_log: bool,
    /// AI がファイルを読み書きしてよいフォルダ。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    agent_folders: Vec<PathBuf>,
    /// MCP からこの画面を動かす。
    #[serde(default, skip_serializing_if = "is_false")]
    mcp_window: bool,
    /// 入稿用の PDF の CMYK に使った ICC プロファイル。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cmyk_icc: Option<PathBuf>,
    /// 利用状況を送ることへの同意。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage: Option<super::usage::Consent>,
    /// 起動したときに、アップデートを確かめる（書いていなければ確かめる）。
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    check_updates: bool,
    /// 画面の大きさ（%）。100 なら書かない。
    #[serde(default = "full_scale", skip_serializing_if = "is_full_scale")]
    ui_scale: u16,
    /// 立体の表示の照らし方。
    #[serde(default)]
    lighting: Lighting,
    /// 箱開け動画の動きのプリセット（どの案件でも使う）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    motion: Vec<MotionPreset>,
    /// 自分の型（型と寸法と紙に名前を付けたもの。どの案件でも使う）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shape: Vec<ShapePreset>,
    /// 手元の AI（Ollama）で、素材に名前とタグを付ける。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_ai: Option<super::local_ai::LocalAi>,
}

/// 自分の型。組み込みの型に、寸法と紙を決めて名前を付けたもの。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ShapePreset {
    pub name: String,
    /// 型（`Dims::sides` と同じ番号）。
    pub sides: usize,
    /// 寸法（mm）。使わない型のものも、そのまま残す。
    pub width: f32,
    pub depth: f32,
    pub height: f32,
    pub thickness: f32,
    #[serde(default)]
    pub bulge: f32,
    #[serde(default)]
    pub roof: f32,
    /// 差し込み箱のフラップの長さ（決めていないものは書かない）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glue_flap: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dust_flap: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuck_flap: Option<f32>,
    /// 持ち手つきピロー型の、持ち手の下の幅、上の幅、高さ（決めていないものは書かない）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_bottom: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_top: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_height: Option<f32>,
    /// ピロー型の、本体の上の辺の長さ（決めていなければ書かない）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_length: Option<f32>,
    /// 紙とコート（`Paper::key`、`Coat::key`）。
    #[serde(default)]
    pub paper: String,
    #[serde(default)]
    pub coat: String,
    /// 読み込んだ型（DXF）なら、そのファイルと読み方。ファイルは設定のフォルダの `dielines/` に写しを置く。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dieline: Option<DielinePreset>,
    /// ECMA の型なら、その番号（「A20.20.03.01」）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ecma: Option<String>,
}

/// 自分の型に残した、型の線のファイルと読み方。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct DielinePreset {
    /// 元のファイルの名前。
    pub name: String,
    /// 設定のフォルダの中での名前（`dielines/<印>.dxf`）。
    pub file: String,
    pub unit_mm: f32,
    #[serde(default)]
    pub mirror: bool,
    /// レイヤーの名前と、線の種類（`cut` など）。
    #[serde(default)]
    pub lines: std::collections::BTreeMap<String, String>,
    /// 角度を決めた折り線（動くパネルの番号を文字にしたもの → 度）。
    #[serde(default)]
    pub folds: std::collections::BTreeMap<String, f32>,
    /// 底にするパネルの中の点（型紙の座標、mm）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<[f32; 2]>,
    /// 手で決めたパネルの役割。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<RolePreset>,
    /// 線 1 本ごとに手で決めた種類（ファイルの中の線の番号を文字にしたもの → 種類）。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub paths: std::collections::BTreeMap<String, String>,
    /// 切り線と折り線が重なるところを、折り線にする。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crease_wins: bool,
}

/// 手で決めたパネルの役割（`face`、`flap`、`tuck`、`glue`）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct RolePreset {
    pub at: [f32; 2],
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<[f32; 2]>,
}

impl RolePreset {
    pub fn of(&(at, role): &([f32; 2], pakenoba_core::template::PanelRole)) -> RolePreset {
        let to = match role {
            pakenoba_core::template::PanelRole::Glue { to } => Some(to),
            _ => None,
        };
        RolePreset { at, role: role.key().to_owned(), to }
    }

    pub fn role(&self) -> Option<([f32; 2], pakenoba_core::template::PanelRole)> {
        use pakenoba_core::template::PanelRole;
        let role = match self.role.as_str() {
            "face" => PanelRole::Face,
            "flap" => PanelRole::Flap,
            "tuck" => PanelRole::Tuck,
            "glue" => PanelRole::Glue { to: self.to? },
            _ => return None,
        };
        Some((self.at, role))
    }
}

/// 箱開け動画の動きのプリセット。デザインを変えても、同じ見せ方で書き出すため。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct MotionPreset {
    pub name: String,
    /// 長さ（秒）。
    pub seconds: f32,
    /// 開けながら、少し回り込む。
    pub turn: bool,
    /// はじめの視点（ラジアン。横の回りと、見下ろす角度）。
    pub yaw: f32,
    pub pitch: f32,
    /// 大きさと背景（出力の設定の番号）。
    #[serde(default)]
    pub size: usize,
    #[serde(default)]
    pub background: usize,
}

/// 立体の表示の照らし方（景色、回し、明るさ）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Lighting {
    /// 景色の名前（`env::PRESETS` の `key`）。
    pub environment: String,
    /// 景色の回し（度）。
    pub turn: f32,
    /// 明るさ（段。+1 で 2 倍）。
    pub exposure: f32,
    /// 照明を箱に固定する（偽なら、照明は視点に付いてくる）。
    #[serde(skip_serializing_if = "is_false")]
    pub fixed_to_box: bool,
}

impl Default for Lighting {
    fn default() -> Self {
        Lighting { environment: "studio_soft".to_owned(), turn: 0.0, exposure: 0.0, fixed_to_box: false }
    }
}

fn yes() -> bool {
    true
}

fn full_scale() -> u16 {
    100
}

fn is_full_scale(v: &u16) -> bool {
    *v == 100
}

/// 選べる画面の大きさ（%）。
pub(super) const UI_SCALES: [u16; 8] = [70, 80, 90, 100, 110, 125, 150, 175];

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_true(v: &bool) -> bool {
    *v
}

pub(super) struct Settings {
    /// 書く場所。None なら覚えない（自動のテストのとき）。
    file: Option<PathBuf>,
    /// 読めなかったときは、書かない（読めなかったファイルを消さないため）。
    writable: bool,
    pub collections: Vec<Collection>,
    pub recent: Vec<PathBuf>,
    pub recent_assets: Vec<PathBuf>,
    pub editor: Option<PathBuf>,
    pub vector_editor: Option<PathBuf>,
    pub language: Option<String>,
    /// 操作の記録を残す（はじめは残す）。
    pub record_log: bool,
    /// AI（エージェントと MCP）がファイルを読み書きしてよいフォルダ。
    pub agent_folders: Vec<PathBuf>,
    /// 立体の表示の照らし方。
    pub lighting: Lighting,
    /// 箱開け動画の動きのプリセット。
    pub motions: Vec<MotionPreset>,
    pub shapes: Vec<ShapePreset>,
    pub local_ai: super::local_ai::LocalAi,
    /// MCP からこの画面を動かす（入れている間だけ、この PC の中だけの口を開く）。
    pub mcp_window: bool,
    /// 入稿用の PDF を CMYK にするときに、最後に選んだ ICC プロファイルのファイル。
    pub cmyk_icc: Option<PathBuf>,
    /// 利用状況を送ることへの同意と、自分についての答え。
    pub usage: super::usage::Consent,
    /// 起動したときに、アップデートを確かめる（はじめは確かめる）。
    pub check_updates: bool,
    /// 画面の大きさ（%。文字もボタンも欄も、まとめて縮める・広げる。OS の表示倍率に掛かる）。
    pub ui_scale: u16,
}

impl Settings {
    /// 覚えない（自動のテストのとき。使う人のフォルダに書かないため）。
    pub fn off() -> Settings {
        Settings { file: None, writable: false, collections: Vec::new(), recent: Vec::new(), recent_assets: Vec::new(), editor: None, vector_editor: None, language: None, record_log: true, agent_folders: Vec::new(), lighting: Lighting::default(), motions: Vec::new(), shapes: Vec::new(), local_ai: Default::default(), mcp_window: false, cmyk_icc: None, usage: Default::default(), check_updates: true, ui_scale: 100 }
    }

    /// 起動したときに読む。`file` がなければ、いつもの場所。
    pub fn load(file: Option<PathBuf>) -> Settings {
        let Some(file) = file.or_else(|| data_dir().map(|dir| dir.join("settings.toml"))) else { return Settings::off() };
        match fs::read_to_string(&file) {
            Ok(text) => match toml::from_str::<Stored>(&text) {
                Ok(stored) => Settings { file: Some(file), writable: true, collections: stored.collection, recent: stored.recent, recent_assets: stored.recent_assets, editor: stored.editor, vector_editor: stored.vector_editor, language: stored.language, record_log: stored.record_log, agent_folders: stored.agent_folders, lighting: stored.lighting, motions: stored.motion, shapes: stored.shape, local_ai: stored.local_ai.unwrap_or_default(), mcp_window: stored.mcp_window, cmyk_icc: stored.cmyk_icc, usage: stored.usage.unwrap_or_default(), check_updates: stored.check_updates, ui_scale: if UI_SCALES.contains(&stored.ui_scale) { stored.ui_scale } else { 100 } },
                Err(e) => {
                    eprintln!("Could not read the settings ({}); they will not be remembered this time: {e}", file.display());
                    Settings { file: Some(file), writable: false, collections: Vec::new(), recent: Vec::new(), recent_assets: Vec::new(), editor: None, vector_editor: None, language: None, record_log: true, agent_folders: Vec::new(), lighting: Lighting::default(), motions: Vec::new(), shapes: Vec::new(), local_ai: Default::default(), mcp_window: false, cmyk_icc: None, usage: Default::default(), check_updates: true, ui_scale: 100 }
                }
            },
            // まだない。
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings { file: Some(file), writable: true, collections: Vec::new(), recent: Vec::new(), recent_assets: Vec::new(), editor: None, vector_editor: None, language: None, record_log: true, agent_folders: Vec::new(), lighting: Lighting::default(), motions: Vec::new(), shapes: Vec::new(), local_ai: Default::default(), mcp_window: false, cmyk_icc: None, usage: Default::default(), check_updates: true, ui_scale: 100 },
            Err(e) => {
                eprintln!("Could not read the settings ({}); they will not be remembered this time: {e}", file.display());
                Settings { file: Some(file), writable: false, collections: Vec::new(), recent: Vec::new(), recent_assets: Vec::new(), editor: None, vector_editor: None, language: None, record_log: true, agent_folders: Vec::new(), lighting: Lighting::default(), motions: Vec::new(), shapes: Vec::new(), local_ai: Default::default(), mcp_window: false, cmyk_icc: None, usage: Default::default(), check_updates: true, ui_scale: 100 }
            }
        }
    }

    /// いまの設定を書く。書けなかったら、そのわけを返す。
    /// 設定のファイルのあるフォルダ（書けるときだけ）。
    pub fn folder(&self) -> Option<PathBuf> {
        self.file.as_ref().filter(|_| self.writable).and_then(|f| f.parent().map(Path::to_path_buf))
    }

    pub fn save(&self) -> Result<(), String> {
        let (Some(file), true) = (&self.file, self.writable) else { return Ok(()) };
        let text = toml::to_string(&Stored { recent: self.recent.clone(), recent_assets: self.recent_assets.clone(), collection: self.collections.clone(), editor: self.editor.clone(), vector_editor: self.vector_editor.clone(), language: self.language.clone(), record_log: self.record_log, agent_folders: self.agent_folders.clone(), lighting: self.lighting.clone(), motion: self.motions.clone(), shape: self.shapes.clone(), local_ai: (self.local_ai != Default::default()).then(|| self.local_ai.clone()), mcp_window: self.mcp_window, cmyk_icc: self.cmyk_icc.clone(), usage: (self.usage != Default::default()).then(|| self.usage.clone()), check_updates: self.check_updates, ui_scale: self.ui_scale }).map_err(|e| e.to_string())?;
        write_text(file, &format!("# PAKENOBA settings. The app rewrites this file.\n{text}")).map_err(|e| t!("Could not save the settings: {e}"))
    }

    /// 取り込んだ画像を、最近使ったものの先頭に入れる（20 件まで）。
    pub fn used_asset(&mut self, path: &Path) {
        let path = fs::canonicalize(path).map(|p| super::file::simplify(&p)).unwrap_or_else(|_| path.to_owned());
        self.recent_assets.retain(|p| *p != path);
        self.recent_assets.insert(0, path);
        self.recent_assets.truncate(RECENT_ASSETS);
    }

    /// フォルダを登録する。すでにあれば何もしない（false）。
    pub fn add(&mut self, path: PathBuf) -> bool {
        if self.collections.iter().any(|c| same_path(&c.path, &path)) {
            return false;
        }
        self.collections.push(Collection { path });
        true
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// 書きかけで落ちても壊れないように、別の名前で書いてから置き換える。
fn write_text(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = file.with_extension(format!("toml.tmp-{}", std::process::id()));
    let result = (|| {
        let mut out = fs::File::create(&temp)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()
    })();
    match result.and_then(|()| fs::rename(&temp, file)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pakenoba-settings-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 登録したフォルダを_次に起動したときも覚えている() {
        let dir = temp_dir("roundtrip");
        let file = dir.join("settings.toml");
        let mut settings = Settings::load(Some(file.clone()));
        assert!(settings.collections.is_empty());
        assert!(settings.add(dir.join("ロゴ集")));
        assert!(!settings.add(dir.join("ロゴ集")), "同じフォルダは二重に登録しない");
        settings.recent = vec![dir.join("箱.pknb")];
        for i in 0..25 {
            settings.used_asset(&dir.join(format!("絵{i}.png")));
        }
        settings.used_asset(&dir.join("絵3.png"));
        settings.save().unwrap();
        let again = Settings::load(Some(file));
        assert_eq!(again.recent, vec![dir.join("箱.pknb")]);
        assert_eq!(again.recent_assets.len(), 20);
        assert_eq!(again.recent_assets[0], dir.join("絵3.png"));
        assert_eq!(again.recent_assets[1], dir.join("絵24.png"));
        assert_eq!(again.collections, vec![Collection { path: dir.join("ロゴ集") }]);
        assert_eq!(again.collections[0].name(), "ロゴ集");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn 読めない設定は_上書きしない() {
        let dir = temp_dir("broken");
        let file = dir.join("settings.toml");
        fs::write(&file, "collection = 3 これは壊れている").unwrap();
        let mut settings = Settings::load(Some(file.clone()));
        assert!(settings.collections.is_empty());
        settings.add(dir.clone());
        settings.save().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "collection = 3 これは壊れている");
        fs::remove_dir_all(dir).unwrap();
    }
}
