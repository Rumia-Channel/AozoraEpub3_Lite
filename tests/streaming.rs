#[cfg(feature = "embedded-gaiji")]
use aozora_epub3_lite::EpubEntryData;
use aozora_epub3_lite::{
    AozoraConfig, EpubAsset, EpubBook, EpubMetadata, EpubSection, IniSettings, MetadataScanner,
    SectionStream, TitleType, append_gaiji_assets, plain_text_to_xhtml_with_config,
};
use image::{AnimationDecoder, DynamicImage, ImageEncoder};
use std::cell::RefCell;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};
use zip::ZipArchive;

#[derive(Clone, Default)]
struct DrainSink(Rc<RefCell<Vec<u8>>>);

impl Write for DrainSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut pending = self.0.borrow_mut();
        if pending.len() + bytes.len() > 128 * 1024 {
            return Err(io::Error::other("producer did not honor backpressure"));
        }
        pending.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl DrainSink {
    fn drain(&self, output: &mut Vec<u8>) {
        output.extend(std::mem::take(&mut *self.0.borrow_mut()));
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("aozora-epub3-{label}-{stamp}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "embedded-gaiji")]
const BUNDLED_DAKUTEN_FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/aozora/gaiji/dakuten/u3048-u3099.ttf"
);

#[test]
fn zip_entry_is_written_in_chunks_and_deferred_sections_are_replayed() {
    let mut book = EpubBook::new(EpubMetadata::new("Streaming", "urn:test:streaming"), "");
    book.sections = vec![EpubSection::deferred(false), EpubSection::deferred(false)];
    book.assets
        .push(EpubAsset::lazy("image/0001.png", "image/png"));
    let sink = DrainSink::default();
    let mut writer = book.stream_writer(sink.clone()).unwrap();
    let mut archive = Vec::new(); // Explicit test consumer boundary.
    let payload: Vec<u8> = (0..32768u32)
        .map(|value| (value.wrapping_mul(997) >> 3) as u8)
        .collect();
    while let Some(entry) = writer.next_entry() {
        let rendered = if entry.asset_path.is_some() {
            None
        } else {
            let body = entry.section_index.map(|index| {
                if index == 0 {
                    "<p>First</p>"
                } else {
                    "<p>Second</p>"
                }
            });
            Some(writer.render_current(body).unwrap())
        };
        writer.begin_current().unwrap();
        sink.drain(&mut archive);
        if entry.asset_path.is_some() {
            for _ in 0..96 {
                writer.write_chunk(&payload).unwrap();
                sink.drain(&mut archive);
            }
        } else {
            for chunk in rendered.as_deref().unwrap().chunks(32768) {
                writer.write_chunk(chunk).unwrap();
                sink.drain(&mut archive);
            }
        }
        writer.end_current().unwrap();
        sink.drain(&mut archive);
    }
    writer.finish().unwrap();
    sink.drain(&mut archive);
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    for (name, expected) in [
        ("item/xhtml/0001.xhtml", "First"),
        ("item/xhtml/0002.xhtml", "Second"),
    ] {
        let mut text = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert!(text.contains(expected));
    }
    let mut image = archive.by_name("item/image/0001.png").unwrap();
    let mut chunk = vec![0; payload.len()];
    for _ in 0..96 {
        image.read_exact(&mut chunk).unwrap();
        assert_eq!(chunk, payload);
    }
    assert_eq!(image.read(&mut chunk).unwrap(), 0);
}

#[test]
fn incomplete_and_failed_zip_writes_cannot_finish_successfully() {
    let book = || {
        EpubBook::new(
            EpubMetadata::new("Errors", "urn:test:errors"),
            "<p>body</p>",
        )
    };
    assert!(book().stream_writer(Vec::new()).unwrap().finish().is_err());
    let mut writer = book().stream_writer(Vec::new()).unwrap();
    assert!(writer.write_chunk(b"before begin").is_err());
    writer.begin_current().unwrap();
    assert!(writer.begin_current().is_err());
    writer.write_chunk(b"application/epub+zip").unwrap();
    assert!(writer.finish().is_err());

    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("disconnected"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("disconnected"))
        }
    }
    let mut writer = book().stream_writer(Broken).unwrap();
    assert!(writer.begin_current().is_err());
    assert!(writer.finish().is_err());
}

