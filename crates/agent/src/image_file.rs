// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::{MAXIMUM_IMAGE_PIXELS, MAXIMUM_SOURCE_IMAGE_BYTES};
use image::{ImageFormat, ImageReader};
use std::{fs::File, io::BufReader, path::Path};

/// What a file is to an image paste.
#[derive(Debug, PartialEq, Eq)]
pub enum Inspection {
    /// An image that can be attached.
    Image,
    /// Not an image (or not a file): a pasted path stays text.
    NotAnImage,
    /// An image that cannot be attached, and why.
    Refused(String),
}

/// Whether `path` is a file whose content reads as an image.
pub fn is_image(path: &Path) -> bool {
    path.is_file() && guessed_reader(path).is_some_and(|reader| reader.format().is_some())
}

/// Whether the file at `path` can be attached as an image.
pub fn inspect(path: &Path) -> Inspection {
    // A FIFO or a device would block the read.
    let Some(metadata) = path.metadata().ok().filter(|metadata| metadata.is_file()) else {
        return Inspection::NotAnImage;
    };
    let Some(reader) = guessed_reader(path) else {
        return Inspection::NotAnImage;
    };
    let name = file_name(path);
    match reader.format() {
        None => return Inspection::NotAnImage,
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP) => {}
        Some(_) => {
            return Inspection::Refused(format!(
                "{name} is not a PNG, JPEG, GIF or WebP image, the formats a model is sent."
            ))
        }
    }
    if path.to_str().is_none() {
        return Inspection::Refused(format!("The path of {name} is not UTF-8."));
    }
    if metadata.len() > MAXIMUM_SOURCE_IMAGE_BYTES as u64 {
        return Inspection::Refused(format!(
            "{name} is too large to attach: {}, at most {}.",
            megabytes(metadata.len()),
            megabytes(MAXIMUM_SOURCE_IMAGE_BYTES as u64)
        ));
    }
    match reader.into_dimensions() {
        Ok((width, height)) => match check_pixels(width, height) {
            Ok(()) => Inspection::Image,
            Err(why) => Inspection::Refused(format!("{name} {why}")),
        },
        Err(error) => Inspection::Refused(format!("{name} cannot be read as an image: {error}.")),
    }
}

/// `Err` with why when an image of `width` by `height` is too large.
pub fn check_pixels(width: u32, height: u32) -> Result<(), String> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err("is empty (no pixels).".to_string());
    }
    if pixels > MAXIMUM_IMAGE_PIXELS {
        return Err(format!(
            "is too large to attach: {width}×{height} pixels, at most {} million.",
            MAXIMUM_IMAGE_PIXELS / 1_000_000
        ));
    }
    Ok(())
}
/// What the transcript calls the image at `path`: its file's name.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".to_string())
}

/// A reader of `path` whose format is the content's, never the name's.
fn guessed_reader(path: &Path) -> Option<ImageReader<BufReader<File>>> {
    let mut reader = ImageReader::open(path).ok()?;
    reader.clear_format();
    reader.with_guessed_format().ok()
}

pub fn megabytes(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}
