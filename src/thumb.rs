use crate::media::ImageKind;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, ImageResult, Limits, Rgb, RgbImage,
};
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Raise this when the output changes, so that stored thumbnails are remade.
pub const VERSION: u8 = 1;
pub const LONG_EDGE: u32 = 800;
/// Enough for an A3 sheet scanned at 600 dpi.
pub const MAX_PIXELS: u64 = 80_000_000;
/// For a cover drawn by a browser, which has no reason to send a larger one.
const MAX_DRAWN_PIXELS: u64 = LONG_EDGE as u64 * LONG_EDGE as u64;
const QUALITY: u8 = 82;
/// Most headers fit in the first, and a large EXIF or colour profile in the second.
const JPEG_HEADS: [u64; 2] = [32 * 1024, 256 * 1024];
const MAX_PROFILE: usize = 64 * 1024;

/// As displayed, that is, after applying the EXIF orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn is_wide(self) -> bool {
        self.width > self.height
    }
}

/// Reads only the header. `None` when it makes no sense.
pub fn measure(kind: ImageKind, mut file: impl Read + Seek) -> Option<Size> {
    without_panic(|| {
        // The JPEG decoder reads its whole input even for the dimensions.
        if kind == ImageKind::Jpeg {
            for length in JPEG_HEADS {
                let mut head = Vec::new();
                file.by_ref().take(length).read_to_end(&mut head).ok()?;
                file.rewind().ok()?;
                if let Ok(size) = size(reader(kind, Cursor::new(head))) {
                    return Some(size);
                }
            }
        }
        size(reader(kind, BufReader::new(file))).ok()
    })
    .filter(|size| size.pixels() > 0)
}

/// Makes a JPEG that fits in a `LONG_EDGE` square, never larger than the original.
pub fn render(kind: ImageKind, body: &[u8]) -> Option<Vec<u8>> {
    render_within(MAX_PIXELS, kind, body, Profile::Kept)
}

/// Makes the thumbnail of a PDF from the JPEG that a browser drew of it, and its
/// size. The input can be anything, so none of its bytes are kept.
pub fn render_drawn(body: &[u8]) -> Option<(Vec<u8>, Size)> {
    let body = render_within(MAX_DRAWN_PIXELS, ImageKind::Jpeg, body, Profile::Dropped)?;
    let size = measure(ImageKind::Jpeg, Cursor::new(&body))?;
    Some((body, size))
}

/// What happens to the colour profile of the original.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Kept,
    Dropped,
}

fn render_within(
    max_pixels: u64,
    kind: ImageKind,
    body: &[u8],
    profile: Profile,
) -> Option<Vec<u8>> {
    without_panic(|| {
        let mut decoder = reader(kind, Cursor::new(body)).into_decoder().ok()?;
        let (width, height) = decoder.dimensions();
        // The memory limit alone would not do: decoders may not count their
        // own working memory, such as the coefficients of a progressive JPEG.
        if (Size { width, height }).pixels() > max_pixels {
            return None;
        }
        let mut remaining = limits();
        remaining.reserve(decoder.total_bytes()).ok()?;
        decoder.set_limits(remaining).ok()?;
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let profile = match profile {
            Profile::Kept => decoder.icc_profile().ok().flatten(),
            Profile::Dropped => None,
        };
        let mut image = shrink(DynamicImage::from_decoder(decoder).ok()?);
        image.apply_orientation(orientation);
        encode(&on_white(&image), profile).ok()
    })
}

fn reader<R: BufRead + Seek>(kind: ImageKind, input: R) -> ImageReader<R> {
    let format = match kind {
        ImageKind::Jpeg => ImageFormat::Jpeg,
        ImageKind::Png => ImageFormat::Png,
        ImageKind::Webp => ImageFormat::WebP,
        ImageKind::Gif => ImageFormat::Gif,
    };
    let mut reader = ImageReader::with_format(input, format);
    reader.limits(limits());
    reader
}

fn limits() -> Limits {
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MAX_PIXELS * 4);
    limits
}

