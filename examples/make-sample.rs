//! Fills a folder with made-up works whose pages show nothing but their number,
//! and a PDF.

use image::{Rgb, RgbImage};
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

const GLYPHS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];
const INK: [u8; 3] = [40, 44, 52];
const SHAPES: [(u32, u32); 5] = [
    (1400, 2000),
    (1500, 2100),
    (1400, 1980),
    (2000, 1400),
    (1600, 2000),
];
const AUTHORS: [&str; 4] = ["作者 A", "作者 B", "作者 C", "作者 D"];

fn page(number: usize, work: usize, (width, height): (u32, u32)) -> RgbImage {
    let digits: Vec<usize> = number
        .to_string()
        .bytes()
        .map(|digit| usize::from(digit - b'0'))
        .collect();
    let dot = width.min(height) / 12;
    let columns = digits.len() as u32 * 4 - 1;
    let (left, top) = ((width - columns * dot) / 2, (height - 5 * dot) / 2);
    let paper = [0, 85, 170].map(|phase| 190 + ((work * 47 + phase) % 60) as u32);
    RgbImage::from_fn(width, height, |x, y| {
        if x >= left && y >= top {
            let (column, line) = ((x - left) / dot, (y - top) / dot);
            let glyph = digits.get(column as usize / 4);
            if line < 5
                && column % 4 < 3
                && glyph
                    .is_some_and(|&digit| GLYPHS[digit][line as usize] >> (2 - column % 4) & 1 == 1)
            {
                return Rgb(INK);
            }
        }
        Rgb(paper.map(|value| (value - 60 * y / height) as u8))
    })
}

/// A PDF whose Japanese font is named but not included, with one
/// landscape page.
fn pdf(pages: usize) -> Vec<u8> {
    const FIRST_PAGE: usize = 7;
    let utf16 = |text: &str| -> String {
        text.encode_utf16()
            .map(|unit| format!("{unit:04X}"))
            .collect()
    };
    let kids: Vec<_> = (0..pages)
        .map(|page| format!("{} 0 R", FIRST_PAGE + page * 2))
        .collect();
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        format!("<</Type/Pages/Count {pages}/Kids[{}]>>", kids.join(" ")),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
        "<</Type/Font/Subtype/Type0/BaseFont/HeiseiMin-W3/Encoding/UniJIS-UTF16-H\
         /DescendantFonts[5 0 R]>>"
            .to_owned(),
        "<</Type/Font/Subtype/CIDFontType0/BaseFont/HeiseiMin-W3/DW 1000/FontDescriptor 6 0 R\
         /CIDSystemInfo<</Registry(Adobe)/Ordering(Japan1)/Supplement 2>>>>"
            .to_owned(),
        "<</Type/FontDescriptor/FontName/HeiseiMin-W3/Flags 4/FontBBox[0 -120 1000 880]\
         /ItalicAngle 0/Ascent 880/Descent -120/CapHeight 700/StemV 80>>"
            .to_owned(),
    ];
    for page in 0..pages {
        let (width, height) = if page == 5 { (842, 595) } else { (420, 595) };
        let text = utf16("見本の PDF");
        let drawing = format!(
            "BT /J 24 Tf 40 {} Td <{text}> Tj ET BT /H 120 Tf {} 240 Td ({}) Tj ET",
            height - 60,
            width / 2 - 60,
            page + 1,
        );
        let content = objects.len() + 2;
        objects.push(format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]/Contents {content} 0 R\
             /Resources<</Font<</H 3 0 R/J 4 0 R>>>>>>"
        ));
        objects.push(format!(
            "<</Length {}>>\nstream\n{drawing}\nendstream",
            drawing.len()
        ));
    }

    let mut file = "%PDF-1.7\n".to_owned();
    let mut table = "0000000000 65535 f \n".to_owned();
    for (number, object) in (1..).zip(&objects) {
        table.push_str(&format!("{:010} 00000 n \n", file.len()));
        file.push_str(&format!("{number} 0 obj\n{object}\nendobj\n"));
    }
    let (start, size) = (file.len(), objects.len() + 1);
    file.push_str(&format!(
        "xref\n0 {size}\n{table}trailer\n<</Size {size}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n"
    ));
    file.into_bytes()
}

fn make(root: &Path, works: usize) -> io::Result<()> {
    // Not left at the current time: the scanner would defer the folders as
    // copies in progress.
    let settled = SystemTime::now() - Duration::from_secs(600);
    for work in 0..works {
        let folder = root
            .join(AUTHORS[work % AUTHORS.len()])
            .join(format!("見本 {}", work + 1));
        fs::create_dir_all(&folder)?;
        for number in 1..=3 + work % 5 {
            let path = folder.join(format!("{number}.jpg"));
            page(number, work, SHAPES[work % SHAPES.len()])
                .save(&path)
                .map_err(io::Error::other)?;
            File::open(&path)?.set_modified(settled)?;
        }
        File::open(&folder)?.set_modified(settled)?;
    }
    let path = root.join("見本の PDF.pdf");
    fs::write(&path, pdf(12))?;
    File::open(&path)?.set_modified(settled)?;
    File::open(root)?.set_modified(settled)
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let root = args.next();
    let works = args
        .next()
        .map_or(Some(8), |count| count.to_str()?.parse().ok());
    let (Some(root), Some(works)) = (root, works) else {
        eprintln!("usage: cargo run --example make-sample -- <folder> [works]");
        return ExitCode::from(2);
    };
    match make(Path::new(&root), works) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
