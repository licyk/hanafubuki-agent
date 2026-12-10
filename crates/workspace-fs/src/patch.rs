use std::path::PathBuf;

use crate::{PatchHunkStart, WorkspaceFsError};

const BEGIN_PATCH: &str = "*** Begin Patch";
const END_PATCH: &str = "*** End Patch";
const ADD_FILE: &str = "*** Add File: ";
const DELETE_FILE: &str = "*** Delete File: ";
const UPDATE_FILE: &str = "*** Update File: ";
const MOVE_TO: &str = "*** Move to: ";
const END_OF_FILE: &str = "*** End of File";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PatchHunk {
    Add {
        path: PathBuf,
        content: String,
    },
    Delete {
        path: PathBuf,
    },
    Update {
        path: PathBuf,
        move_to: Option<PathBuf>,
        chunks: Vec<PatchChunk>,
    },
}

impl PatchHunk {
    pub(crate) fn paths(&self) -> (&std::path::Path, Option<&std::path::Path>) {
        match self {
            Self::Add { path, .. } | Self::Delete { path } => (path, None),
            Self::Update { path, move_to, .. } => (path, move_to.as_deref()),
        }
    }
}

/// A parsed patch: the file operations that may be applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedPatch {
    pub(crate) environment: Option<String>,
    pub(crate) hunks: Vec<PatchHunk>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChunkLineKind {
    Added,
    Removed,
    Context,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PatchChunk {
    context: Option<String>,
    old_lines: Vec<String>,
    new_lines: Vec<String>,
    end_of_file: bool,
    /// The chunk's lines in the order the model wrote them.
    ///
    /// `old_lines` and `new_lines` are split for matching, and splitting is
    /// lossy: a context line lands in both and a `+`/`-` run cannot be
    /// reinterleaved afterwards. The interface renders a diff, so it needs the
    /// original sequence — and it must be *this* parser's reading of it, not a
    /// second parser's guess.
    display: Vec<(ChunkLineKind, String)>,
}

impl PatchChunk {
    pub(crate) fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    pub(crate) fn display_lines(&self) -> &[(ChunkLineKind, String)] {
        &self.display
    }

    pub(crate) fn is_end_of_file(&self) -> bool {
        self.end_of_file
    }
}

pub(crate) fn parse_patch(input: &str) -> Result<ParsedPatch, WorkspaceFsError> {
    let lines: Vec<_> = input.trim().lines().collect();
    let lines = match lines.as_slice() {
        [first, inner @ .., last]
            if matches!(*first, "<<EOF" | "<<'EOF'" | "<<\"EOF\"") && last.ends_with("EOF") =>
        {
            inner
        }
        lines => lines,
    };
    if lines.first().map(|line| line.trim()) != Some(BEGIN_PATCH) {
        return invalid("the first line must be '*** Begin Patch'");
    }
    if lines.last().map(|line| line.trim()) != Some(END_PATCH) {
        return invalid("the last line must be '*** End Patch'");
    }

    parse_sections(&lines[..lines.len() - 1], false)
}

pub(crate) fn parse_streaming_patch(input: &str) -> Result<ParsedPatch, WorkspaceFsError> {
    if input
        .trim_end()
        .lines()
        .next_back()
        .is_some_and(|line| line.trim() == END_PATCH)
    {
        return parse_patch(input);
    }
    let (complete, _) = input.rsplit_once('\n').unwrap_or(("", input));
    let lines: Vec<_> = complete
        .split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    if lines.first().map(|line| line.trim()) != Some(BEGIN_PATCH) {
        return invalid("waiting for Begin Patch");
    }
    parse_sections(&lines, true)
}

fn parse_sections(lines: &[&str], streaming: bool) -> Result<ParsedPatch, WorkspaceFsError> {
    let mut hunks = Vec::new();
    let mut index = 1usize;
    let mut environment = None;
    while let Some(id) = lines
        .get(index)
        .and_then(|line| line.trim_start().strip_prefix("*** Environment ID:"))
    {
        if environment.is_some() || id.trim().is_empty() {
            return invalid_at(index + 1, "expected one nonempty Environment ID");
        }
        environment = Some(id.trim().to_owned());
        index += 1;
    }
    while index < lines.len() {
        let header = lines[index].trim();
        if header == END_PATCH && lines[index + 1..].iter().all(|line| line.trim().is_empty()) {
            break;
        }
        if header.is_empty() {
            return invalid_at(index + 1, "expected a file operation header");
        }
        if let Some(path) = header.strip_prefix(ADD_FILE) {
            let path = PathBuf::from(path);
            index += 1;
            let mut content = String::new();
            while index < lines.len() && !is_file_header(lines[index].trim()) {
                let Some(line) = lines[index].strip_prefix('+') else {
                    return invalid_at(
                        index + 1,
                        "every Add File content line must start with '+'",
                    );
                };
                content.push_str(line);
                content.push('\n');
                index += 1;
            }
            // A hunk with no `+` lines creates an empty file. That is the only
            // way to express one — `+` alone is a blank line, not nothing — and
            // empty files are ordinary (`__init__.py`, `.gitkeep`, `py.typed`).
            hunks.push(PatchHunk::Add { path, content });
        } else if let Some(path) = header.strip_prefix(DELETE_FILE) {
            hunks.push(PatchHunk::Delete {
                path: PathBuf::from(path),
            });
            index += 1;
        } else if let Some(path) = header.strip_prefix(UPDATE_FILE) {
            let path = PathBuf::from(path);
            index += 1;
            let mut move_to = None;
            let mut chunks = Vec::new();
            while index < lines.len() && !is_update_file_header(lines[index]) {
                let line = lines[index];
                let trimmed = line.trim_end();
                if let Some(destination) = trimmed
                    .strip_prefix(MOVE_TO)
                    .filter(|_| chunks.is_empty() && move_to.is_none())
                {
                    move_to = Some(PathBuf::from(destination));
                } else if trimmed == "@@" || trimmed.starts_with("@@ ") {
                    if chunks.last().is_some_and(empty_chunk) {
                        return invalid_at(index + 1, "update chunk does not contain any lines");
                    }
                    chunks.push(PatchChunk {
                        context: trimmed.strip_prefix("@@ ").map(str::to_owned),
                        old_lines: Vec::new(),
                        new_lines: Vec::new(),
                        end_of_file: false,
                        display: Vec::new(),
                    });
                } else if chunks.last().is_some_and(|chunk| chunk.end_of_file) {
                    // After an End of File marker, Codex tolerates only a blank
                    // line (ignored) or a new `@@` context header, which the
                    // branch above already pushed a chunk for. A second
                    // `*** End of File` marker is rejected, as upstream does.
                    if !trimmed.is_empty() {
                        return invalid_at(index + 1, "End of File must finish an update chunk");
                    }
                } else if trimmed == END_OF_FILE {
                    let Some(chunk) = chunks.last_mut() else {
                        index += 1;
                        continue;
                    };
                    if empty_chunk(chunk) {
                        return invalid_at(index + 1, "update chunk does not contain any lines");
                    }
                    chunk.end_of_file = true;
                } else {
                    if chunks.is_empty() {
                        chunks.push(PatchChunk {
                            context: None,
                            old_lines: Vec::new(),
                            new_lines: Vec::new(),
                            end_of_file: false,
                            display: Vec::new(),
                        });
                    }
                    let chunk = chunks.last_mut().expect("update chunk was inserted");
                    match line.chars().next() {
                        Some(' ') => {
                            let value = line[1..].to_string();
                            chunk.old_lines.push(value.clone());
                            chunk.display.push((ChunkLineKind::Context, value.clone()));
                            chunk.new_lines.push(value);
                        }
                        Some('+') => {
                            let value = line[1..].to_string();
                            chunk.display.push((ChunkLineKind::Added, value.clone()));
                            chunk.new_lines.push(value);
                        }
                        Some('-') => {
                            let value = line[1..].to_string();
                            chunk.display.push((ChunkLineKind::Removed, value.clone()));
                            chunk.old_lines.push(value);
                        }
                        None => {
                            chunk.old_lines.push(String::new());
                            chunk.new_lines.push(String::new());
                            chunk.display.push((ChunkLineKind::Context, String::new()));
                        }
                        _ => {
                            return invalid_at(
                                index + 1,
                                "update lines must start with ' ', '+', '-', or '@@'",
                            );
                        }
                    }
                }
                index += 1;
            }
            if !(streaming && index == lines.len())
                && (chunks.is_empty() || chunks.last().is_some_and(empty_chunk))
            {
                return invalid_at(index, "Update File must contain a non-empty change");
            }
            hunks.push(PatchHunk::Update {
                path,
                move_to,
                chunks,
            });
        } else {
            return invalid_at(index + 1, "unknown file operation header");
        }
    }
    if hunks.is_empty() {
        return invalid("No files were modified.");
    }
    Ok(ParsedPatch { environment, hunks })
}

/// A file's content after an update, and where each of its chunks landed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdatedContent {
    pub(crate) text: String,
    /// One per chunk, in the patch's order.
    pub(crate) hunk_starts: Vec<PatchHunkStart>,
}