fn size<R: BufRead + Seek>(reader: ImageReader<R>) -> ImageResult<Size> {
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    let sideways = matches!(
        decoder.orientation().unwrap_or(Orientation::NoTransforms),
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Ok(if sideways {
        Size {
            width: height,
            height: width,
        }
    } else {
        Size { width, height }
    })
}

fn shrink(image: DynamicImage) -> DynamicImage {
    let long = image.width().max(image.height());
    if long <= LONG_EDGE {
        return image;
    }
    let scaled = |edge: u32| {
        let ratio = f64::from(LONG_EDGE) / f64::from(long);
        ((f64::from(edge) * ratio).round() as u32).max(1)
    };
    let (width, height) = (scaled(image.width()), scaled(image.height()));
    // Not `resize_exact` alone: its cost and memory grow with the original.
    let coarse = LONG_EDGE * 2;
    let image = if long > coarse {
        image.thumbnail(coarse, coarse)
    } else {
        image
    };
    image.resize_exact(width, height, FilterType::CatmullRom)
}

/// JPEG has no transparency, and dropping it would reveal arbitrary colours.
fn on_white(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let image = image.to_rgba8();
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [red, green, blue, alpha] = image.get_pixel(x, y).0;
        let alpha = u16::from(alpha);
        Rgb([red, green, blue]
            .map(|value| ((u16::from(value) * alpha + 255 * (255 - alpha)) / 255) as u8))
    })
}

fn encode(image: &RgbImage, profile: Option<Vec<u8>>) -> ImageResult<Vec<u8>> {
    let mut body = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut body, QUALITY);
    // The pixels are RGB by now, so a grey or CMYK profile no longer fits them.
    if let Some(profile) = profile
        && profile.len() <= MAX_PROFILE
        && profile.get(16..20) == Some(b"RGB ")
    {
        let _ = image::ImageEncoder::set_icc_profile(&mut encoder, profile);
    }
    encoder.encode_image(image)?;
    Ok(body)
}