#[test]
fn incremental_conversion_emits_without_retaining_previous_sections() {
    let config = AozoraConfig::default();
    let mut stream = SectionStream::new(&config, true);
    let mut emitted = 0usize;
    for index in 0..2000 {
        let heading = format!("章{index}");
        stream
            .push_line(&heading, &mut |_| panic!("unexpected page boundary"))
            .unwrap();
        stream
            .push_line("｜本文《ほんぶん》", &mut |_| {
                panic!("unexpected page boundary")
            })
            .unwrap();
        stream
            .push_line("［＃改ページ］", &mut |fragment| {
                assert!(fragment.contains("<ruby>"));
                // Default vertical layout wraps short numbers in TCY spans. Check
                // all rendered characters and their order, not a source substring
                // that legitimately crosses inline XHTML tags.
                let mut in_tag = false;
                let visible = fragment
                    .chars()
                    .filter(|character| match character {
                        '<' => {
                            in_tag = true;
                            false
                        }
                        '>' => {
                            in_tag = false;
                            false
                        }
                        _ => !in_tag,
                    })
                    .collect::<String>();
                let lines = visible
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                assert_eq!(lines, [heading.as_str(), "本文ほんぶん"]);
                emitted += 1;
            })
            .unwrap();
        assert_eq!(emitted, index + 1);
    }
    let chapters = stream
        .finish(&mut |_| panic!("extra empty section"))
        .unwrap();
    assert!(chapters.len() <= 2000);
    assert!(stream.push_line("after EOF", &mut |_| {}).is_err());
    assert!(stream.finish(&mut |_| {}).is_err());
}

#[test]
fn comment_heading_and_empty_line_state_survive_input_calls() {
    let config = AozoraConfig {
        comment_print: false,
        remove_empty_line: 1,
        max_empty_line: 2,
        ..AozoraConfig::default()
    };
    let input = "前半\n--------------------------------------------------\n隠す\n--------------------------------------------------\n\n\n後半\n［＃改ページ］\n末尾";
    let mut stream = SectionStream::new(&config, true);
    let mut sections = Vec::new();
    for line in input.lines() {
        stream
            .push_line(line, &mut |section| sections.push(section))
            .unwrap();
    }
    stream
        .finish(&mut |section| sections.push(section))
        .unwrap();
    assert_eq!(sections.len(), 2);
    assert!(sections[0].contains("前半"));
    assert!(sections[0].contains("後半"));
    assert!(!sections[0].contains("隠す"));
    assert!(sections[1].contains("末尾"));
}

#[test]
fn metadata_scanner_preserves_offsets_gaiji_and_all_title_layouts() {
    let input =
        "\n題名※［＃丸印］\n\n著者\n--------------------------------------------------\n本文\n";
    let mut gaiji = std::collections::BTreeMap::new();
    gaiji.insert("丸印".to_owned(), "○".to_owned());
    for title_type in TitleType::ALL {
        let expected = aozora_epub3_lite::detect_meta_with_gaiji(input, title_type, false, &gaiji);
        let mut scanner = MetadataScanner::new(title_type, false);
        for line in input.lines() {
            scanner.push_line(line, &gaiji);
        }
        assert!(scanner.is_complete());
        for _ in 0..10000 {
            scanner.push_line("本文は保持しない", &gaiji);
        }
        assert_eq!(scanner.finish(), expected);
    }
}

fn animated_png() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 3, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(3, 4).unwrap();
        let mut writer = encoder.write_header().unwrap();
        for frame in 0..3u8 {
            writer.set_frame_delay(u16::from(frame) + 1, 20).unwrap();
            writer.set_blend_op(png::BlendOp::Source).unwrap();
            let image = image::RgbaImage::from_fn(3, 2, |x, y| {
                image::Rgba([
                    frame * 70 + x as u8,
                    y as u8 * 90,
                    80,
                    if x == 0 { 0 } else { 128 },
                ])
            });
            writer.write_image_data(image.as_raw()).unwrap();
        }
        writer.finish().unwrap();
    }
    bytes
}

