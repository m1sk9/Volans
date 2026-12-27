use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

const VENDOR: &str = "web/vendor/pdfjs";
const TSCONFIG: &str = "web/tsconfig.json";
const TOOLS: &str = "mise.toml";

fn main() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap_or_default());
    list_pdfjs(&out)?;
    if let Err(message) = compile_scripts(&out.join("web")) {
        for line in message.lines() {
            println!("cargo::error={line}");
        }
    }
    Ok(())
}

fn compile_scripts(out: &Path) -> Result<(), String> {
    for input in ["web/src", TSCONFIG, TOOLS] {
        println!("cargo::rerun-if-changed={input}");
    }
    let tools = fs::read_to_string(TOOLS).map_err(|error| format!("{TOOLS}: {error}"))?;
    let pinned = tools
        .split_once("[tools.\"http:typescript\"]")
        .and_then(|(_, tool)| tool.split_once("version = \""))
        .and_then(|(_, version)| version.split_once('"'))
        .map(|(version, _)| version)
        .ok_or_else(|| format!("{TOOLS} does not pin the version of TypeScript"))?;
    let help = format!(
        "Building Volans needs TypeScript {pinned} as `tsc` on PATH.\n\
         With mise: run `mise trust` and `mise install`, then build with `mise exec -- cargo build`.\n\
         Without mise: run `scripts/install-typescript.sh <new folder>`, then add `<new folder>/lib` to PATH."
    );

    // Another version could compile the same source into different scripts.
    let found = Command::new("tsc")
        .arg("--version")
        .output()
        .map_err(|error| format!("Could not run `tsc`: {error}\n{help}"))?;
    if !found.status.success() {
        let reason = String::from_utf8_lossy(&found.stderr);
        let reason = reason.trim_end();
        return Err(format!("`tsc --version` failed\n{reason}\n{help}"));
    }
    let version = String::from_utf8_lossy(&found.stdout);
    if version.trim().strip_prefix("Version ") != Some(pinned) {
        return Err(format!("Found another `tsc`: {}\n{help}", version.trim()));
    }

    // tsc does not delete the output of a source file that is gone.
    if out.exists() {
        fs::remove_dir_all(out).map_err(|error| format!("Could not clear old scripts: {error}"))?;
    }
    let compiled = Command::new("tsc")
        .args(["-p", TSCONFIG, "--noEmit", "false", "--outDir"])
        .arg(out)
        .output()
        .map_err(|error| format!("Could not run `tsc`: {error}"))?;
    if !compiled.status.success() {
        return Err(format!(
            "Could not compile web/src\n{}{}",
            String::from_utf8_lossy(&compiled.stdout),
            String::from_utf8_lossy(&compiled.stderr)
        ));
    }
    Ok(())
}

/// Lists the files of pdf.js, whose nearly 200 names would be noise in the source.
fn list_pdfjs(out: &Path) -> io::Result<()> {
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