fn without_panic<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, Rgba, RgbaImage};

    const KINDS: [(ImageKind, ImageFormat); 4] = [
        (ImageKind::Jpeg, ImageFormat::Jpeg),
        (ImageKind::Png, ImageFormat::Png),
        (ImageKind::Webp, ImageFormat::WebP),
        (ImageKind::Gif, ImageFormat::Gif),
    ];

    fn encoded(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
        let mut body = Cursor::new(Vec::new());
        image.into().write_to(&mut body, format).unwrap();
        body.into_inner()
    }

    fn half_red(width: u32, height: u32) -> RgbImage {
        RgbImage::from_fn(width, height, |x, _| {
            Rgb(if x < width / 2 {
                [220, 0, 0]
            } else {
                [0, 0, 220]
            })
        })
    }

    /// A little-endian TIFF block with nothing but the orientation tag.
    fn exif(orientation: u8) -> Vec<u8> {
        let mut block = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        block.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
        block
    }

    fn jpeg_with_orientation(image: &RgbImage, orientation: u8) -> Vec<u8> {
        let mut body = Vec::new();
        let mut encoder = JpegEncoder::new(&mut body);
        encoder.set_exif_metadata(exif(orientation)).unwrap();
        encoder.encode_image(image).unwrap();
        body
    }

    fn decoded(body: &[u8]) -> RgbImage {
        image::load_from_memory_with_format(body, ImageFormat::Jpeg)
            .unwrap()
            .into_rgb8()
    }

    #[test]
    fn every_supported_format_is_measured_and_shrunk_in_proportion() {
        for (kind, format) in KINDS {
            let body = encoded(half_red(1200, 1800), format);
            let size = measure(kind, Cursor::new(&body)).unwrap();
            assert_eq!((size.width, size.height), (1200, 1800), "{kind:?}");
            let thumb = decoded(&render(kind, &body).unwrap());
            assert_eq!(thumb.dimensions(), (533, 800), "{kind:?}");
        }
    }

    #[test]
    fn a_small_original_is_not_enlarged() {
        let body = encoded(half_red(60, 40), ImageFormat::Png);
        let thumb = decoded(&render(ImageKind::Png, &body).unwrap());
        assert_eq!(thumb.dimensions(), (60, 40));
    }

    #[test]
    fn an_extremely_narrow_original_keeps_at_least_one_pixel() {
        let body = encoded(half_red(2, 9000), ImageFormat::Png);
        let thumb = decoded(&render(ImageKind::Png, &body).unwrap());
        assert_eq!(thumb.dimensions(), (1, 800));
    }

    #[test]
    fn the_exif_orientation_is_applied_to_the_size_and_the_picture() {
        // 6: the camera was held so that the left edge is the top.
        let body = jpeg_with_orientation(&half_red(1600, 1000), 6);

        let size = measure(ImageKind::Jpeg, Cursor::new(&body)).unwrap();
        assert_eq!((size.width, size.height), (1000, 1600));
        let thumb = decoded(&render(ImageKind::Jpeg, &body).unwrap());
        assert_eq!(thumb.dimensions(), (500, 800));
        assert!(thumb.get_pixel(250, 100)[0] > 150, "red on top");
        assert!(thumb.get_pixel(250, 700)[2] > 150, "blue at the bottom");
    }

    #[test]
    fn transparent_parts_become_white() {
        let clear = RgbaImage::from_pixel(10, 10, Rgba([0, 0, 0, 0]));
        let body = encoded(clear, ImageFormat::Png);
        let thumb = decoded(&render(ImageKind::Png, &body).unwrap());
        assert!(thumb.pixels().all(|pixel| pixel.0.iter().all(|&v| v > 250)));
    }

    #[test]
    fn broken_images_give_nothing_instead_of_failing() {
        for (kind, format) in KINDS {
            let whole = encoded(half_red(300, 300), format);
            for body in [&whole[..16], &[&whole[..20], &[0xff; 200]].concat()] {
                assert_eq!(render(kind, body), None, "{kind:?}");
                assert_eq!(measure(kind, Cursor::new(body)), None, "{kind:?}");
            }
        }
    }

    #[test]
    fn an_image_that_claims_to_be_huge_is_refused_before_decoding() {
        let mut body = encoded(half_red(8, 8), ImageFormat::Png);
        body[16..20].copy_from_slice(&60_000_u32.to_be_bytes());
        body[20..24].copy_from_slice(&60_000_u32.to_be_bytes());
        let crc = crc32(&body[12..29]);
        body[29..33].copy_from_slice(&crc.to_be_bytes());

        assert_eq!(render(ImageKind::Png, &body), None);
    }

    #[test]
    fn a_drawn_cover_is_made_anew_and_measured() {
        let body = jpeg_with_orientation(&half_red(800, 600), 1);

        let (made, size) = render_drawn(&body).unwrap();

        assert_eq!((size.width, size.height), (800, 600));
        assert_eq!(decoded(&made).dimensions(), (800, 600));
        assert_ne!(made, body);
        assert!(!made.windows(4).any(|part| part == b"Exif"));
    }

    #[test]
    fn only_a_drawn_cover_loses_its_colour_profile() {
        let mut profile = vec![0; 200];
        profile[16..20].copy_from_slice(b"RGB ");
        let mut body = Vec::new();
        let mut encoder = JpegEncoder::new(&mut body);
        encoder.set_icc_profile(profile).unwrap();
        encoder.encode_image(&half_red(80, 60)).unwrap();
        let has_profile = |made: &[u8]| made.windows(11).any(|part| part == b"ICC_PROFILE");

        assert!(has_profile(&render(ImageKind::Jpeg, &body).unwrap()));
        assert!(!has_profile(&render_drawn(&body).unwrap().0));
    }

    #[test]
    fn a_drawn_cover_must_be_a_jpeg_no_larger_than_a_thumbnail() {
        let large = encoded(half_red(801, 800), ImageFormat::Jpeg);
        let png = encoded(half_red(80, 60), ImageFormat::Png);
        for body in [large.as_slice(), &png, b"%PDF-1.7", b""] {
            assert_eq!(render_drawn(body), None);
        }
    }

    #[test]
    fn a_jpeg_header_longer_than_the_first_read_is_still_measured() {
        let plain = encoded(half_red(30, 20), ImageFormat::Jpeg);
        let mut body = plain[..2].to_vec();
        for _ in 0..5 {
            body.extend([0xff, 0xef, 0xff, 0xff]);
            body.extend([0; 0xfffd]);
        }
        body.extend(&plain[2..]);
        assert!(body.len() as u64 > JPEG_HEADS[1]);

        let size = measure(ImageKind::Jpeg, Cursor::new(&body)).unwrap();
        assert_eq!((size.width, size.height), (30, 20));
    }

    fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0, |crc, &byte| {
            (0..8).fold(crc ^ u32::from(byte), |crc, _| {
                (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
            })
        })
    }
}