pub(crate) fn derive_updated_content(
    original: &str,
    path: &str,
    chunks: &[PatchChunk],
) -> Result<UpdatedContent, WorkspaceFsError> {
    let mut remaining = original;
    let mut source = Vec::new();
    let mut preferred = None;
    while let Some(pos) = remaining.find(['\r', '\n']) {
        let (line, tail) = remaining.split_at(pos);
        let len = if tail.starts_with("\r\n") { 2 } else { 1 };
        let (ending, rest) = tail.split_at(len);
        preferred.get_or_insert(ending);
        source.push((line, ending));
        remaining = rest;
    }
    let ending = preferred.unwrap_or("\n");
    if !remaining.is_empty() {
        source.push((remaining, ending));
    }

    let mut replacements = Vec::new();
    let mut starts = Vec::with_capacity(chunks.len());
    let mut cursor = 0usize;
    for (index, chunk) in chunks.iter().enumerate() {
        if let Some(context) = &chunk.context {
            let Some(found) = seek_sequence(&source, std::slice::from_ref(context), cursor, false)
            else {
                return mismatch(format!("failed to find context '{context}' in {path}"));
            };
            cursor = found + 1;
        }
        if chunk.old_lines.is_empty() {
            // Codex semantics: a chunk with no old lines appends at end of
            // file. The cursor only narrows where later chunks may match; it
            // must not decide where a pure addition lands.
            starts.push(source.len());
            replacements.push(((source.len(), index), 0, chunk.new_lines.as_slice()));
            continue;
        }
        let mut pattern = chunk.old_lines.as_slice();
        let mut replacement = chunk.new_lines.as_slice();
        let mut found = seek_sequence(&source, pattern, cursor, chunk.end_of_file);
        if found.is_none() && pattern.last().is_some_and(String::is_empty) {
            pattern = &pattern[..pattern.len() - 1];
            if replacement.last().is_some_and(String::is_empty) {
                replacement = &replacement[..replacement.len() - 1];
            }
            found = seek_sequence(&source, pattern, cursor, chunk.end_of_file);
        }
        let Some(found) = found else {
            return mismatch(format!(
                "failed to find expected lines in {path}:\n{}",
                chunk.old_lines.join("\n")
            ));
        };
        starts.push(found);
        // Keep matched context in place, including its original spelling and terminator.
        let (mut old, mut new) = (0, 0);
        let (mut old_start, mut new_start) = (0, 0);
        for (kind, _) in &chunk.display {
            match kind {
                ChunkLineKind::Context => {
                    if old >= pattern.len() || new >= replacement.len() {
                        break;
                    }
                    if old_start != old || new_start != new {
                        replacements.push((
                            (found + old_start, index),
                            old - old_start,
                            &replacement[new_start..new],
                        ));
                    }
                    old += 1;
                    new += 1;
                    old_start = old;
                    new_start = new;
                }
                ChunkLineKind::Removed => old += 1,
                ChunkLineKind::Added => new += 1,
            }
        }
        if old_start != pattern.len() || new_start != replacement.len() {
            replacements.push((
                (found + old_start, index),
                pattern.len() - old_start,
                &replacement[new_start..],
            ));
        }
        cursor = found + pattern.len();
    }
    replacements.sort_by_key(|change| change.0);
    let hunk_starts = hunk_positions(
        starts,
        replacements
            .iter()
            .map(|(position, old, new)| (*position, new.len() as isize - *old as isize)),
    );
    let mut text = String::new();
    let mut consumed = 0;
    for ((start, _), old_len, lines) in replacements {
        for &(line, terminator) in &source[consumed..start] {
            text.push_str(line);
            text.push_str(terminator);
        }
        for line in lines {
            text.push_str(line);
            text.push_str(ending);
        }
        consumed = start + old_len;
    }
    for &(line, ending) in &source[consumed..] {
        text.push_str(line);
        text.push_str(ending);
    }
    Ok(UpdatedContent { text, hunk_starts })
}

