# AozoraEpub3_Lite

## 謝辞

本ツールは、[hmdev](https://github.com/hmdev) さんが開発した AozoraEpub3 と、[急急如律令](https://github.com/kyukyunyorituryo) さんによる改造版 AozoraEpub3 の成果に基づいています。

両開発者、および青空文庫・GlyphWiki など関連プロジェクトの関係者に感謝します。

青空文庫形式のテキストを EPUB 3 に変換する、Rust 製のコマンドラインツールです。

Java 版 [AozoraEpub3](https://github.com/kyukyunyorituryo/AozoraEpub3) のうち、ローカルファイルの変換に必要な機能を Rust で再実装しています。GUI や Web 小説の取得機能は持たず、TXT / ZIP / TXTZ / CBZ から EPUB を生成する処理に絞っています。

## 主な特徴

- TXT / ZIP / TXTZ / CBZ から EPUB 3 を生成
- 青空文庫の主な注記に対応（ルビ、縦中横、傍点、傍線、割り注、字下げ、見出し、改ページ、画像注記など）
- 注記タグは外から追加できる（`--config-dir` に `custom_chuki_tag.txt` を置くと既定の注記に加算。ライブラリは `AozoraConfig::load_tag_text`）
- 縦書き・横書きに対応
- 表紙、画像の回り込み、リサイズ・回転、単ページ画像の SVG 固定レイアウト化に対応
- GlyphWiki の 1 文字フォントを EPUB に埋め込み可能（濁点・半濁点合成用のフォントは実行ファイルに内蔵）
- Java ランタイム不要
- Windows / macOS / Linux の x64 / ARM64 向けリリースを用意

GUI、Web 小説の取得、RAR 入力は対象外です。

## ダウンロード

ビルド済みの実行ファイルは [Releases](https://github.com/Rumia-Channel/AozoraEpub3_Lite/releases) から入手できます。

配布 ZIP には実行ファイルだけでなく、変換に必要な注記定義ファイル、プリセット、EPUB テンプレートも含まれています。ZIP を展開し、中のファイル構成を保ったまま使用してください。濁点・半濁点用の標準外字フォントは実行ファイルに内蔵されているため、`gaiji/` には説明書 (`README.txt`) と調整スクリプト (`convert.pe`) のみ同梱し、1 文字フォントの TTF は付属しません。

macOS / Linux で実行権限が付いていない場合は、次のように設定します。

```sh
chmod +x AozoraEpub3_Lite
```

ソースからビルドする場合は Rust 1.85 以降が必要です（edition 2024）。

```sh
cargo build --release
```

既定では `embedded-gaiji` 機能が有効で、`assets/aozora/gaiji/` 以下の 1 文字フォント（濁点・半濁点合成用）が実行ファイルに埋め込まれます。フォントを内蔵しない軽量ビルドにする場合は機能を外します。

```sh
cargo build --release --no-default-features
```

`--no-default-features` のビルドでも、`gaiji/` ディレクトリの外部フォントとメモリ登録フォントはそのまま使えます。

生成される実行ファイルは `target/release/AozoraEpub3_Lite`、Windows では `target/release/AozoraEpub3_Lite.exe` です。

## まず使う

```text
AozoraEpub3_Lite [options] input_files(txt, zip, txtz, cbz)
```

最小の例:

```sh
AozoraEpub3_Lite 作品.txt
```

出力先を指定する場合:

```sh
AozoraEpub3_Lite -d out 作品.txt
```

`out` ディレクトリは事前に作成しておく必要があります。

横書きにする場合:

```sh
AozoraEpub3_Lite --horizontal 作品.txt
```

Kobo 向けのプリセットを使う場合:

```sh
AozoraEpub3_Lite --preset presets/kobo_touch.ini 作品.txt
```

外部 INI を使う場合は `-i` でも指定できます。

```sh
AozoraEpub3_Lite -i presets/reader.ini 作品.txt
```

`-i` / `--ini` と `--preset` は同時には指定できません。

### オプションは入力ファイルより前に指定する

Java 版との互換性のため、オプションの解釈は最初の入力ファイルで終了します。その後に続く引数はすべて入力ファイルとして扱われます。

```sh
# 正しい
AozoraEpub3_Lite --horizontal -d out 作品.txt

# --horizontal はオプションではなく入力ファイルとして扱われる
AozoraEpub3_Lite 作品.txt --horizontal
```

## 入力形式

| 拡張子 | 内容 |
|---|---|
| `.txt` | 青空文庫形式のプレーンテキスト。Shift_JIS / MS932 / UTF-8 を自動判定 |
| `.zip`, `.txtz` | テキストと画像をまとめた ZIP。複数のテキストが入っている場合は、テキストごとに EPUB を生成 |
| `.cbz` | 画像のみの ZIP。画像 1 枚を 1 ページとする EPUB を生成 |

拡張子が不明な場合でも、ZIP のマジックバイトを持つファイルは ZIP として判定します。

## 出力ファイル名

本文からタイトル・著者を取得できた場合、通常は次のような名前で出力します。

```text
[著者] タイトル.epub
```

`-of` を指定すると入力ファイル名をそのまま使います。

```sh
AozoraEpub3_Lite -of 作品.txt
# -> 作品.epub
```

`-d` を省略した場合は、入力ファイルと同じディレクトリに出力します。

## オプション

| オプション | 説明 |
|---|---|
| `-h`, `--help` | ヘルプを表示 |
| `-i <file>`, `--ini <file>` | 外部 INI を読み込む |
| `-t <index>` | タイトル・著者の取得方法を指定。`0`: タイトル→著者（既定）、`1`: 著者→タイトル、`2`: タイトル→著者（副題優先）、`3`: タイトルのみ、`4`: タイトル＋著者のみ、`5`: 取得しない |
| `-tf` | 入力ファイル名からタイトル・著者を決める |
| `-c <value>`, `--cover <value>` | 表紙を指定。`0`: 最初の挿絵、`1`: 入力ファイルと同名の画像、または画像ファイル名 |
| `-ext <ext>`, `--ext <ext>` | 出力拡張子を指定。既定は `.epub` |
| `-of`, `--of` | 出力ファイル名に入力ファイル名を使う |
| `-d <dir>`, `--dst <dir>` | 出力先ディレクトリを指定。ディレクトリは事前に作成しておく必要がある |
| `-enc <name>`, `--encoding <name>` | 入力文字コードを指定。`AUTO`（既定）、`MS932`、`UTF-8` など |
| `-hor`, `--horizontal` | 横書きにする |
| `--vertical` | 縦書きにする |
| `-device <name>`, `--device <name>` | 端末固有の出力処理を有効にする。現在は `kindle` を想定 |
| `--language <lang>` | EPUB の言語を指定。既定は `ja` |
| `--creator <name>` | 著者名を上書き |
| `--config-dir <dir>` | 注記定義ファイルなどを読むディレクトリを指定。複数回指定可能 |
| `--preset <file>` | プリセット INI を読み込む |
| `--compress` | 画像を圧縮する。透過を含まない PNG / WebP は JPEG に変換し、JPEG は小さくなる場合だけ再圧縮する。透過 PNG・GIF・アニメーションは変更しない（INI `ImageCompress`） |
| `--no-compress` | INI で圧縮が有効でも無効にする |
| `--jpeg-quality <1-100>` | JPEG 品質を指定。既定は 80（INI `JpegQuality`） |
| `--max-width <px>` | この幅を超える画像をアスペクト比を保って縮小（INI `ResizeW`/`ResizeNumW`。表紙にも適用） |
| `--max-height <px>` | この高さを超える画像をアスペクト比を保って縮小（INI `ResizeH`/`ResizeNumH`。表紙にも適用） |

`-i` / `--ini` と `--preset` は排他的です。

## 配布 ZIP のファイル構成

配布 ZIP は、Java 版 AozoraEpub3 と近い構成になっています。

```text
AozoraEpub3_Lite(.exe)
chuki_*.txt        # 青空文庫注記の変換定義
replace.txt        # 文字置換規則
gaiji/             # 外字用 1 文字フォントの配置場所（説明書と convert.pe のみ同梱。追加フォントは任意）
presets/*.ini      # 変換設定・端末別プリセット
template/          # EPUB テンプレート
README.md
LICENSE.txt
```

通常はこの構成のまま使えば、追加設定は不要です。

実行時には、まず実行ファイルと同じディレクトリにある `chuki_*.txt` や `gaiji/` などを参照します。横に無い場合は実行ファイルに埋め込まれた注記定義と外字フォントを使うため、開発中でも `assets/aozora/` や `gaiji/` のコピーは不要です。

別の定義ファイル一式を使いたい場合は `--config-dir` で明示できます。

## 設定ファイルとプリセット

配布 ZIP の `presets/` には `reader.ini` のほか、`kindle_pw.ini`、`kindle_fire.ini`、`kobo_touch.ini`、`kobo_glo.ini` などが入っています。

プリセットを使う場合:

```sh
AozoraEpub3_Lite --preset presets/kobo_touch.ini 作品.txt
```

主な設定項目:

- `Vertical`: 縦書き / 横書き
- `TitleType`: タイトル・著者の取得方法
- `PageBreak*`: 改ページ判定のしきい値
- `CoverPage` / `CoverPageToc`: 表紙ページの出力と目次への追加
- `TocPage` / `TocVertical`: 目次ページの出力と縦書き指定
- `NoIllust`: 挿絵を出力しない（表紙と外字画像は残ります）
- `PageMargin` / `BodyMargin` / `LineHeight` / `FontSize` / `BoldUseGothic` / `gothicUseBold`: 本文 CSS
- `CoverW` / `CoverH`: 表紙サイズ
- `FitImage`: 画像を表示領域に収めるかどうか
- `ImageFloatPage` / `ImageFloatBlock`: 画像の回り込み設定
- `SvgImage`: 単ページ画像を SVG 固定レイアウトにするかどうか

`-i` / `--preset` で読み込んだ INI はコマンドラインオプションより優先度が低く、
同じ項目を両方で指定した場合はコマンドラインが優先されます。

## 注記定義ファイル

`chuki_*.txt` には、青空文庫注記を XHTML に変換するための定義が入っています。字下げ、傍点、割り注、外字などの処理で使用します。

ソースツリーでは `assets/aozora/`、配布 ZIP では実行ファイルと同じディレクトリに置かれています。

## 外字フォント

濁点・半濁点合成用の標準 1 文字フォントは実行ファイルに内蔵されています（`embedded-gaiji` 機能、標準ビルドで有効）。`※［＃濁点付き平仮名え］` のような濁点外字は、フォントファイルを用意しなくても `DakutenType=2` の設定だけで EPUB に埋め込まれます。

それ以外の外字や、内蔵フォントを差し替えたい場合は、`gaiji/` に GlyphWiki 形式の 1 文字フォントを置きます。実行ファイルと同じディレクトリの `gaiji/`、または `--config-dir <dir>` の `<dir>/gaiji/` が参照され、同名クラスのフォントはこのファイルが内蔵分に優先します。ライブラリからは `AozoraConfig::register_gaiji_font_bytes` でメモリ上のバイト列を登録でき、これがファイル・内蔵の両方に優先します。

たとえば `u4e35.ttf` を用意すると、`※［＃U+4E35］` のような外字指定に対応できます。本文で実際に使われたフォントだけが EPUB 内の `item/gaiji/` に格納され、`item/style/text.css` に対応する `@font-face` が差し込まれます。

フォントは [GlyphWiki](http://glyphwiki.org/wiki/) から入手できます。ファイル名の規則や調整方法は `gaiji/README.txt` を参照してください。`--no-default-features` でビルドした場合は内蔵フォントが無いため、必要なフォントはこの `gaiji/` に置くか `register_gaiji_font_bytes` で登録してください。

## 生成される EPUB

生成する EPUB の内部構成はおおむね次のようになります。

```text
作品.epub
├── mimetype
├── META-INF/container.xml
└── item/
    ├── standard.opf
    ├── nav.xhtml
    ├── toc.ncx
    ├── xhtml/0001.xhtml ...
    ├── image/
    ├── style/
    └── gaiji/          # 外字フォントを使った場合のみ
```

`nav.xhtml` は EPUB 3 のナビゲーション、`toc.ncx` は EPUB 2 系リーダーとの互換用です。

## Rust ライブラリとして使う

変換処理は `aozora_epub3_lite` クレートとしても利用できます。

> [!IMPORTANT]
> **v0.1.x から v0.2.0 へ更新するライブラリ利用者へ:** `EpubAsset::data` は `Option<Vec<u8>>` から `Option<EpubEntryData>` に変わりました。アセットの生成は引き続き `EpubAsset::new` / `EpubAsset::lazy` を使えます。構造体リテラルでバイト列を渡す場合は `Some(EpubEntryData::Owned(bytes))` に変更してください。参照は従来どおり `data.as_deref()` で `Option<&[u8]>` として取得できます。`append_gaiji_assets` のエラー型を明示している場合は `std::io::Error` に変更してください。
>
> 標準外字フォントに外部ディレクトリは不要になりました。本文や扉の外字を通常の EPUB に入れるには、書き出し前に `book.embed_gaiji_fonts(&config)?` を呼びます。標準フォントをバイナリに含めたくない場合は `default-features = false` を指定してください。

```sh
cargo add aozora_epub3_lite --git https://github.com/Rumia-Channel/AozoraEpub3_Lite
```

または `Cargo.toml` に直接記述します。

```toml
[dependencies]
aozora_epub3_lite = { git = "https://github.com/Rumia-Channel/AozoraEpub3_Lite" }
```

ライブラリに標準外字フォントを含めない場合は、依存の指定に `default-features = false` を追加します。外部ファイルとメモリ登録は引き続き使えます。

単純な TXT → EPUB の例:

```rust
use std::fs::{self, File};

use aozora_epub3_lite::{
    AozoraConfig, EpubBook, EpubMetadata,
    aozora_text_to_xhtml_sections_with_config, decode_text,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = AozoraConfig {
        dakuten_type: 2, // 合成できない濁点・半濁点に外字フォントを使う
        ..AozoraConfig::default()
    };

    let bytes = fs::read("作品.txt")?;
    let text = decode_text(&bytes, None)?;
    let sections = aozora_text_to_xhtml_sections_with_config(&text, &config)?;

    let metadata = EpubMetadata::new("作品タイトル", "urn:uuid:example");
    let mut book = EpubBook::from_sections(metadata, sections).with_vertical(true);
    book.embed_gaiji_fonts(&config)?;

    book.write_to(File::create("作品.epub")?)?;
    Ok(())
}
```

この例は本文だけを扱う最小構成です。画像を含む入力では `Input`、`EpubAsset`、`image_references` などを組み合わせます。

主な公開 API:

- `AozoraConfig`: INI、注記定義、外字フォントなどの設定を読み込む。`load_gaiji_fonts` で `gaiji/` ディレクトリを走査し、`register_gaiji_font_bytes` でメモリ上のフォントを登録できる（優先順位: メモリ登録 > 外部ファイル > 内蔵フォント）
- `aozora_text_to_xhtml_sections*`: 青空文庫形式の本文を XHTML セクションへ変換する
- `EpubBook` / `EpubAsset`: EPUB を組み立てて書き出す
- `Input` / `FileSource`: TXT / ZIP / TXTZ / CBZ や独自の入力元を扱う
- `decode_text`: 入力文字コードを判定して `String` に変換する
- `BookMeta` / `TitleType`: タイトル・著者などのメタデータを推定する
- `EpubBook::embed_gaiji_fonts`: 保持している本文断片と選択済み表題マークアップが参照する外字フォントを、実際に使った分だけアセットへ追加する。ライブラリ利用側は書き出し前に呼ぶ（遅延セクションの分は `append_gaiji_assets` で断片ごとに収集する）

### ストリーミング出力

`EpubBook::write_to_stream` / `write_to_stream_with` は `Seek` を要求せず、同期の `Write` へ EPUB を出力する便宜 API です。

`EpubAsset::lazy` と `write_to_stream_with` を組み合わせると画像を 1 枚ずつ取得できます。ただし取得コールバックは 1 枚分のバイト列を返すため、大きな画像や非同期 HTTP 出力には、後述のチャンク API を使ってください。

```rust
book.write_to_stream_with(response_body, |epub_path| {
    let name = epub_path.strip_prefix("image/")?;
    input.read_image(name).ok().flatten()
})?;
```

入力側もローカル ZIP ではなくオブジェクトストレージなどから読みたい場合は、`FileSource` を実装して `Input::from_source` に渡せます。

挿絵の寸法を非同期ストレージから取得する場合は `pipeline::plan_assets` を使います。`AssetPlan::next_request` は元の画像パス・MIME 型・ローカル入力の場合の実パスを返し、画像バイトを読みません。寸法を `provide_dimensions` で渡してから次の画像へ進み、`next_request` が `None` を返したら `complete` で `CollectedAsset` と表紙パスを受け取ります。画像は 1 枚ずつ取得して寸法を読んだ後に解放でき、画素処理は書き出し時まで延期できます。

同期入力の `collect_assets` も同じプランを使うため、連番・重複参照・表紙選択・エラーの順序は共通です。同期の独自寸法プロバイダーには `AssetPlan::finish` を使えます。寸法不明は `provide_dimensions(None)` で表しますが、画像の読み取り失敗は別途呼び出し側で扱ってください。未完了プランの `complete`、寸法待ちのままの次の要求、要求なしの寸法登録はエラーになります。

### 入力・エントリ単位のチャンク処理

`EpubBook::stream_writer` は book の所有権を受け取り、全エントリの内容ではなく出力計画を保持します。`next_entry` で対象を選び、`begin_current` → `write_chunk` → `end_current` で 1 エントリを分割して書けます。静的エントリ・遅延 XHTML の描画には `render_current` を使い、最後に `finish` で ZIP を確定します。出力先が受け取るまで次の入力を読まない制御は呼び出し側で行ってください。

静的エントリや共有・内蔵フォントのバイト列をコピーせずに取り出したい場合は、`render_current` の代わりに `render_current_data` を使います。戻り値の `EpubEntryData` は `AsRef<[u8]>` なので、そのまま `write_chunk` に分割して渡せます。

本文も、`MetadataScanner` と `SectionStream` に行を順に渡すことで、既に処理した本文・XHTML を保持せず進められます。画像参照だけを集めた場合は `pipeline::plan_assets_from_references` を使えます。複数回読む入力の固定、非同期ストレージへの一時保存、キャンセル時の回収は呼び出し側の責務です。

画素処理は `AnimationTransform` の所有権を使う経路で既存バッファを再利用し、リサイズの中間領域を行単位に制限します。`source_rows` は増分復号した RGBA 行を受け取るため、大きな元画像の全画素配列を作らずにリサイズできます。画像形式の復号器によっては 1 フレーム分の画素が必要です。フレーム・透過・表示時間を省略してメモリを節約する実装にはしていません。

## Java 版 AozoraEpub3 との関係

このプロジェクトは、次の実装を参照・移植しています。

- [hmdev/AozoraEpub3](https://github.com/hmdev/AozoraEpub3)
- [kyukyunyorituryo/AozoraEpub3](https://github.com/kyukyunyorituryo/AozoraEpub3)

ローカル変換の出力について、21 件のテストフィクスチャのうち 18 件が Java 版と byte 一致しています。残る 3 件は、表題前の表紙画像のバッファ処理、注記を含む行のエスケープ挙動（Java 側の退行）、画像のみ EPUB の OPF です。

Java 版で、章名中の `※` の並びによって行が欠落するケースがあります。また `＜＜` / `＞＞` がルビとして解釈され行が欠落するケースがあります。これらの挙動は AozoraEpub3_Lite では意図的に再現していません。前者の詳細は [kyukyunyorituryo/AozoraEpub3#34](https://github.com/kyukyunyorituryo/AozoraEpub3/issues/34) を参照してください。

なお、Java 版 AozoraEpub3 の同梱 jar はビルド時点がリポジトリより古い場合があり、`test_chapter.txt` の変換が例外で終了することがあります。差分を取る場合はリポジトリの `src/` をビルドして参照実装にしてください。

## 対象外

AozoraEpub3_Lite では、次の機能は実装対象としていません。

- GUI
- Web 小説の取得・変換
- RAR 入力

## ライセンス

GNU General Public License v3.0 only（GPL-3.0-only）。詳細は [LICENSE.txt](LICENSE.txt) と [gpl.txt](gpl.txt) を参照してください。