#[test]
fn native_apng_transform_preserves_all_frames_alpha_delays_and_loops() {
    let source = animated_png();
    let ini = IniSettings::parse("Gamma=1\nGammaValue=1.5\n").unwrap();
    let output = aozora_epub3_lite::image::process(&source, "image/png", &ini, false, 90).unwrap();
    let decoder = image::codecs::png::PngDecoder::new(Cursor::new(&output))
        .unwrap()
        .apng()
        .unwrap();
    assert!(
        matches!(decoder.loop_count(), image::metadata::LoopCount::Finite(count) if count.get() == 4)
    );
    let source_frames = image::codecs::png::PngDecoder::new(Cursor::new(&source))
        .unwrap()
        .apng()
        .unwrap()
        .into_frames();
    let mut frames = decoder.into_frames();
    let mut count = 0;
    for source_frame in source_frames {
        let source_frame = source_frame.unwrap();
        let frame = frames.next().unwrap().unwrap();
        assert_eq!(frame.delay(), source_frame.delay());
        let expected = aozora_epub3_lite::image::transform_frame(
            DynamicImage::ImageRgba8(source_frame.into_buffer()),
            &ini,
            false,
            90,
        )
        .unwrap()
        .into_rgba8();
        assert_eq!(frame.buffer(), &expected);
        assert_eq!(frame.buffer().dimensions(), (2, 3));
        count += 1;
    }
    assert_eq!(count, 3);
    assert!(frames.next().is_none());
}

#[test]
fn resize_that_already_fits_keeps_animation_bytes_unchanged() {
    let source = animated_png();
    let ini = IniSettings::parse("ResizeW=1\nResizeNumW=100\n").unwrap();
    assert!(!aozora_epub3_lite::image::needs_pixel_transform(
        &ini,
        false,
        0,
        (3, 2)
    ));
    assert_eq!(
        aozora_epub3_lite::image::process(&source, "image/png", &ini, false, 0).unwrap(),
        source
    );
}

#[test]
fn frame_transform_applies_real_resize_and_preserves_alpha() {
    let mut encoded = Vec::new();
    let pixels = image::RgbaImage::from_pixel(8, 4, image::Rgba([120, 60, 30, 128]));
    image::codecs::png::PngEncoder::new(&mut encoded)
        .write_image(pixels.as_raw(), 8, 4, image::ExtendedColorType::Rgba8)
        .unwrap();
    let ini = IniSettings::parse("ResizeW=1\nResizeNumW=4\nGamma=1\nGammaValue=2\n").unwrap();
    let output = aozora_epub3_lite::image::process(&encoded, "image/png", &ini, false, 0).unwrap();
    let output = image::load_from_memory(&output).unwrap().into_rgba8();
    assert_eq!(output.dimensions(), (4, 2));
    assert_eq!(output.get_pixel(0, 0)[3], 128);
    assert_ne!(output.get_pixel(0, 0)[0], 120);
}

#[test]
fn rendering_embedded_assets_transfers_the_original_allocation() {
    let font = vec![7u8; 1024 * 1024];
    let allocation = font.as_ptr();
    let book = EpubBook::new(
        EpubMetadata::new("Font", "urn:test:font-ownership"),
        "<p>Body</p>",
    )
    .with_assets([EpubAsset::new("gaiji/font.ttf", "font/ttf", font)]);
    let mut writer = book.stream_writer(io::sink()).unwrap();
    let mut transferred = false;
    while let Some(entry) = writer.next_entry() {
        let bytes = writer.render_current(None).unwrap();
        if entry.name == "item/gaiji/font.ttf" {
            assert_eq!(bytes.as_ptr(), allocation);
            transferred = true;
        }
        writer.begin_current().unwrap();
        for chunk in bytes.chunks(64 * 1024) {
            writer.write_chunk(chunk).unwrap();
        }
        writer.end_current().unwrap();
    }
    writer.finish().unwrap();
    assert!(transferred);
}

