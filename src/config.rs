use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(feature = "embedded-gaiji")]
include!(concat!(env!("OUT_DIR"), "/gaiji_fonts.rs"));

#[cfg(not(feature = "embedded-gaiji"))]
const BUILTIN_HAS_NON_DAKUTEN: bool = false;

pub(crate) enum GaijiFont<'a> {
    File(&'a Path),
    Memory(&'a str, &'a Arc<Vec<u8>>),
    #[cfg(feature = "embedded-gaiji")]
    Builtin(&'static str, &'static [u8]),
}

impl<'a> GaijiFont<'a> {
    pub(crate) fn file_name(&self) -> Option<&'a str> {
        match self {
            Self::File(path) => path.file_name()?.to_str(),
            Self::Memory(name, _) => Some(name),
            #[cfg(feature = "embedded-gaiji")]
            Self::Builtin(name, _) => Some(name),
        }
    }
}

/// An in-memory font registered with [`AozoraConfig::register_gaiji_font_bytes`].
#[derive(Clone)]
pub struct GaijiFontBytes {
    file_name: String,
    bytes: Arc<Vec<u8>>,
}

fn is_font_extension(extension: &str) -> bool {
    ["ttf", "ttc", "otf"]
        .iter()
        .any(|ext| extension.eq_ignore_ascii_case(ext))
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    InvalidIni { line: usize, message: String },
    InvalidPath(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "configuration I/O error: {error}"),
            Self::InvalidIni { line, message } => {
                write!(formatter, "invalid ini at line {line}: {message}")
            }
            Self::InvalidPath(path) => {
                write!(formatter, "configuration path is not a directory: {path}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<io::Error> for ConfigError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Java `text.vm` に流し込むスタイル設定。INI の `PageMargin` /
/// `BodyMargin` / `PageMarginUnit` / `BodyMarginUnit` / `LineHeight` /
/// `FontSize` / `BoldUseGothic` / `gothicUseBold` に対応する。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StyleSettings {
    /// `@page` の margin (4 値、単位込み)。
    pub page_margin: [String; 4],
    /// `html.vrtl` / `html.hltr` の margin (4 値、単位込み)。
    pub body_margin: [String; 4],
    /// `body` の line-height。Java は `Float.toString` で出力する。
    pub line_height: String,
    /// `body` の font-size (%)。
    pub font_size: i32,
    /// `BoldUseGothic`: 太字にゴシック体を併用する。
    pub bold_use_gothic: bool,
    /// `gothicUseBold`: ゴシック体を太字にする (Java 側のキーは小文字始まり)。
    pub gothic_use_bold: bool,
}

impl Default for StyleSettings {
    fn default() -> Self {
        Self {
            page_margin: [
                "0".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
            ],
            body_margin: [
                "0".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
            ],
            line_height: "1.8".to_owned(),
            font_size: 100,
            bold_use_gothic: false,
            gothic_use_bold: false,
        }
    }
}

impl StyleSettings {
    /// Java `AozoraEpub3.java` と同じ解釈で INI から読む。4 値でない
    /// `PageMargin` / `BodyMargin` は単位なしの既定値 `0 0 0 0` になる。
    pub fn from_ini(ini: &IniSettings) -> Self {
        let margin = |key: &str, unit_key: &str| {
            let Some(value) = ini.get(key) else {
                return [
                    "0".to_owned(),
                    "0".to_owned(),
                    "0".to_owned(),
                    "0".to_owned(),
                ];
            };
            let parts = value.split(',').collect::<Vec<_>>();
            if parts.len() != 4 {
                return [
                    "0".to_owned(),
                    "0".to_owned(),
                    "0".to_owned(),
                    "0".to_owned(),
                ];
            }
            // Java: PageMarginUnit が "0" なら em、それ以外 (未指定含む) は %。
            let unit = if ini.get(unit_key) == Some("0") {
                "em"
            } else {
                "%"
            };
            let mut values = [
                "0".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
                "0".to_owned(),
            ];
            for (index, part) in parts.iter().enumerate() {
                values[index] = format!("{}{unit}", part.trim());
            }
            values
        };
        let line_height = ini
            .get("LineHeight")
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .unwrap_or(1.8);
        let font_size = ini
            .get("FontSize")
            .and_then(|value| value.trim().parse::<i32>().ok())
            .unwrap_or(100);
        Self {
            page_margin: margin("PageMargin", "PageMarginUnit"),
            body_margin: margin("BodyMargin", "BodyMarginUnit"),
            // Java Float.toString は常に小数点を含む ("2" ではなく "2.0")。
            line_height: format!("{line_height:?}"),
            font_size,
            bold_use_gothic: ini.get_bool("BoldUseGothic").unwrap_or(false),
            gothic_use_bold: ini.get_bool("gothicUseBold").unwrap_or(false),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IniSettings {
    values: BTreeMap<String, String>,
}

impl IniSettings {
    pub fn parse(input: &str) -> Result<Self, ConfigError> {
        let mut values = BTreeMap::new();
        let mut section = None;

        for (line_index, line) in input.lines().enumerate() {
            let line_number = line_index + 1;
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            if trimmed.starts_with('[') {
                let section_name = trimmed
                    .strip_prefix('[')
                    .and_then(|value| value.strip_suffix(']'));
                let Some(section_name) = section_name
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                else {
                    return Err(ConfigError::InvalidIni {
                        line: line_number,
                        message: "section name is empty or not closed".to_owned(),
                    });
                };
                section = Some(section_name.to_owned());
                continue;
            }

            let Some((key, value)) = trimmed.split_once('=') else {
                return Err(ConfigError::InvalidIni {
                    line: line_number,
                    message: "expected key=value".to_owned(),
                });
            };
            let key = key.trim();
            if key.is_empty() {
                return Err(ConfigError::InvalidIni {
                    line: line_number,
                    message: "key is empty".to_owned(),
                });
            }
            let key = match &section {
                Some(section) => format!("{section}.{key}"),
                None => key.to_owned(),
            };
            values.insert(key, decode_unicode_escapes(value.trim()));
        }

        Ok(Self { values })
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Self::parse(&fs::read_to_string(path)?)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get(key)?.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        }
    }

    /// Inserts or replaces a key, used by the CLI to let explicit flags win
    /// over values loaded from an external INI.
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.values.insert(key.to_owned(), value.into());
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }
}

fn decode_unicode_escapes(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        if character != '\\' || chars.peek().map(|(_, value)| *value) != Some('u') {
            output.push(character);
            continue;
        }
        let escape_start = index;
        chars.next();
        let mut digits = String::new();
        let mut valid = true;
        for _ in 0..4 {
            match chars.next() {
                Some((_, digit)) if digit.is_ascii_hexdigit() => digits.push(digit),
                _ => {
                    valid = false;
                    break;
                }
            }
        }
        if valid
            && let Ok(codepoint) = u32::from_str_radix(&digits, 16)
            && let Some(decoded) = char::from_u32(codepoint)
        {
            output.push(decoded);
        } else {
            output.push_str(&value[escape_start..]);
            break;
        }
    }
    output
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SuffixNoteRule {
    pub start: String,
    pub end: String,
}

#[derive(Clone)]
pub struct AozoraConfig {
    pub ini: IniSettings,
    pub inline_notes: BTreeMap<String, String>,
    pub suffix_notes: BTreeMap<String, SuffixNoteRule>,
    pub gaiji: BTreeMap<String, String>,
    pub gaiji_alternatives: BTreeMap<String, String>,
    /// 画像ファイル（正規化パス）→ alt の最終値（Java imageAltMap 相当）
    pub image_alt_map: HashMap<String, String>,
    /// Explicit file overrides keyed by lowercase GlyphWiki class names.
    pub gaiji_fonts: BTreeMap<String, PathBuf>,
    /// Explicit in-memory overrides. Register via `register_gaiji_font_bytes`.
    pub gaiji_font_bytes: BTreeMap<String, GaijiFontBytes>,
    pub latin_replacements: BTreeMap<String, String>,
    pub character_replacements: BTreeMap<String, String>,
    pub block_open_tags: BTreeMap<String, String>,
    pub block_close_tags: BTreeMap<String, String>,
    pub block_inline_tags: BTreeMap<String, (String, String)>,
    pub block_single_tags: BTreeMap<String, String>,
    pub page_break_notes: BTreeSet<String>,
    pub page_middle_notes: BTreeSet<String>,
    pub page_bottom_notes: BTreeSet<String>,
    pub comment_print: bool,
    pub comment_convert: bool,
    pub title_page_write: bool,
    pub title_page_type: usize,
    pub split_page_breaks: bool,
    pub remove_empty_line: usize,
    pub max_empty_line: usize,
    pub force_indent: bool,
    pub force_page_break: bool,
    pub force_page_break_size: usize,
    pub force_page_break_empty_line: usize,
    pub force_page_break_empty_size: usize,
    pub force_page_break_chapter_level: usize,
    pub force_page_break_chapter_size: usize,
    pub auto_yoko: bool,
    pub auto_yoko_num1: bool,
    pub auto_yoko_num3: bool,
    pub auto_yoko_eq1: bool,
    pub auto_yoko_eq3: bool,
    pub dakuten_type: u8,
    pub print_ivs_bmp: bool,
    pub print_ivs_ssp: bool,
    pub vertical: bool,
    /// `TocPage` INI: spine に nav.xhtml を入れて目次を可視ページ化 (Java 既定 false)。
    pub toc_page: bool,
    /// `NavNest` INI: nav.xhtml の `<ol>` を章レベルでネスト (Java 既定 false)。
    pub nav_nest: bool,
    /// `NcxNest` INI: toc.ncx の navPoint を章レベルでネスト (Java 既定 false)。
    pub ncx_nest: bool,
    /// `TitleToc` INI: 表題を目次に含める (Java BookInfo 既定 true、CLI は INI 無記載で false)。
    pub title_toc: bool,
    /// `CoverPage` INI key: 表紙ページを出力する (Java 既定 false)。
    pub cover_page: bool,
    /// `CoverPageToc` INI key: 目次に表紙への項目を追加する。
    pub cover_page_toc: bool,
    /// `NoIllust` INI key: 挿絵を出力しない (表紙と外字画像は残る)。
    pub no_illust: bool,
    /// `TocVertical` INI key: 目次ページを縦書きにする。
    pub toc_vertical: bool,
    /// `ChapterExclude` INI key: 目次ページ内の自動抽出見出しを除外する。
    pub chapter_exclude: bool,
    /// `ChapterUseNextLine` INI key: 見出しの次の行を章名に繋げる。
    pub chapter_use_next_line: bool,
    /// `ChapterName` INI key: 数字を含まない章名 (プロローグ等) を抽出する。
    pub chapter_name_auto: bool,
    /// `ChapterNumOnly` INI key: 数字のみの行を抽出する。
    pub chapter_num_only: bool,
    /// `ChapterNumTitle` INI key: 数字+区切り+見出しを抽出する。
    pub chapter_num_title: bool,
    /// `ChapterNumParen` INI key: 括弧内数字のみの行を抽出する。
    pub chapter_num_paren: bool,
    /// `ChapterNumParenTitle` INI key: 括弧内数字+見出しを抽出する。
    pub chapter_num_paren_title: bool,
    /// 章検出 `ChapterSection`: 改ページ後の先頭行を章にする (Java: キー無記載で true)。
    pub chapter_section: bool,
    /// 章検出 `ChapterH/H1/H2/H3`: 見出し注記を章にする (Java 既定 false)。
    pub chapter_h: bool,
    pub chapter_h1: bool,
    pub chapter_h2: bool,
    pub chapter_h3: bool,
    /// 章検出 `SameLineChapter`: `同行見出し` 系も章にする (Java 既定 false)。
    pub same_line_chapter: bool,
    /// `SpaceHyphenation` INI: 行内の単独全角スペースの禁則調整。
    /// 0=なし, 1=`<span class="fullsp"> </span>`, 2=U+2000×2 (Java 既定 0)。
    pub space_hyphenation: u8,
}

impl Default for AozoraConfig {
    fn default() -> Self {
        let mut config = Self {
            ini: IniSettings::default(),
            inline_notes: BTreeMap::from([
                ("傍点".to_owned(), "<span class=\"em-sesame\">".to_owned()),
                ("傍点終わり".to_owned(), "</span>".to_owned()),
                ("太字".to_owned(), "<span class=\"bold\">".to_owned()),
                ("太字終わり".to_owned(), "</span>".to_owned()),
                ("斜体".to_owned(), "<span class=\"italic\">".to_owned()),
                ("斜体終わり".to_owned(), "</span>".to_owned()),
                ("ゴシック体".to_owned(), "<span class=\"gfont\">".to_owned()),
                ("ゴシック体終わり".to_owned(), "</span>".to_owned()),
                ("縦中横".to_owned(), "<span class=\"tcy\">".to_owned()),
                ("縦中横終わり".to_owned(), "</span>".to_owned()),
                ("割り注".to_owned(), "<span class=\"wrc\">".to_owned()),
                (
                    "ここから割り注".to_owned(),
                    "<span class=\"wrc\">".to_owned(),
                ),
                ("割り注終わり".to_owned(), "</span>".to_owned()),
                ("ここで割り注終わり".to_owned(), "</span>".to_owned()),
                ("見出し終わり".to_owned(), String::new()),
                ("大見出し終わり".to_owned(), String::new()),
                ("中見出し終わり".to_owned(), String::new()),
                ("小見出し終わり".to_owned(), String::new()),
                ("改行".to_owned(), "<br/>".to_owned()),
                ("行右小書き".to_owned(), "<span class=\"super\">".to_owned()),
                (
                    "上付き小文字".to_owned(),
                    "<span class=\"super\">".to_owned(),
                ),
                ("行右小書き終わり".to_owned(), "</span>".to_owned()),
                ("上付き小文字終わり".to_owned(), "</span>".to_owned()),
                ("行左小書き".to_owned(), "<span class=\"sub\">".to_owned()),
                ("下付き小文字".to_owned(), "<span class=\"sub\">".to_owned()),
                ("行左小書き終わり".to_owned(), "</span>".to_owned()),
                ("下付き小文字終わり".to_owned(), "</span>".to_owned()),
                ("小書き".to_owned(), "<span class=\"kogaki\">".to_owned()),
                ("小書き終わり".to_owned(), "</span>".to_owned()),
            ]),
            suffix_notes: BTreeMap::new(),
            gaiji: BTreeMap::from([
                ("始め二重山括弧".to_owned(), "《".to_owned()),
                ("終わり二重山括弧".to_owned(), "》".to_owned()),
                ("始め角括弧".to_owned(), "［".to_owned()),
                ("終わり角括弧".to_owned(), "］".to_owned()),
                ("始め亀甲括弧".to_owned(), "〔".to_owned()),
                ("終わり亀甲括弧".to_owned(), "〕".to_owned()),
                ("縦線".to_owned(), "｜".to_owned()),
                ("井げた".to_owned(), "＃".to_owned()),
                ("米印".to_owned(), "※".to_owned()),
                ("くの字点".to_owned(), "／＼".to_owned()),
                ("くの字点（濁点付き）".to_owned(), "／″＼".to_owned()),
            ]),
            gaiji_alternatives: BTreeMap::new(),
            image_alt_map: HashMap::new(),
            gaiji_fonts: BTreeMap::new(),
            gaiji_font_bytes: BTreeMap::new(),
            latin_replacements: BTreeMap::new(),
            character_replacements: BTreeMap::new(),
            block_open_tags: BTreeMap::from([(
                "ここから地付き".to_owned(),
                "<div class=\"btm\">".to_owned(),
            )]),
            block_close_tags: BTreeMap::from([
                ("ここで地付き終わり".to_owned(), "</div>".to_owned()),
                ("ここで地付き終り".to_owned(), "</div>".to_owned()),
            ]),
            block_inline_tags: BTreeMap::from([(
                "３字下げ".to_owned(),
                ("<div class=\"mt3\">".to_owned(), "</div>".to_owned()),
            )]),
            // Java の chuki_tag.txt でタグ列が空の注記 (ページの左右中央 等) は
            // ブロック注記ではないため、ここには入れない (入れると noBr になり
            // `<p>` が落ちる)。読み込む資産側が正で、この既定は資産が無い場合用。
            block_single_tags: BTreeMap::from([
                ("空行".to_owned(), "<p><br/></p>".to_owned()),
                ("区切り線".to_owned(), "<hr/>".to_owned()),
            ]),
            page_break_notes: BTreeSet::from([
                "改丁".to_owned(),
                "改ページ".to_owned(),
                "改頁".to_owned(),
                "改段".to_owned(),
                "本文終わり".to_owned(),
                "ページの左右中央".to_owned(),
                "ページの左右中央に".to_owned(),
                "ページの左右中央から".to_owned(),
                "ページの天地左右中央".to_owned(),
                "ページの天地左右中央に".to_owned(),
                "改丁、ページの左右中央".to_owned(),
                "改丁、ページの左右中央に".to_owned(),
                "改ページ、ページの左右中央".to_owned(),
                "改ページ、ページの左右中央に".to_owned(),
                "ページ左".to_owned(),
                "ページの左".to_owned(),
                "ページ左寄せ".to_owned(),
                "ページの左寄せ".to_owned(),
            ]),
            page_middle_notes: BTreeSet::from([
                "ページの左右中央".to_owned(),
                "ページの左右中央に".to_owned(),
                "ページの左右中央から".to_owned(),
                "ページの天地左右中央".to_owned(),
                "ページの天地左右中央に".to_owned(),
                "改丁、ページの左右中央".to_owned(),
                "改丁、ページの左右中央に".to_owned(),
                "改ページ、ページの左右中央".to_owned(),
                "改ページ、ページの左右中央に".to_owned(),
            ]),
            page_bottom_notes: BTreeSet::from([
                "ページ左".to_owned(),
                "ページの左".to_owned(),
                "ページ左寄せ".to_owned(),
                "ページの左寄せ".to_owned(),
            ]),
            comment_print: false,
            comment_convert: false,
            title_page_write: false,
            title_page_type: 0,
            split_page_breaks: true,
            remove_empty_line: 0,
            max_empty_line: 0,
            force_indent: false,
            force_page_break: false,
            force_page_break_size: 0,
            force_page_break_empty_line: 0,
            force_page_break_empty_size: 0,
            force_page_break_chapter_level: 0,
            force_page_break_chapter_size: 0,
            auto_yoko: true,
            auto_yoko_num1: true,
            auto_yoko_num3: true,
            auto_yoko_eq1: true,
            auto_yoko_eq3: true,
            dakuten_type: 1,
            print_ivs_bmp: false,
            print_ivs_ssp: true,
            vertical: true,
            toc_page: false,
            nav_nest: false,
            ncx_nest: false,
            title_toc: true,
            cover_page: false,
            cover_page_toc: false,
            no_illust: false,
            toc_vertical: false,
            chapter_exclude: false,
            chapter_use_next_line: false,
            chapter_name_auto: false,
            chapter_num_only: false,
            chapter_num_title: false,
            chapter_num_paren: false,
            chapter_num_paren_title: false,
            chapter_section: true,
            chapter_h: false,
            chapter_h1: false,
            chapter_h2: false,
            chapter_h3: false,
            same_line_chapter: false,
            space_hyphenation: 0,
        };
        config.load_tag_text(include_str!("../assets/aozora/chuki_tag.txt"));
        config.load_suffix_text(include_str!("../assets/aozora/chuki_tag_suf.txt"));
        config.load_utf_text(include_str!("../assets/aozora/chuki_utf.txt"));
        config.load_ivs_text(include_str!("../assets/aozora/chuki_ivs.txt"));
        config.load_alt_text(include_str!("../assets/aozora/chuki_alt.txt"));
        config.load_latin_text(include_str!("../assets/aozora/chuki_latin.txt"));
        // replace.txt is an optional user override, loaded only when the file
        // is present next to the executable or in a --config-dir. The bundled
        // file ships as replace_sample.txt (inert), matching the reference
        // distribution, so `-i preset.ini` alone does not change characters.
        config
    }
}

impl AozoraConfig {
    pub fn from_ini(ini: IniSettings) -> Self {
        let get_usize = |key: &str| ini.get(key).and_then(|value| value.parse::<usize>().ok());
        let split_page_breaks = ini.get_bool("PageBreak").unwrap_or(false);
        let remove_empty_line = get_usize("RemoveEmptyLine").unwrap_or(0);
        let max_empty_line = get_usize("MaxEmptyLine").unwrap_or(0);
        let force_indent = ini.get_bool("ForceIndent").unwrap_or(false);
        let force_page_break_empty_line =
            if split_page_breaks && ini.get_bool("PageBreakEmpty").unwrap_or(false) {
                get_usize("PageBreakEmptyLine").unwrap_or(0)
            } else {
                0
            };
        let force_page_break_empty_size = get_usize("PageBreakEmptySize")
            .unwrap_or(0)
            .saturating_mul(1024);
        let force_page_break_chapter_level =
            if split_page_breaks && ini.get_bool("PageBreakChapter").unwrap_or(false) {
                1
            } else {
                0
            };
        let force_page_break_chapter_size = get_usize("PageBreakChapterSize")
            .unwrap_or(0)
            .saturating_mul(1024);
        let force_page_break_size = if split_page_breaks {
            get_usize("PageBreakSize").unwrap_or(0).saturating_mul(1024)
        } else {
            0
        };
        let force_page_break = force_page_break_size > 0
            || (force_page_break_empty_line > 0 && force_page_break_empty_size > 0)
            || (force_page_break_chapter_level > 0 && force_page_break_chapter_size > 0);
        let comment_print = ini.get_bool("CommentPrint").unwrap_or(false);
        let comment_convert = ini.get_bool("CommentConvert").unwrap_or(false);
        let title_page_write = ini.get_bool("TitlePageWrite").unwrap_or(false);
        let title_page_type = get_usize("TitlePage")
            .filter(|value| *value <= 2)
            .unwrap_or(0);
        let auto_yoko = ini.get_bool("AutoYoko").unwrap_or(false);
        let auto_yoko_num1 = ini.get_bool("AutoYokoNum1").unwrap_or(false);
        let auto_yoko_num3 = ini.get_bool("AutoYokoNum3").unwrap_or(false);
        let auto_yoko_eq1 = ini.get_bool("AutoYokoEQ1").unwrap_or(false);
        // Java は `autoYokoEQ3` をフィールド既定 true で持ち、setAutoYoko でも
        // CLI からも変更しない（対応する INI キーが存在しない）。3文字の `!?`
        // 縦中横は常に有効なので、既定を true にする。
        let auto_yoko_eq3 = ini.get_bool("AutoYokoEQ3").unwrap_or(true);
        let dakuten_type = ini
            .get("DakutenType")
            .and_then(|value| value.parse::<u8>().ok())
            .filter(|value| *value <= 2)
            .unwrap_or(0);
        let print_ivs_bmp = ini.get_bool("IvsBMP").unwrap_or(false);
        let print_ivs_ssp = ini.get_bool("IvsSSP").unwrap_or(false);
        let vertical = ini.get_bool("Vertical").unwrap_or(true);
        let toc_page = ini.get_bool("TocPage").unwrap_or(false);
        let nav_nest = ini.get_bool("NavNest").unwrap_or(false);
        let ncx_nest = ini.get_bool("NcxNest").unwrap_or(false);
        let title_toc = ini.get_bool("TitleToc").unwrap_or(false);
        let cover_page = ini.get_bool("CoverPage").unwrap_or(false);
        let cover_page_toc = ini.get_bool("CoverPageToc").unwrap_or(false);
        let no_illust = ini.get_bool("NoIllust").unwrap_or(false);
        let toc_vertical = ini.get_bool("TocVertical").unwrap_or(false);
        let chapter_exclude = ini.get_bool("ChapterExclude").unwrap_or(false);
        let chapter_use_next_line = ini.get_bool("ChapterUseNextLine").unwrap_or(false);
        let chapter_name_auto = ini.get_bool("ChapterName").unwrap_or(false);
        let chapter_num_only = ini.get_bool("ChapterNumOnly").unwrap_or(false);
        let chapter_num_title = ini.get_bool("ChapterNumTitle").unwrap_or(false);
        let chapter_num_paren = ini.get_bool("ChapterNumParen").unwrap_or(false);
        let chapter_num_paren_title = ini.get_bool("ChapterNumParenTitle").unwrap_or(false);
        // Java: ChapterSection はキー無記載で true、値があれば "1" のみ true。
        let chapter_section = match ini.get("ChapterSection") {
            None => true,
            Some(value) => value == "1",
        };
        let chapter_h = ini.get_bool("ChapterH").unwrap_or(false);
        let chapter_h1 = ini.get_bool("ChapterH1").unwrap_or(false);
        let chapter_h2 = ini.get_bool("ChapterH2").unwrap_or(false);
        let chapter_h3 = ini.get_bool("ChapterH3").unwrap_or(false);
        let same_line_chapter = ini.get_bool("SameLineChapter").unwrap_or(false);
        let space_hyphenation = ini
            .get("SpaceHyphenation")
            .and_then(|value| value.parse::<u8>().ok())
            .filter(|value| *value <= 2)
            .unwrap_or(0);
        Self {
            ini,
            split_page_breaks,
            remove_empty_line,
            max_empty_line,
            force_indent,
            force_page_break,
            force_page_break_size,
            force_page_break_empty_line,
            force_page_break_empty_size,
            force_page_break_chapter_level,
            force_page_break_chapter_size,
            comment_print,
            title_page_write,
            title_page_type,
            auto_yoko,
            comment_convert,
            auto_yoko_num1,
            auto_yoko_num3,
            auto_yoko_eq1,
            auto_yoko_eq3,
            dakuten_type,
            print_ivs_bmp,
            print_ivs_ssp,
            vertical,
            toc_page,
            nav_nest,
            ncx_nest,
            title_toc,
            cover_page,
            cover_page_toc,
            no_illust,
            toc_vertical,
            chapter_exclude,
            chapter_use_next_line,
            chapter_name_auto,
            chapter_num_only,
            chapter_num_title,
            chapter_num_paren,
            chapter_num_paren_title,
            chapter_section,
            chapter_h,
            chapter_h1,
            chapter_h2,
            chapter_h3,
            same_line_chapter,
            space_hyphenation,
            ..Self::default()
        }
    }
    pub fn load(
        config_dir: Option<&Path>,
        preset_path: Option<&Path>,
    ) -> Result<Self, ConfigError> {
        match config_dir {
            Some(directory) => Self::load_from_dirs(&[directory], preset_path),
            None => Self::load_from_dirs(&[], preset_path),
        }
    }

    pub fn load_from_dirs(
        config_dirs: &[&Path],
        preset_path: Option<&Path>,
    ) -> Result<Self, ConfigError> {
        let mut config = match preset_path {
            Some(path) => Self::from_ini(IniSettings::load(path)?),
            None => Self::default(),
        };
        for directory in config_dirs {
            config.load_directory(directory)?;
        }
        Ok(config)
    }

    fn load_directory(&mut self, directory: &Path) -> Result<(), ConfigError> {
        if !directory.is_dir() {
            return Err(ConfigError::InvalidPath(directory.display().to_string()));
        }
        self.load_optional_file(directory.join("chuki_tag.txt"), Self::load_tag_text)?;
        self.load_optional_file(directory.join("custom_chuki_tag.txt"), Self::load_tag_text)?;
        self.load_optional_file(directory.join("chuki_tag_suf.txt"), Self::load_suffix_text)?;
        self.load_optional_file(directory.join("chuki_utf.txt"), Self::load_utf_text)?;
        self.load_optional_file(directory.join("chuki_ivs.txt"), Self::load_ivs_text)?;
        self.load_optional_file(directory.join("chuki_alt.txt"), Self::load_alt_text)?;
        self.load_optional_file(directory.join("chuki_latin.txt"), Self::load_latin_text)?;
        self.load_optional_file(directory.join("replace.txt"), Self::load_replace_text)?;
        self.load_gaiji_fonts(&directory.join("gaiji"))?;
        Ok(())
    }

    /// Registers fonts in `directory` and its subdirectories without reading
    /// their bytes. First directory wins on duplicates, as in `load_from_dirs`.
    pub fn load_gaiji_fonts(&mut self, directory: &Path) -> Result<(), ConfigError> {
        if !directory.is_dir() {
            return Ok(());
        }
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                self.load_gaiji_fonts(&path)?;
                continue;
            }
            let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
                continue;
            };
            if !is_font_extension(extension) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            let class_name = stem.to_ascii_lowercase();
            self.gaiji_fonts.entry(class_name).or_insert(path);
        }
        Ok(())
    }

    /// Registers original sfnt bytes using a GlyphWiki file name such as
    /// `u845b.ttf` or `u3048-u3099.ttf`. Re-registering replaces that font.
    /// In-memory fonts override files and bundled fonts of the same class.
    pub fn register_gaiji_font_bytes(
        &mut self,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<(), ConfigError> {
        let path = Path::new(file_name);
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        let class = stem.to_ascii_lowercase();
        let mut parts = class.split('-');
        let is_code = |part: &str| {
            part.strip_prefix('u').is_some_and(|hex| {
                (1..=6).contains(&hex.len()) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        };
        if path.file_name().and_then(|value| value.to_str()) != Some(file_name)
            || file_name.contains(['/', '\\'])
            || !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(is_font_extension)
            || !parts.next().is_some_and(is_code)
            || parts.next().is_some_and(|part| !is_code(part))
            || parts.next().is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid GlyphWiki font filename: {file_name}"),
            )
            .into());
        }
        self.gaiji_font_bytes.insert(
            class,
            GaijiFontBytes {
                file_name: file_name.to_owned(),
                bytes: Arc::new(bytes),
            },
        );
        Ok(())
    }

    pub(crate) fn has_non_dakuten_fonts(&self) -> bool {
        BUILTIN_HAS_NON_DAKUTEN || !self.gaiji_fonts.is_empty() || !self.gaiji_font_bytes.is_empty()
    }

    pub(crate) fn gaiji_font(&self, class_name: &str) -> Option<GaijiFont<'_>> {
        if let Some(font) = self.gaiji_font_bytes.get(class_name) {
            return Some(GaijiFont::Memory(&font.file_name, &font.bytes));
        }
        if let Some(path) = self.gaiji_fonts.get(class_name) {
            return Some(GaijiFont::File(path));
        }
        #[cfg(feature = "embedded-gaiji")]
        if let Ok(index) = BUILTIN_FONTS.binary_search_by(|(class, _, _)| class.cmp(&class_name)) {
            let (_, file_name, bytes) = BUILTIN_FONTS[index];
            return Some(GaijiFont::Builtin(file_name, bytes));
        }
        None
    }

    pub fn load_tag_text(&mut self, input: &str) {
        for line in input.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let fields = line.split('\t').collect::<Vec<_>>();
            let Some(note) = fields
                .first()
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            if let Some(tag) = fields
                .get(1)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            {
                self.inline_notes.insert(note.to_owned(), tag.to_owned());
            }
            let flag = fields
                .iter()
                .skip(1)
                .map(|value| value.trim())
                .find_map(|value| {
                    let mut chars = value.chars();
                    let flag = chars.next()?;
                    (chars.next().is_none()
                        && matches!(flag, '1' | '2' | '3' | 'P' | 'M' | 'L' | 'K'))
                    .then_some(flag)
                });
            match flag {
                Some('P') => {
                    self.page_break_notes.insert(note.to_owned());
                }
                Some('M') => {
                    self.page_break_notes.insert(note.to_owned());
                    self.page_middle_notes.insert(note.to_owned());
                }
                Some('L') => {
                    self.page_break_notes.insert(note.to_owned());
                    self.page_bottom_notes.insert(note.to_owned());
                }
                _ => {}
            }
            if matches!(flag, Some('1' | 'L')) {
                let tag = fields
                    .get(1)
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty());
                let close_tag = fields
                    .get(2)
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty());
                if let Some(tag) = tag {
                    if tag.starts_with("</") {
                        self.block_close_tags
                            .insert(note.to_owned(), tag.to_owned());
                    } else if let Some(close_tag) = close_tag {
                        self.block_inline_tags
                            .insert(note.to_owned(), (tag.to_owned(), close_tag.to_owned()));
                    } else if tag.ends_with("/>") || tag.contains("</") {
                        self.block_single_tags
                            .insert(note.to_owned(), tag.to_owned());
                    } else {
                        self.block_open_tags.insert(note.to_owned(), tag.to_owned());
                    }
                }
            }
        }
    }

    pub fn load_suffix_text(&mut self, input: &str) {
        for line in input.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let fields = line.split('\t').collect::<Vec<_>>();
            let Some(key) = fields
                .first()
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let Some(start) = fields
                .get(1)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let Some(end) = fields
                .get(2)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let rule = SuffixNoteRule {
                start: start.to_owned(),
                end: end.to_owned(),
            };
            self.suffix_notes.insert(key.to_owned(), rule.clone());
            if let Some(alias) = fields
                .get(3)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            {
                self.suffix_notes.insert(format!("{alias}{key}"), rule);
            }
        }
    }

    pub fn load_utf_text(&mut self, input: &str) {
        load_gaiji_rows(&mut self.gaiji, input);
    }

    pub fn load_ivs_text(&mut self, input: &str) {
        load_gaiji_rows(&mut self.gaiji, input);
    }
    pub fn load_alt_text(&mut self, input: &str) {
        load_gaiji_rows(&mut self.gaiji_alternatives, input);
    }

    pub fn load_latin_text(&mut self, input: &str) {
        for line in input.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let fields = line.split('\t').collect::<Vec<_>>();
            let Some(pattern) = fields
                .first()
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let Some(replacement) = fields
                .get(1)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            self.latin_replacements
                .insert(pattern.to_owned(), replacement.to_owned());
        }
    }

    pub fn load_replace_text(&mut self, input: &str) {
        for line in input.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let fields = line.split('\t').collect::<Vec<_>>();
            let Some(from) = fields
                .first()
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let Some(to) = fields
                .get(1)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            if from.chars().count() <= 2 {
                self.character_replacements
                    .insert(from.to_owned(), to.to_owned());
            }
        }
    }

    fn load_optional_file(
        &mut self,
        path: impl AsRef<Path>,
        loader: fn(&mut Self, &str),
    ) -> Result<(), ConfigError> {
        let path = path.as_ref();
        if path.is_file() {
            loader(self, &fs::read_to_string(path)?);
        }
        Ok(())
    }
}
pub(crate) fn normalize_gaiji_key(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace())
        .map(|character| match character {
            '―' | '−' => '－',
            _ => character,
        })
        .collect()
}

