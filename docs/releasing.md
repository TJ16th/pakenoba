# 配布の手順

- 作成日: 2026-11-25
- 関連: `.github/workflows/release.yml`、`.github/workflows/ci.yml`、`tools/make_release.ps1`、`crates/pakenoba-app/src/app/updates.rs`

## はじめに 1 回だけ

1. GitHub に公開リポジトリ `TJ16th/pakenoba` を作り、押す（別の名前にするなら、`updates.rs` の `REPO` と README のリンクも変える）。
2. リポジトリの Settings → Secrets and variables → Actions に、`APTABASE_APP_KEY`（Aptabase の App Key。`A-EU-…` か `A-US-…`）を入れる。入れなければ、利用状況を送らないビルドになる。
3. Settings → Actions → General で、Workflow permissions が「Read and write」になっているか確かめる（Releases に置くため）。

## 版を出すたびに

1. `Cargo.toml` の `[workspace.package]` の `version` を上げる（例: `0.1.0` → `0.2.0`）。
2. `docs/release-notes.md` の「この版の変わったところ」を書く。
3. コミットして押す。CI（テストと clippy）が通るのを待つ。
4. 版のタグを付けて押す: `git tag v0.2.0` → `git push origin v0.2.0`。
5. Actions の「Release」が、テスト、ビルド、ZIP と `SHA256SUMS.txt` の作成、Releases への公開をする（20〜30 分）。

タグと `Cargo.toml` の版がそろっていないと、Release は止まる。

### ベータ版

- 版を `0.3.0-beta.1` のようにし（`-alpha.N`、`-beta.N`、`-rc.N`）、同じ名前のタグ `v0.3.0-beta.1` を押す。Release は GitHub の「Pre-release」として置く。
- アプリ内のアップデート（craft-update）は、ベータ版を誰にも知らせない（ふつうの版だけを見る）。試す人には、Releases のページから ZIP を取ってもらう。
- ベータ版を使っている人には、同じ番号のふつうの版（`0.3.0`）が出たときに知らせが出る（`0.3.0-beta.1` より `0.3.0` が新しい）。
- 次のベータは `-beta.2`。ふつうの版にするときは `-beta.N` を外し、リリースノートからベータの断り書きを消す。

## 配布物の決まり

- ZIP の名前は `pakenoba-<版>-windows-x64-portable.zip`。中は 1 つのフォルダで、その直下に `pakenoba.exe`。アプリ内のアップデート（craft-update）は、この名前と `SHA256SUMS.txt` を Releases から探す。
- 版の名前（「パケノバについて」に出るもの）は `v<版>`。手元で `make_release.ps1`（`-Release` なし）で作ったものは `v<版> test<コミットの数>`。

## コード署名（あとで）

- 署名していない Windows の ZIP には、アップデートは「ダウンロードの場所」を出すだけ（その場での入れ替えは、署名したものだけ）。
- SignPath Foundation（オープンソース向けの無料の署名）に申し込む。条件は、ビルドが GitHub Actions で自動になっていること、二段階認証、過去のリリースが 1 回以上あること。「MIT または Apache-2.0」がデュアルライセンスの扱いにならないかは、申し込む前に確かめる。
- 署名の段階は、`release.yml` の「Build and package」と「Publish the release」の間に足す。

## 動画の形式

- 箱開けの動画は GIF と MP4（H.264）。MP4 は、Windows に入っている Media Foundation の H.264 の部品で書く（パケノバに符号化の部品は入れていない）。部品がない Windows（N エディションなど）では、MP4 は選べない。
