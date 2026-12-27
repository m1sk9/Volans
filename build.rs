use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const VENDOR: &str = "web/vendor/pdfjs";

/// Lists the files of pdf.js, whose nearly 200 names would be noise in the source.
fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed={VENDOR}");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default()).join(VENDOR);
    let mut files = Vec::new();
    collect(&root, &mut files)?;
    files.sort();
    let mut code = "pub static PDFJS: &[(&str, &[u8])] = &[\n".to_owned();
    for file in files {
        let name = file.strip_prefix(&root).unwrap_or(&file);
        let _ = writeln!(code, "({:?}, include_bytes!({file:?})),", name);
    }
    code.push_str("];\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap_or_default());
    fs::write(out.join("pdfjs.rs"), code)
}

fn collect(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, files)?;
        } else if !path.ends_with(".DS_Store") {
            files.push(path);
        }
    }
    Ok(())
}
