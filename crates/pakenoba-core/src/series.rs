//! シリーズ（`.pknbs`）: いくつもの案件（`.pknb`）の束と、束に共通の表示データ。
//!
//! - 参照の向きは「シリーズ → 案件」と、案件の側の「入っているシリーズ」の印だけ。案件はほかの案件を参照しない。
//! - 案件への参照は、シリーズのファイルのある場所からの相対パス（区切りは `/`）。フォルダごと動かしても切れない。
//! - 表示データは、シリーズ → 案件 → バリエーションの順に受け継ぐ（下が上を上書きする）。
//! - 案件には、シリーズの表示データの写しと、写した日時を入れる。シリーズのファイルが見つからなくても、
//!   案件だけで開いて書き出せる。
//!
//! ファイルは、設定のテキスト（TOML）だけ。素材は持たない（小さく、読んで分かり、差分も見やすい）。

use std::path::{Component, Path, PathBuf};

use pakenoba_i18n::t;
use serde::{Deserialize, Serialize};

use crate::info::{InfoData, InfoField};
use crate::project::{InfoFieldEntry, info_entries, read_info};

/// シリーズのファイルの形式の名前と、版。
pub const SERIES_FORMAT: &str = "pakenoba-series";
pub const SERIES_VERSION: u32 = 1;
/// シリーズのファイルの拡張子。
pub const SERIES_EXTENSION: &str = "pknbs";

/// シリーズ。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Series {
    pub name: String,
    /// 入っている案件（シリーズのファイルのある場所からの相対パス、区切りは `/`）。
    pub members: Vec<String>,
    /// 束に共通の表示データ（事業者、問い合わせ先、共通の注意書き など）。
    pub info: InfoData,
}

/// 案件の側の「入っているシリーズ」の印と、シリーズの表示データの写し。
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesLink {
    /// シリーズのファイル（案件のファイルのある場所からの相対パス、区切りは `/`）。
    pub path: String,
    pub name: String,
    /// 写した日時（RFC 3339）。
    pub updated: String,
    /// シリーズの表示データの写し。
    pub info: InfoData,
}

#[derive(Serialize, Deserialize)]
struct SeriesFile {
    format: String,
    version: u32,
    #[serde(default)]
    name: String,
    #[serde(rename = "member", default, skip_serializing_if = "Vec::is_empty")]
    members: Vec<MemberEntry>,
    #[serde(rename = "info", default, skip_serializing_if = "Vec::is_empty")]
    info: Vec<InfoFieldEntry>,
}

#[derive(Serialize, Deserialize)]
struct MemberEntry {
    path: String,
}

/// 開いたシリーズと、開くときに直したもの。
#[derive(Debug)]
pub struct OpenedSeries {
    pub series: Series,
    pub problems: Vec<String>,
}

impl Series {
    /// テキストにする。
    pub fn to_text(&self) -> String {
        let file = SeriesFile { format: SERIES_FORMAT.to_owned(), version: SERIES_VERSION, name: self.name.clone(), members: self.members.iter().map(|p| MemberEntry { path: p.clone() }).collect(), info: info_entries(&self.info) };
        toml::to_string(&file).unwrap_or_default()
    }

    /// テキストから読む。
    pub fn from_text(text: &str) -> Result<OpenedSeries, String> {
        let file: SeriesFile = toml::from_str(text).map_err(|e| t!("This is not a series file PAKENOBA can read: {e}"))?;
        if file.format != SERIES_FORMAT {
            return Err(t!("This is not a PAKENOBA series file").to_owned());
        }
        if file.version > SERIES_VERSION {
            return Err(t!("This series file was made by a newer PAKENOBA (format {}). Update PAKENOBA to open it.", file.version));
        }
        let mut problems = Vec::new();
        let info = read_info(&file.info, &mut problems);
        let mut members: Vec<String> = Vec::new();
        for m in file.members {
            let path = m.path.replace('\\', "/");
            if path.trim().is_empty() || members.contains(&path) {
                continue;
            }
            members.push(path);
        }
        Ok(OpenedSeries { series: Series { name: file.name, members, info }, problems })
    }

