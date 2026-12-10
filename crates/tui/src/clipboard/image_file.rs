// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What a pasted image must be to be attached, and where a clipboard
//! image's copy is kept. The Agent stages a message's images under limits
//! (`prepare_and_stage_images`: PNG, JPEG, GIF or WebP, at most
//! `MAXIMUM_SOURCE_IMAGE_BYTES` and `MAXIMUM_IMAGE_PIXELS` each); checked
//! here at the paste, an image it would refuse is refused at once, and no
//! message is sent only to fail. A clipboard image is encoded to PNG into a
//! directory the run creates in the system's temporary directory when it
//! first needs it, removed with what it holds when the interface exits.

use crate::user_message::{ImageSource, MessageImage};
use hanafubuki_agent_client_types::image_file::megabytes;
pub(crate) use hanafubuki_agent_client_types::image_file::{
    check_pixels, file_name, inspect, is_image, Inspection,
};
use hanafubuki_agent_client_types::MAXIMUM_SOURCE_IMAGE_BYTES;
use image::ImageFormat;
use std::io;
use std::path::{Path, PathBuf};

/// `image` as PNG, refused when it is larger than an image the Agent reads.
pub(crate) fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>, String> {
    check_pixels(image.width(), image.height())
        .map_err(|why| format!("The clipboard's image {why}"))?;
    let mut png = io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|error| format!("The clipboard's image could not be encoded: {error}."))?;
    let png = png.into_inner();
    if png.len() > MAXIMUM_SOURCE_IMAGE_BYTES {
        return Err(format!(
            "The clipboard's image is too large to attach: {} as PNG, at most {}.",
            megabytes(png.len() as u64),
            megabytes(MAXIMUM_SOURCE_IMAGE_BYTES as u64)
        ));
    }
    Ok(png)
}

/// The run's directory of clipboard images.
#[derive(Default)]
pub(crate) struct ImageDirectory {
    directory: Option<tempfile::TempDir>,
    saved: usize,
}

impl ImageDirectory {
    /// Writes `png` as the next `clipboard-N.png`, creating the directory
    /// the first time.
    pub(crate) fn save(&mut self, png: &[u8]) -> io::Result<PathBuf> {
        let directory = match &mut self.directory {
            Some(directory) => directory,
            empty => empty.insert(
                tempfile::Builder::new()
                    .prefix("hanafubuki-agent-images-")
                    .tempdir()?,
            ),
        };
        self.saved += 1;
        let path = directory
            .path()
            .join(format!("clipboard-{}.png", self.saved));
        std::fs::write(&path, png)?;
        Ok(path)
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> Option<&Path> {
        self.directory.as_ref().map(tempfile::TempDir::path)
    }
}

/// A file of the person's, attached where it is, by its absolute path.
pub(crate) fn file_image(path: &Path) -> MessageImage {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    MessageImage {
        name: file_name(&path),
        source: ImageSource::File(path),
    }
}

#[cfg(test)]
mod tests;