fn hunk_positions(
    starts: Vec<usize>,
    shifts: impl Iterator<Item = ((usize, usize), isize)>,
) -> Vec<PatchHunkStart> {
    let mut ordered: Vec<_> = starts.into_iter().enumerate().collect();
    ordered.sort_by_key(|(_, start)| *start);
    let mut positions = vec![PatchHunkStart::default(); ordered.len()];
    let mut shifts = shifts.peekable();
    let mut shift = 0isize;
    for (index, start) in ordered {
        while let Some((_, delta)) = shifts.next_if(|(position, _)| *position < (start, index)) {
            shift += delta;
        }
        positions[index] = PatchHunkStart {
            old_line: start as u64 + 1,
            new_line: start.saturating_add_signed(shift) as u64 + 1,
        };
    }
    positions
}

fn seek_sequence(
    lines: &[(&str, &str)],
    pattern: &[String],
    start: usize,
    eof: bool,
) -> Option<usize> {
    if pattern.is_empty() {
        return Some(start.min(lines.len()));
    }
    if pattern.len() > lines.len() {
        return None;
    }
    let last = lines.len() - pattern.len();
    if start > last {
        return None;
    }
    let first = if eof { last } else { start };
    for compare in [
        exact_line as fn(&str, &str) -> bool,
        rstrip_line,
        trimmed_line,
        normalized_line,
    ] {
        for index in first..=last {
            if lines[index..index + pattern.len()]
                .iter()
                .zip(pattern)
                .all(|(left, right)| compare(left.0, right))
            {
                return Some(index);
            }
        }
    }
    None
}