    pub fn open(path: &Path) -> Result<OpenedSeries, String> {
        let text = std::fs::read_to_string(path).map_err(|e| t!("Could not read {}: {e}", path.display()))?;
        Series::from_text(&text)
    }

    /// 保存する（書いてから入れ替えるので、途中で止まっても前のファイルは残る）。
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = self.to_text();
        crate::project::replace_file(path, |file| {
            use std::io::Write;
            file.write_all(text.as_bytes()).map_err(crate::project::Error::Io)
        })
        .map_err(|e| t!("Could not save {}: {e}", path.display()))
    }

    /// 入っている案件の、ファイルの場所。
    pub fn member_file(&self, series_file: &Path, index: usize) -> Option<PathBuf> {
        Some(resolve(series_file.parent()?, self.members.get(index)?))
    }

    /// 案件を足す（もう入っていれば足さない）。足したら真。
    pub fn add_member(&mut self, series_file: &Path, project_file: &Path) -> bool {
        let Some(dir) = series_file.parent() else { return false };
        let rel = relative_path(dir, project_file);
        if self.index_of(series_file, project_file).is_some() {
            return false;
        }
        self.members.push(rel);
        true
    }

    /// 案件を外す。外したら真。
    pub fn remove_member(&mut self, series_file: &Path, project_file: &Path) -> bool {
        match self.index_of(series_file, project_file) {
            Some(i) => {
                self.members.remove(i);
                true
            }
            None => false,
        }
    }

    /// 案件の番号（同じファイルを指しているもの）。
    pub fn index_of(&self, series_file: &Path, project_file: &Path) -> Option<usize> {
        let target = normalize(project_file);
        (0..self.members.len()).find(|&i| self.member_file(series_file, i).is_some_and(|p| normalize(&p) == target))
    }

    /// 案件の側の印（いまの表示データの写しと、日時）。`project_file` は案件のファイル。
    pub fn link_for(&self, series_file: &Path, project_file: &Path, now: &str) -> SeriesLink {
        let dir = project_file.parent().unwrap_or(Path::new("."));
        SeriesLink { path: relative_path(dir, series_file), name: self.name.clone(), updated: now.to_owned(), info: self.info.clone() }
    }
}

impl SeriesLink {
    /// シリーズのファイルの場所（案件のファイルのある場所から）。
    pub fn file(&self, project_file: &Path) -> PathBuf {
        resolve(project_file.parent().unwrap_or(Path::new(".")), &self.path)
    }
}

/// 受け継いだ表示データ。シリーズの項目（案件に同じ名前の項目があれば、案件のもの）を先に、続けて案件だけの項目。
pub fn inherit(series: &InfoData, project: &InfoData) -> InfoData {
    let mut fields: Vec<InfoField> = series.fields.iter().map(|f| project.field(&f.key).cloned().unwrap_or_else(|| f.clone())).collect();
    fields.extend(project.fields.iter().filter(|f| series.field(&f.key).is_none()).cloned());
    InfoData { fields }
}

/// 項目がどこから来ているか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// シリーズの値（案件では変えていない）。
    Series,
    /// シリーズの項目を、案件で上書きしている。
    Overridden,
    /// 案件だけの項目。
    Project,
}

/// 項目がどこから来ているか（`series` がなければ、すべて案件）。
pub fn origin(series: Option<&InfoData>, project: &InfoData, key: &str) -> Origin {
    match (series.and_then(|s| s.field(key)), project.field(key)) {
        (Some(_), Some(_)) => Origin::Overridden,
        (Some(_), None) => Origin::Series,
        _ => Origin::Project,
    }
}