#[test]
fn owned_row_stream_retains_rgb_source_without_expanding_the_canvas() {
    let source = std::sync::Arc::new(DynamicImage::ImageRgb8(image::RgbImage::from_fn(
        8,
        4,
        |x, y| image::Rgb([(x * 10) as u8, (y * 20) as u8, 35]),
    )));
    let plan = aozora_epub3_lite::image::AnimationTransform::from_dimensions(
        &IniSettings::default(),
        false,
        90,
        (8, 4),
    )
    .unwrap();
    let mut rows = plan.rgba_rows_owned(source.clone()).unwrap();
    assert_eq!(std::sync::Arc::strong_count(&source), 2);
    assert_eq!(rows.dimensions(), (4, 8));
    assert_eq!(
        rows.next_row().unwrap(),
        &[
            0, 60, 35, 255, 0, 40, 35, 255, 0, 20, 35, 255, 0, 0, 35, 255
        ]
    );
    assert!(source.as_rgb8().is_some());
    drop(rows);
    assert_eq!(std::sync::Arc::strong_count(&source), 1);
}

fn dakuten_gaiji_config() -> AozoraConfig {
    AozoraConfig {
        dakuten_type: 2,
        ..Default::default()
    }
}

fn zip_bytes(book: &EpubBook) -> Vec<u8> {
    book.write_to(Cursor::new(Vec::new())).unwrap().into_inner()
}

fn zip_entry(archive: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut entry = archive.by_name(name).ok()?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    Some(bytes)
}

fn gaiji_entries(archive: &[u8]) -> Vec<String> {
    ZipArchive::new(Cursor::new(archive))
        .unwrap()
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .filter(|name| name.starts_with("item/gaiji/"))
        .collect()
}

#[test]
#[cfg(feature = "embedded-gaiji")]
fn embed_gaiji_fonts_embeds_only_used_bundled_bytes() {
    let bundled = std::fs::read(BUNDLED_DAKUTEN_FONT).unwrap();
    let config = dakuten_gaiji_config();
    let body = plain_text_to_xhtml_with_config("※［＃濁点付き平仮名え］", &config).unwrap();
    assert!(body.contains("<span class=\"glyph u3048-u3099\">え</span>"));

    let mut book = EpubBook::new(EpubMetadata::new("Gaiji", "urn:test:gaiji"), body);
    book.embed_gaiji_fonts(&config).unwrap();
    assert_eq!(book.assets.len(), 1);
    let font = &book.assets[0];
    assert_eq!(font.path, "gaiji/u3048-u3099.ttf");
    assert_eq!(font.media_type, "application/font-sfnt");
    match &font.data {
        // Bundled fonts stay as shared static bytes until a writer consumes them.
        Some(EpubEntryData::Static(bytes)) => assert_eq!(*bytes, bundled.as_slice()),
        other => panic!("expected bundled static font data, got {other:?}"),
    }

    let archive = zip_bytes(&book);
    assert_eq!(
        gaiji_entries(&archive),
        ["item/gaiji/u3048-u3099.ttf".to_owned()]
    );
    assert_eq!(
        zip_entry(&archive, "item/gaiji/u3048-u3099.ttf").as_deref(),
        Some(bundled.as_slice())
    );
    let css = String::from_utf8(zip_entry(&archive, "item/style/text.css").unwrap()).unwrap();
    assert!(
        css.contains(
            "@font-face {font-family:\"u3048-u3099\"; src:url(../gaiji/u3048-u3099.ttf);}"
        )
    );
    let opf = String::from_utf8(zip_entry(&archive, "item/standard.opf").unwrap()).unwrap();
    assert!(opf.contains("href=\"gaiji/u3048-u3099.ttf\""));
}

