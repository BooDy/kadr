//! Downscaling for downloaded artwork.
//!
//! Public metadata sources (IMDb, Wikipedia, TVMaze) hand out original-resolution images that
//! are often several megabytes and thousands of pixels tall. Serving those to TV clients makes
//! them decode dozens of huge JPEGs per screen, which starves input handling. Artwork is
//! therefore stored at a display-appropriate size.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat, ImageReader};

use super::artwork::ArtworkSlot;

/// Bounding box for posters (2:3). Cards render ~200–300 px wide; 600×900 stays sharp on 4K UIs.
pub const POSTER_MAX_DIMENSIONS: (u32, u32) = (600, 900);
/// Bounding box for full-screen backdrops.
pub const BACKDROP_MAX_DIMENSIONS: (u32, u32) = (1920, 1080);
/// JPEG quality used when re-encoding.
pub const ARTWORK_JPEG_QUALITY: u8 = 85;

pub fn max_dimensions(slot: ArtworkSlot) -> (u32, u32) {
    match slot {
        ArtworkSlot::Poster => POSTER_MAX_DIMENSIONS,
        ArtworkSlot::Backdrop => BACKDROP_MAX_DIMENSIONS,
    }
}

/// Result of [`downscale_artwork`]: the bytes to store and the file extension they need.
#[derive(Debug)]
pub struct ProcessedArtwork {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
}

/// Downscales `bytes` to fit within `max` (preserving aspect ratio) and re-encodes as JPEG.
///
/// Returns `None` when the image already fits (keep the original bytes) or cannot be decoded
/// (keep the original rather than fail the download).
pub fn downscale_artwork(bytes: &[u8], max: (u32, u32)) -> Option<ProcessedArtwork> {
    let img = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let (w, h) = img.dimensions();
    if w <= max.0 && h <= max.1 {
        return None;
    }
    let resized = img.resize(max.0, max.1, FilterType::Triangle);
    encode_jpeg(&resized).map(|bytes| ProcessedArtwork { bytes, ext: "jpg" })
}

fn encode_jpeg(img: &DynamicImage) -> Option<Vec<u8>> {
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, ARTWORK_JPEG_QUALITY)
        .encode_image(&rgb)
        .ok()?;
    Some(out)
}

/// Downscales an artwork file that is already on disk, in place (same path and format), so
/// database `poster_path`/`backdrop_path` references stay valid.
///
/// Returns `Ok(true)` when the file was rewritten.
pub fn downscale_file_in_place(path: &Path, max: (u32, u32)) -> std::io::Result<bool> {
    let format = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpg" | "jpeg") => ImageFormat::Jpeg,
        Some("png") => ImageFormat::Png,
        // WebP encoding in `image` is lossless-only and would usually grow the file.
        _ => return Ok(false),
    };

    // Header-only probe so already-small files cost almost nothing on repeat sweeps.
    match image::image_dimensions(path) {
        Ok((w, h)) if w > max.0 || h > max.1 => {}
        _ => return Ok(false),
    }

    let bytes = std::fs::read(path)?;
    let Ok(img) = image::load_from_memory(&bytes) else {
        return Ok(false);
    };
    let (w, h) = img.dimensions();
    if w <= max.0 && h <= max.1 {
        return Ok(false);
    }
    let resized = img.resize(max.0, max.1, FilterType::Triangle);
    let out = match format {
        ImageFormat::Jpeg => match encode_jpeg(&resized) {
            Some(b) => b,
            None => return Ok(false),
        },
        _ => {
            let mut buf = Cursor::new(Vec::new());
            if resized.write_to(&mut buf, ImageFormat::Png).is_err() {
                return Ok(false);
            }
            buf.into_inner()
        }
    };

    let tmp: PathBuf = path.with_extension(format!("{}.shrink.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, &out)?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    fn jpeg_of(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(w, h, Rgb([200u8, 40, 40])));
        encode_jpeg(&img).unwrap()
    }

    #[test]
    fn downscales_oversized_poster_to_fit_bounding_box() {
        let big = jpeg_of(2000, 3000);
        let out = downscale_artwork(&big, POSTER_MAX_DIMENSIONS).expect("should downscale");
        assert_eq!(out.ext, "jpg");
        let img = image::load_from_memory(&out.bytes).unwrap();
        assert_eq!(img.dimensions(), (600, 900));
        assert!(out.bytes.len() < big.len());
    }

    #[test]
    fn keeps_images_that_already_fit_and_undecodable_bytes() {
        assert!(downscale_artwork(&jpeg_of(400, 600), POSTER_MAX_DIMENSIONS).is_none());
        assert!(downscale_artwork(b"not an image", POSTER_MAX_DIMENSIONS).is_none());
    }

    #[test]
    fn shrinks_existing_file_in_place_keeping_path_and_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("item_1_poster.jpg");
        std::fs::write(&path, jpeg_of(1500, 2250)).unwrap();

        assert!(downscale_file_in_place(&path, POSTER_MAX_DIMENSIONS).unwrap());
        let img = image::open(&path).unwrap();
        assert_eq!(img.dimensions(), (600, 900));
        // Second pass is a no-op.
        assert!(!downscale_file_in_place(&path, POSTER_MAX_DIMENSIONS).unwrap());
        // No temp files left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
