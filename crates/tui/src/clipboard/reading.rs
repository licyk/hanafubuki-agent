// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::image_file::{self, ImageDirectory, Inspection};
use super::paste::{read_clipboard, ClipboardContent, ClipboardError, ReadClipboard};
use crate::user_message::{ImageSource, MessageImage};
use parking_lot::Mutex;
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
};

#[derive(Debug)]
pub(crate) enum Read {
    Text(String),
    Image(MessageImage),
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    Key,
    RightClick,
    EmptyPaste,
}

#[derive(Debug)]
pub(crate) enum Source {
    Path(PathBuf),
    Clipboard {
        quiet: bool,
        refusal: Option<String>,
    },
}

pub(crate) type Outcome = Result<Read, String>;

/// The only shared state between a paste and undo snapshots of its anchor.
/// Dropping the last draft also releases an unread temporary image.
#[derive(Clone, Debug, Default)]
pub(crate) struct Slot(Arc<OnceLock<Outcome>>);

impl PartialEq for Slot {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Slot {
    pub(crate) fn finish(&self, value: Outcome) {
        let _ = self.0.set(value);
    }
    pub(crate) fn result(&self) -> Option<&Outcome> {
        self.0.get()
    }
}

pub(crate) struct Job {
    pub(crate) slot: Slot,
    pub(crate) source: Source,
}

#[derive(Clone)]
pub(crate) struct Reader {
    pub(crate) read: ReadClipboard,
    pub(crate) directory: Arc<Mutex<ImageDirectory>>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            read: Arc::new(read_clipboard),
            directory: Default::default(),
        }
    }
}

impl Reader {
    pub(crate) fn run(&self, source: Source) -> Outcome {
        let (quiet, refusal) = match source {
            Source::Path(path) => return inspect(path, false),
            Source::Clipboard { quiet, refusal } => (quiet, refusal),
        };
        match (self.read)(){
            Ok(ClipboardContent::Text(text))=>Ok(if quiet {Read::Unchanged}else{Read::Text(text)}),
            Err(_) if quiet=>Ok(Read::Unchanged),
            Err(ClipboardError::Empty)=>Err("There is no image on the clipboard.".to_string()),
            Err(ClipboardError::Unavailable(why))=>Err(format!("The clipboard cannot be read ({why}); save the image to a file and paste its path instead.")),
            Ok(_) if refusal.is_some()=>Err(refusal.unwrap_or_default()),
            Ok(ClipboardContent::ImageFile(path))=>inspect(path,true),
            Ok(ClipboardContent::Pixels(pixels))=>{
                let png=image_file::encode_png(&pixels)?;
                let path=self.directory.lock().save(&png).map_err(|error|format!("The clipboard's image could not be saved to a temporary file: {error}."))?;
                Ok(Read::Image(MessageImage{name:image_file::file_name(&path),source:ImageSource::pasted(path)}))
            }

        }
    }
}

fn inspect(path: PathBuf, clipboard: bool) -> Outcome {
    match image_file::inspect(&path) {
        Inspection::Image => Ok(Read::Image(image_file::file_image(&path))),
        Inspection::NotAnImage if clipboard => Err(format!(
            "{} on the clipboard is not an image.",
            image_file::file_name(&path)
        )),
        Inspection::NotAnImage => Ok(Read::Unchanged),
        Inspection::Refused(why) => Err(why),
    }
}