fn exact_line(left: &str, right: &str) -> bool {
    left == right
}

fn rstrip_line(left: &str, right: &str) -> bool {
    left.trim_end() == right.trim_end()
}

fn trimmed_line(left: &str, right: &str) -> bool {
    left.trim() == right.trim()
}

fn normalized_line(left: &str, right: &str) -> bool {
    normalize_punctuation(left) == normalize_punctuation(right)
}

fn normalize_punctuation(value: &str) -> String {
    value
        .trim()
        .chars()
        .map(|character| match character {
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
            | '\u{2212}' => '-',
            '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' => '"',
            '\u{00a0}' | '\u{2002}' | '\u{2003}' | '\u{2004}' | '\u{2005}' | '\u{2006}'
            | '\u{2007}' | '\u{2008}' | '\u{2009}' | '\u{200a}' | '\u{202f}' | '\u{205f}'
            | '\u{3000}' => ' ',
            character => character,
        })
        .collect()
}

fn empty_chunk(chunk: &PatchChunk) -> bool {
    chunk.old_lines.is_empty() && chunk.new_lines.is_empty()
}

fn is_file_header(line: &str) -> bool {
    line == END_PATCH
        || line.starts_with(ADD_FILE)
        || line.starts_with(DELETE_FILE)
        || line.starts_with(UPDATE_FILE)
}

fn is_update_file_header(line: &str) -> bool {
    is_file_header(line.trim_end())
}

fn invalid<T>(message: impl Into<String>) -> Result<T, WorkspaceFsError> {
    Err(WorkspaceFsError::InvalidRequest(format!(
        "invalid apply_patch: {}",
        message.into()
    )))
}

fn invalid_at<T>(line: usize, message: impl Into<String>) -> Result<T, WorkspaceFsError> {
    invalid(format!("line {line}: {}", message.into()))
}

fn mismatch<T>(message: impl Into<String>) -> Result<T, WorkspaceFsError> {
    Err(WorkspaceFsError::PreimageMismatch(message.into()))
}

#[cfg(test)]
mod tests;