#[test]
fn embed_gaiji_fonts_scans_only_the_selected_title_markup() {
    let mut config = AozoraConfig::default();
    config
        .register_gaiji_font_bytes("u845b.ttf", b"title page font".to_vec())
        .unwrap();
    config
        .register_gaiji_font_bytes("u4e35.ttf", b"inline title font".to_vec())
        .unwrap();
    config
        .register_gaiji_font_bytes("u2496d.ttf", b"unused font".to_vec())
        .unwrap();
    let title_markup = "<p><span class=\"glyph u4e35\">〓</span></p>";
    let title_page_markup = "<p><span class=\"glyph u845b\">〓</span></p>";

    // No title page section: title markup is not scanned at all.
    let mut book = EpubBook::new(EpubMetadata::new("G", "urn:test:g1"), "<p>本文</p>")
        .with_metadata_markup(title_markup, None);
    book.embed_gaiji_fonts(&config).unwrap();
    assert!(book.assets.is_empty());

    // Title page present: the selected title page markup is scanned and the
    // separate inline title markup is ignored.
    let mut book = EpubBook::new(EpubMetadata::new("G", "urn:test:g2"), "<p>本文</p>")
        .with_metadata_markup(title_markup, None)
        .with_title_page_markup(title_page_markup)
        .with_title_page();
    book.embed_gaiji_fonts(&config).unwrap();
    let paths = book
        .assets
        .iter()
        .map(|asset| asset.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["gaiji/u845b.ttf"]);
}

