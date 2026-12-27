//! Fills a folder with made-up works whose pages show nothing but their number.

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
    Ok(())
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
