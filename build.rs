use std::path::Path;

const MODULES: [&str; 4] = ["nav.js", "pages.js", "progress.js", "reader.js"];

fn main() {
    for module in MODULES {
        let path = Path::new("web/dist").join(module);
        println!("cargo::rerun-if-changed={}", path.display());
        if !path.exists() {
            println!(
                "cargo::error={} is missing. Run `pnpm install` and `pnpm run build` first.",
                path.display()
            );
        }
    }
}
