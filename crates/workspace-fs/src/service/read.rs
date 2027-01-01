use std::io::{BufRead, BufReader};

use super::*;

impl WorkspaceFsService {
    pub(super) fn read_file(
        &self,
        file: ExistingPathPlan,
        offset: u64,
        limit: u64,
        max_bytes: usize,
        cancellation: &CancellationToken,
    ) -> Result<WorkspaceFsResult, WorkspaceFsError> {
        revalidate_existing(&file)?;
        let handle = File::open(file.resolved.system()).map_err(|error| {
            WorkspaceFsError::Io(format!("open {}: {error}", file.identity.path))
        })?;
        let handle_identity = identity_from_metadata(
            &file.resolved,
            &handle
                .metadata()
                .map_err(|error| WorkspaceFsError::Io(format!("inspect opened file: {error}")))?,
        )?;
        if handle_identity != file.identity {
            return Err(WorkspaceFsError::PathChanged);
        }
        let mut reader = BufReader::with_capacity(IO_CHUNK_BYTES, handle);
        let first = offset.max(1);
        let requested = limit.max(1);
        let mut total_lines = 0_u64;
        let mut raw = Vec::new();
        let mut lines = Vec::new();
        let mut used_bytes = 0_usize;
        let mut page_full = false;
        loop {
            check_cancel(cancellation)?;
            raw.clear();
            if reader.read_until(b'\n', &mut raw).map_err(read_error)? == 0 {
                break;
            }
            total_lines = total_lines.saturating_add(1);
            if lines.len() as u64 >= requested || total_lines < first {
                page_full |= total_lines >= first;
                continue;
            }
            if page_full {
                continue;
            }
            let text = std::str::from_utf8(strip_line_end(&raw))
                .map_err(|_| WorkspaceFsError::BinaryFile)?;
            let line_cost = text.len().saturating_add(16);
            if !lines.is_empty() && used_bytes.saturating_add(line_cost) > max_bytes {
                page_full = true;
                continue;
            }
            let full_chars = text.chars().count();
            let mut end = text.len();
            if requested != 1 && full_chars > MAX_READ_LINE_CHARS {
                end = byte_index_after_chars(text, MAX_READ_LINE_CHARS);
            }
            end = end.min(utf8_floor(text, max_bytes));
            let full_text = end == text.len();
            let cut = text[..end].to_string();
            let stored_chars = if full_text { None } else { Some(full_chars) };
            lines.push(NumberedLine {
                number: total_lines,
                text: cut,
                full_chars: stored_chars,
            });
            used_bytes = used_bytes.saturating_add(end.saturating_add(16));
        }
        let completed_identity = identity_from_metadata(
            &file.resolved,
            &reader
                .get_ref()
                .metadata()
                .map_err(|error| WorkspaceFsError::Io(format!("inspect read file: {error}")))?,
        )?;
        if completed_identity != file.identity {
            return Err(WorkspaceFsError::PathChanged);
        }
        let next_offset = match lines.last() {
            Some(last) => last.number.saturating_add(1),
            None => first,
        };
        Ok(WorkspaceFsResult::FileRead(FileReadResult {
            path: file.identity.path,
            offset: first,
            total_lines,
            next_offset,
            lines,
            truncated: next_offset <= total_lines,
        }))
    }
}

fn strip_line_end(raw: &[u8]) -> &[u8] {
    let body = raw.strip_suffix(b"\n").unwrap_or(raw);
    body.strip_suffix(b"\r").unwrap_or(body)
}

fn utf8_floor(text: &str, max: usize) -> usize {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn byte_index_after_chars(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(index, _)| index)
}

fn read_error(error: std::io::Error) -> WorkspaceFsError {
    WorkspaceFsError::Io(format!("read file: {error}"))
}
