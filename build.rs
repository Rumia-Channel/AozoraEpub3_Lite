use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn collect_fonts(dir: &Path, fonts: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            collect_fonts(&path, fonts)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "ttf") {
            fonts.push(path);
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    if env::var_os("CARGO_FEATURE_EMBEDDED_GAIJI").is_none() {
        println!("cargo:rerun-if-changed=build.rs");
        return Ok(());
    }
    let dir = Path::new("assets/aozora/gaiji");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut paths = Vec::new();
    collect_fonts(dir, &mut paths)?;
    paths.sort_unstable_by(|a, b| a.file_stem().cmp(&b.file_stem()));
    assert!(!paths.is_empty(), "no bundled gaiji fonts found");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let mut output = io::BufWriter::new(fs::File::create(out.join("gaiji_fonts.rs"))?);
    let has_non_dakuten = paths.iter().any(|p| {
        let stem = p
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("UTF-8 font stem");
        !stem.ends_with("-u3099") && !stem.ends_with("-u309a")
    });
    writeln!(
        output,
        "const BUILTIN_HAS_NON_DAKUTEN: bool = {has_non_dakuten};"
    )?;
    writeln!(output, "static BUILTIN_FONTS: &[(&str, &str, &[u8])] = &[")?;
    let mut previous = None;
    for path in &paths {
        let class = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("UTF-8 font stem");
        assert!(
            previous != Some(class),
            "duplicate bundled gaiji font: {class}"
        );
        previous = Some(class);
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("UTF-8 font name");
        // Build output may be outside the source tree, including on a different drive.
        let relative = format!(
            "/{}",
            path.to_str().expect("UTF-8 font path").replace('\\', "/")
        );
        writeln!(
            output,
            "    ({class:?}, {file_name:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {relative:?}))),"
        )?;
    }
    writeln!(output, "];")?;
    output.flush()
}