/// `to` を、フォルダ `from` からの相対パスにする（区切りは `/`）。ドライブが違うなど、相対にできなければ、そのまま。
pub fn relative_path(from: &Path, to: &Path) -> String {
    let (from, to) = (normalize(from), normalize(to));
    let a: Vec<Component> = from.components().collect();
    let b: Vec<Component> = to.components().collect();
    // ドライブやルートが違えば、相対にできない。
    if a.first() != b.first() {
        return to.to_string_lossy().replace('\\', "/");
    }
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".to_owned(); a.len() - common];
    parts.extend(b[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    if parts.is_empty() {
        return ".".to_owned();
    }
    parts.join("/")
}

/// 相対パス（`/` 区切り）を、フォルダ `base` から解いた場所にする。絶対パスなら、そのまま。
pub fn resolve(base: &Path, rel: &str) -> PathBuf {
    let path = Path::new(rel);
    if path.is_absolute() || rel.starts_with('/') || rel.chars().nth(1) == Some(':') {
        return PathBuf::from(rel);
    }
    let mut out = base.to_path_buf();
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    out
}

/// `.` と `..` を取り除いた形（ファイルが無くても使えるように、ファイルの仕組みには聞かない）。
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(c.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::info::FieldKind;

    fn field(key: &str, value: &str) -> InfoField {
        InfoField { key: key.into(), label: key.into(), value: value.into(), kind: FieldKind::Text, required: false }
    }

    #[test]
    fn 相対パスを作って解く() {
        let series = Path::new("/work/brand/series/speakers.pknbs");
        let project = Path::new("/work/brand/products/s/speaker-s.pknb");
        let rel = relative_path(series.parent().unwrap(), project);
        assert_eq!(rel, "../products/s/speaker-s.pknb");
        assert_eq!(resolve(series.parent().unwrap(), &rel), project);
        assert_eq!(relative_path(Path::new("/work/a"), Path::new("/work/a/b.pknb")), "b.pknb");
        assert_eq!(resolve(Path::new("/x"), "./y/../z.pknb"), Path::new("/x/z.pknb"));
        assert_eq!(resolve(Path::new("/x"), "C:/other/z.pknb"), Path::new("C:/other/z.pknb"));
    }

    #[test]
    fn シリーズを保存して開き_案件を足して外す() {
        let dir = std::env::temp_dir().join(format!("pakenoba-series-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("p")).unwrap();
        let file = dir.join("brand.pknbs");
        let mut series = Series { name: "スピーカー".into(), ..Default::default() };
        series.info.fields.push(field("maker", "株式会社パケノバ"));
        assert!(series.add_member(&file, &dir.join("p/s.pknb")));
        assert!(series.add_member(&file, &dir.join("p/m.pknb")));
        assert!(!series.add_member(&file, &dir.join("p/./s.pknb")), "同じファイルは 2 回入れない");
        assert_eq!(series.members, ["p/s.pknb", "p/m.pknb"]);
        series.save(&file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("format = \"pakenoba-series\"") && text.contains("[[member]]"), "{text}");
        let opened = Series::open(&file).unwrap();
        assert_eq!(opened.series, series);
        assert!(opened.problems.is_empty());
        let mut again = opened.series;
        assert!(again.remove_member(&file, &dir.join("p/m.pknb")));
        assert_eq!(again.members, ["p/s.pknb"]);
        // 案件の側の印。
        let link = again.link_for(&file, &dir.join("p/s.pknb"), "2026-11-28T14:00:00+09:00");
        assert_eq!(link.path, "../brand.pknbs");
        assert_eq!(link.file(&dir.join("p/s.pknb")), file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 新しい版や_ほかのファイルは読まない() {
        assert!(Series::from_text("format = \"pakenoba-series\"\nversion = 9\n").unwrap_err().contains('9'));
        assert!(Series::from_text("format = \"other\"\nversion = 1\n").is_err());
        assert!(Series::from_text("not toml [").is_err());
    }

    #[test]
    fn 表示データを受け継ぐ() {
        let series = InfoData { fields: vec![field("maker", "パケノバ"), field("contact", "support@example.com")] };
        let project = InfoData { fields: vec![field("model", "S-01"), field("contact", "s@example.com")] };
        let merged = inherit(&series, &project);
        assert_eq!(merged.fields.iter().map(|f| (f.key.as_str(), f.value.as_str())).collect::<Vec<_>>(), [("maker", "パケノバ"), ("contact", "s@example.com"), ("model", "S-01")]);
        assert_eq!(origin(Some(&series), &project, "maker"), Origin::Series);
        assert_eq!(origin(Some(&series), &project, "contact"), Origin::Overridden);
        assert_eq!(origin(Some(&series), &project, "model"), Origin::Project);
        assert_eq!(origin(None, &project, "contact"), Origin::Project);
    }
}
