use std::io::Read;

pub const HEAD_LEN: u64 = 16;

// A page is read into memory to serve it, so one file must not exhaust it.
pub const MAX_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Jpeg,
    Png,
    Webp,
    Gif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Image(ImageKind),
    Pdf,
    Unknown,
}

impl ImageKind {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }

    pub fn from_mime(mime: &str) -> Option<Self> {
        [Self::Jpeg, Self::Png, Self::Webp, Self::Gif]
            .into_iter()
            .find(|kind| kind.mime() == mime)
    }
}

pub fn detect(head: &[u8]) -> FileKind {
    if head.starts_with(b"\xff\xd8\xff") {
        FileKind::Image(ImageKind::Jpeg)
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        FileKind::Image(ImageKind::Png)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        FileKind::Image(ImageKind::Gif)
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        FileKind::Image(ImageKind::Webp)
    } else if head.starts_with(b"%PDF-") {
        FileKind::Pdf
    } else {
        FileKind::Unknown
    }
}

pub fn detect_reader(reader: impl Read) -> std::io::Result<FileKind> {
    let mut head = Vec::with_capacity(HEAD_LEN as usize);
    reader.take(HEAD_LEN).read_to_end(&mut head)?;
    Ok(detect(&head))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_images_are_detected_by_leading_bytes() {
        let cases: [(&[u8], ImageKind); 5] = [
            (b"\xff\xd8\xff\xe0", ImageKind::Jpeg),
            (b"\x89PNG\r\n\x1a\n", ImageKind::Png),
            (b"GIF87a", ImageKind::Gif),
            (b"GIF89a", ImageKind::Gif),
            (b"RIFF\0\0\0\0WEBPVP8 ", ImageKind::Webp),
        ];
        for (head, kind) in cases {
            assert_eq!(detect(head), FileKind::Image(kind));
            assert_eq!(ImageKind::from_mime(kind.mime()), Some(kind));
        }
    }

    #[test]
    fn svg_html_and_other_riff_files_are_unknown() {
        for head in [
            b"<svg xmlns=".as_slice(),
            b"<?xml version=",
            b"<!doctype html>",
            b"RIFF\0\0\0\0WAVEfmt ",
            b"",
        ] {
            assert_eq!(detect(head), FileKind::Unknown);
        }
    }

    #[test]
    fn pdf_is_recognized_separately() {
        assert_eq!(detect(b"%PDF-1.7"), FileKind::Pdf);
    }
}