#[test]
fn append_gaiji_assets_collects_deferred_fragment_fonts_in_first_use_order() {
    let mut config = AozoraConfig::default();
    config
        .register_gaiji_font_bytes("u845b.ttf", b"first".to_vec())
        .unwrap();
    config
        .register_gaiji_font_bytes("u4e35.ttf", b"second".to_vec())
        .unwrap();
    let mut assets = Vec::new();
    let fragments = [
        "<p><span class=\"glyph u845b\">〓</span></p>".to_owned(),
        "<p><span class=\"glyph u4e35\">〓</span><span class=\"glyph u845b\">〓</span></p>"
            .to_owned(),
    ];
    // Repeated calls on successive streamed fragments dedupe by file name.
    for fragment in &fragments {
        append_gaiji_assets(
            &mut assets,
            &config,
            std::slice::from_ref(fragment),
            "",
            None,
            None,
        )
        .unwrap();
    }
    let paths = assets
        .iter()
        .map(|asset| asset.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(paths, ["gaiji/u845b.ttf", "gaiji/u4e35.ttf"]);
}

#[test]
fn registered_memory_font_overrides_file_and_bundled() {
    let root = TempDir::new("gaiji-override");
    let gaiji_dir = root.path().join("gaiji");
    std::fs::create_dir_all(&gaiji_dir).unwrap();
    let nested = gaiji_dir.join("dakuten");
    std::fs::create_dir_all(&nested).unwrap();
    // load_gaiji_fonts scans recursively and keys by the lowercase stem.
    std::fs::write(nested.join("u3048-u3099.ttf"), b"file font").unwrap();
    std::fs::write(gaiji_dir.join("not-a-font.txt"), b"ignored").unwrap();

    let mut config = dakuten_gaiji_config();
    config.load_gaiji_fonts(&gaiji_dir).unwrap();
    let body = plain_text_to_xhtml_with_config("※［＃濁点付き平仮名え］", &config).unwrap();

    // File fonts win over the bundled bytes for the same class.
    let mut book = EpubBook::new(EpubMetadata::new("G", "urn:test:override1"), &body);
    book.embed_gaiji_fonts(&config).unwrap();
    let path = "item/gaiji/u3048-u3099.ttf";
    assert_eq!(
        zip_entry(&zip_bytes(&book), path).as_deref(),
        Some(b"file font".as_slice())
    );

    // Memory-registered fonts win over both file and bundled fonts.
    let memory = b"memory font".to_vec();
    let allocation = memory.as_ptr();
    config
        .register_gaiji_font_bytes("u3048-u3099.ttf", memory)
        .unwrap();
    let mut book = EpubBook::new(EpubMetadata::new("G", "urn:test:override2"), &body);
    book.embed_gaiji_fonts(&config).unwrap();
    let data = book.assets[0].data.as_ref().unwrap();
    assert_eq!(data.as_ref().as_ptr(), allocation);
    let archive = zip_bytes(&book);
    assert_eq!(
        zip_entry(&archive, path).as_deref(),
        Some(b"memory font".as_slice())
    );
}

#[test]
fn register_gaiji_font_bytes_requires_a_glyphwiki_file_name() {
    let mut config = AozoraConfig::default();
    for name in [
        "u845b.png",
        "u845b",
        "845b.ttf",
        "gaiji.ttf",
        "nested/u845b.ttf",
        "u845b\\sub.ttf",
        "u845b-u3099-u3099.ttf",
    ] {
        assert!(
            config
                .register_gaiji_font_bytes(name, b"x".to_vec())
                .is_err(),
            "{name}"
        );
    }
    assert!(config.gaiji_font_bytes.is_empty());
    config
        .register_gaiji_font_bytes("u845b-u3099.ttf", b"ivs pair".to_vec())
        .unwrap();
    // Re-registering the same class replaces the bytes.
    config
        .register_gaiji_font_bytes("u845b-u3099.ttf", b"ivs pair v2".to_vec())
        .unwrap();
    assert!(config.gaiji_font_bytes.contains_key("u845b-u3099"));
}

#[test]
#[cfg(feature = "embedded-gaiji")]
fn deferred_pull_streaming_collects_bundled_fonts_during_preparation() {
    let bundled = std::fs::read(BUNDLED_DAKUTEN_FONT).unwrap();
    let config = dakuten_gaiji_config();
    let fragment = plain_text_to_xhtml_with_config("※［＃濁点付き平仮名え］", &config).unwrap();

    // Deferred bodies are not resident when the book is assembled; the font
    // is collected while preparing the same fragments the writer will replay.
    let mut assets = Vec::new();
    append_gaiji_assets(
        &mut assets,
        &config,
        std::slice::from_ref(&fragment),
        "",
        None,
        None,
    )
    .unwrap();

    let mut book = EpubBook::new(EpubMetadata::new("Pull", "urn:test:pull"), "");
    book.sections = vec![EpubSection::deferred(false)];
    book.assets = assets;
    let mut writer = book.stream_writer(Vec::new()).unwrap();
    let mut saw_font = false;
    while let Some(info) = writer.next_entry() {
        if info.asset_path.is_some() {
            panic!("bundled gaiji fonts are resident, not caller-supplied");
        }
        let data = writer
            .render_current_data(info.section_index.map(|_| fragment.as_str()))
            .unwrap();
        if info.name == "item/gaiji/u3048-u3099.ttf" {
            saw_font = true;
            match &data {
                EpubEntryData::Static(bytes) => assert_eq!(*bytes, bundled.as_slice()),
                other => panic!("expected bundled static font data, got {other:?}"),
            }
        }
        writer.begin_current().unwrap();
        for chunk in data.as_ref().chunks(64 * 1024) {
            writer.write_chunk(chunk).unwrap();
        }
        writer.end_current().unwrap();
    }
    let archive = writer.finish().unwrap();
    assert!(saw_font);

    assert_eq!(
        zip_entry(&archive, "item/gaiji/u3048-u3099.ttf").as_deref(),
        Some(bundled.as_slice())
    );
    let section = String::from_utf8(zip_entry(&archive, "item/xhtml/0001.xhtml").unwrap()).unwrap();
    assert!(section.contains("<span class=\"glyph u3048-u3099\">え</span>"));
}

#[test]
#[cfg(not(feature = "embedded-gaiji"))]
fn without_bundled_fonts_no_dakuten_font_is_embedded() {
    let config = dakuten_gaiji_config();
    let body = plain_text_to_xhtml_with_config("※［＃濁点付き平仮名え］", &config).unwrap();
    // The class resolves nowhere: the literal text is emitted and no font
    // asset is collected.
    assert!(body.contains('え'));
    assert!(!body.contains("glyph u3048-u3099"));
    let mut book = EpubBook::new(EpubMetadata::new("G", "urn:test:nofont"), body);
    book.embed_gaiji_fonts(&config).unwrap();
    assert!(book.assets.is_empty());
    assert!(gaiji_entries(&zip_bytes(&book)).is_empty());
}