fn load_gaiji_rows(target: &mut BTreeMap<String, String>, input: &str) {
    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() < 4 {
            continue;
        }
        let character = fields[2].trim();
        let note = fields[3].trim();
        if character.is_empty() || !note.starts_with('※') {
            continue;
        }
        let canonical_note = normalize_gaiji_key(note);
        let bare_note = note
            .strip_prefix("※［＃")
            .and_then(|value| value.strip_suffix('］'))
            .unwrap_or(note);
        let key = bare_note.split(['、', ',']).next().unwrap_or(bare_note);
        target
            .entry(key.to_owned())
            .or_insert_with(|| character.to_owned());
        target
            .entry(normalize_gaiji_key(key))
            .or_insert_with(|| character.to_owned());
        target
            .entry(note.to_owned())
            .or_insert_with(|| character.to_owned());
        target
            .entry(canonical_note)
            .or_insert_with(|| character.to_owned());
        if let Some((prefix, _)) = note.split_once('、') {
            target
                .entry(format!("{prefix}］"))
                .or_insert_with(|| character.to_owned());
            let canonical_prefix = normalize_gaiji_key(prefix);
            target
                .entry(format!("{canonical_prefix}］"))
                .or_insert_with(|| character.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{AozoraConfig, IniSettings};
    #[test]
    fn decodes_java_unicode_escapes_in_ini_values() {
        let ini = IniSettings::parse(r"Cover=[\u5148\u982D\u306E\u633F\u7D75]").unwrap();
        assert_eq!(ini.get("Cover"), Some("[先頭の挿絵]"));
        let malformed = IniSettings::parse(r"Value=\u12").unwrap();
        assert_eq!(malformed.get("Value"), Some(r"\u12"));
    }

    #[test]
    fn parses_flat_and_sectioned_ini_values() {
        let ini = IniSettings::parse("PageBreak=0\n[layout]\nLineHeight = 1.8\n").unwrap();
        assert_eq!(ini.get("PageBreak"), Some("0"));
        assert_eq!(ini.get("layout.LineHeight"), Some("1.8"));
        assert_eq!(ini.get_bool("PageBreak"), Some(false));
    }

    #[test]
    fn reads_title_page_write_setting() {
        assert!(!AozoraConfig::default().title_page_write);
        let config = AozoraConfig::from_ini(IniSettings::parse("TitlePageWrite=1\n").unwrap());
        assert!(config.title_page_write);
    }
    #[test]
    fn reads_java_title_page_type() {
        let middle =
            AozoraConfig::from_ini(IniSettings::parse("TitlePageWrite=1\nTitlePage=1\n").unwrap());
        assert!(middle.title_page_write);
        assert_eq!(middle.title_page_type, 1);
        let normal =
            AozoraConfig::from_ini(IniSettings::parse("TitlePageWrite=1\nTitlePage=0\n").unwrap());
        assert_eq!(normal.title_page_type, 0);
    }

    #[test]
    fn applies_java_property_defaults_for_missing_conversion_flags() {
        let config = AozoraConfig::from_ini(IniSettings::parse("PageBreak=1\n").unwrap());
        assert!(config.split_page_breaks);
        assert!(!config.auto_yoko);
        assert!(!config.auto_yoko_num1);
        assert!(!config.auto_yoko_num3);
        assert!(!config.auto_yoko_eq1);
        // Java の autoYokoEQ3 はフィールド既定 true で、setAutoYoko でも CLI からも
        // 変更されない（INI キーが存在しない）。3文字の `!?` 縦中横は常に有効。
        assert!(config.auto_yoko_eq3);
        assert_eq!(config.dakuten_type, 0);
        assert!(!config.print_ivs_ssp);
    }

    #[test]
    fn keeps_force_page_break_thresholds_independent() {
        let config = AozoraConfig::from_ini(
            IniSettings::parse(
                "PageBreak=1\nPageBreakEmpty=1\nPageBreakEmptyLine=2\nPageBreakEmptySize=4\n",
            )
            .unwrap(),
        );
        assert!(config.force_page_break);
        assert_eq!(config.force_page_break_size, 0);
        assert_eq!(config.force_page_break_empty_size, 4 * 1024);
    }

    #[test]
    fn loads_tag_and_gaiji_rows() {
        let mut config = AozoraConfig::default();
        config.load_tag_text(
            "注記\t<span class=\"note\">\t\tP\n\
             改丁\t\tP\n\
             ページ中央\t\tM\n",
        );
        config.load_utf_text("U+4E00\t\t一\t※［＃「一」］\n");
        assert_eq!(
            config.inline_notes.get("注記"),
            Some(&"<span class=\"note\">".to_owned())
        );
        assert!(config.page_break_notes.contains("注記"));
        assert!(config.page_break_notes.contains("改丁"));
        assert!(config.page_break_notes.contains("ページ中央"));
        assert_eq!(config.gaiji.get("※［＃「一」］"), Some(&"一".to_owned()));
    }

    #[test]
    fn loads_standard_and_overlay_directories_in_order() {
        let root = std::env::temp_dir().join(format!(
            "aozora-epub3-config-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let standard = root.join("standard");
        let overlay = root.join("overlay");
        fs::create_dir_all(&standard).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        fs::write(
            standard.join("chuki_tag.txt"),
            "標準注記\t<span class=\"standard\">\n\
             共通注記\t<span class=\"standard\">\n",
        )
        .unwrap();
        fs::write(
            overlay.join("custom_chuki_tag.txt"),
            "追加注記\t<span class=\"overlay\">\n\
             共通注記\t<span class=\"overlay\">\n",
        )
        .unwrap();

        let config =
            AozoraConfig::load_from_dirs(&[standard.as_path(), overlay.as_path()], None).unwrap();
        assert_eq!(
            config.inline_notes.get("標準注記"),
            Some(&"<span class=\"standard\">".to_owned())
        );
        assert_eq!(
            config.inline_notes.get("追加注記"),
            Some(&"<span class=\"overlay\">".to_owned())
        );
        assert_eq!(
            config.inline_notes.get("共通注記"),
            Some(&"<span class=\"overlay\">".to_owned())
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn loads_suffix_note_rules_and_aliases() {
        let mut config = AozoraConfig::default();
        config.load_suffix_text("に傍点\t傍点\t傍点終わり\n");
        let rule = config.suffix_notes.get("に傍点").unwrap();
        assert_eq!(rule.start, "傍点");
        assert_eq!(rule.end, "傍点終わり");
    }

    #[test]
    fn loads_alternative_gaiji_rows() {
        let mut config = AozoraConfig::default();
        config.load_alt_text("\t\t［＃縦中横］!!!［＃縦中横終わり］\t※［＃感嘆符三つ］\n");
        assert_eq!(
            config.gaiji_alternatives.get("※［＃感嘆符三つ］"),
            Some(&"［＃縦中横］!!!［＃縦中横終わり］".to_owned())
        );
    }

    #[test]
    fn loads_block_tag_definitions() {
        let mut config = AozoraConfig::default();
        config.load_tag_text(
            "ここから太字\t<div class=\"bold\">\t\t1\n\
             ここで太字終わり\t</div>\t\t1\n\
             見出し\t<h1 class=\"title\">\t</h1>\t1\n\
             空行\t<p><br/></p>\t\t1\n",
        );
        assert_eq!(
            config.block_open_tags.get("ここから太字"),
            Some(&"<div class=\"bold\">".to_owned())
        );
        assert_eq!(
            config.block_close_tags.get("ここで太字終わり"),
            Some(&"</div>".to_owned())
        );
        assert_eq!(
            config.block_inline_tags.get("見出し"),
            Some(&("<h1 class=\"title\">".to_owned(), "</h1>".to_owned()))
        );
        assert_eq!(
            config.block_single_tags.get("空行"),
            Some(&"<p><br/></p>".to_owned())
        );
    }
    #[test]
    fn loads_latin_replacement_rows() {
        let mut config = AozoraConfig::default();
        config.load_latin_text("A`\tÀ\t164\t8883\nAE&\tÆ\n");
        assert_eq!(config.latin_replacements.get("A`"), Some(&"À".to_owned()));
        assert_eq!(config.latin_replacements.get("AE&"), Some(&"Æ".to_owned()));
    }

    #[test]
    fn leaves_optional_character_replacements_disabled_by_default() {
        let mut config = AozoraConfig::default();
        assert!(config.character_replacements.is_empty());

        config.load_replace_text("＜\t〈\n");
        assert_eq!(
            config.character_replacements.get("＜"),
            Some(&"〈".to_owned())
        );
    }
}
