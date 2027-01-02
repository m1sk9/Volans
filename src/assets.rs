include!(concat!(env!("OUT_DIR"), "/pdfjs.rs"));

pub struct Asset {
    pub mime: &'static str,
    pub body: &'static [u8],
    /// Whether this is the script of the pdf.js worker.
    pub is_pdf_worker: bool,
}

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const WORKER: &str = "pdf.worker.min.mjs";

macro_rules! script {
    ($name:literal) => {
        (
            concat!($name, ".js"),
            JS,
            include_bytes!(concat!(env!("OUT_DIR"), "/web/", $name, ".js")).as_slice(),
        )
    };
}

const OWN: &[(&str, &str, &[u8])] = &[
    ("style.css", CSS, include_bytes!("../web/static/style.css")),
    script!("before"),
    script!("comeback"),
    script!("confirm"),
    script!("covers"),
    script!("drawer"),
    script!("hiding"),
    script!("images"),
    script!("layout"),
    script!("list"),
    script!("nav"),
    script!("pages"),
    script!("pdf"),
    script!("pick"),
    script!("place"),
    script!("progress"),
    script!("ranges"),
    script!("reader"),
    script!("remember"),
    script!("renewal"),
    script!("search"),
    script!("spread"),
    script!("swipe"),
    script!("top"),
    script!("trail"),
    script!("undrawn"),
    script!("whole"),
];

pub fn own(name: &str) -> Option<Asset> {
    OWN.iter()
        .find(|(own, _, _)| *own == name)
        .map(|&(_, mime, body)| Asset {
            mime,
            body,
            is_pdf_worker: false,
        })
}

pub fn pdfjs(name: &str) -> Option<Asset> {
    PDFJS
        .iter()
        .find(|(path, _)| *path == name)
        .map(|&(path, body)| Asset {
            mime: match path.rsplit_once('.') {
                Some((_, "js" | "mjs")) => JS,
                Some((_, "wasm")) => "application/wasm",
                _ => "application/octet-stream",
            },
            body,
            is_pdf_worker: path == WORKER,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn pdfjs_is_exactly_what_the_checksums_say() {
        let mut listed: Vec<_> = include_str!("../web/vendor/pdfjs.sha256")
            .lines()
            .filter_map(|line| line.split_once("  pdfjs/"))
            .map(|(sum, name)| (name.to_owned(), sum.to_owned()))
            .collect();
        listed.sort();
        let mut embedded: Vec<_> = PDFJS
            .iter()
            .map(|(name, body)| {
                let sum: String = Sha256::digest(body)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                ((*name).to_owned(), sum)
            })
            .collect();
        embedded.sort();
        assert_eq!(listed, embedded);
        assert!(pdfjs(WORKER).unwrap().is_pdf_worker);
    }

    #[test]
    fn no_font_under_the_gpl_is_embedded() {
        assert!(
            PDFJS
                .iter()
                .all(|(name, _)| !name.to_uppercase().contains("LIBERATION"))
        );
    }
}
