use super::*;

impl WorkspaceFsService {
    pub(super) fn move_path(
        &self,
        source: ExistingPathPlan,
        destination: MissingPathPlan,
        cancellation: &CancellationToken,
    ) -> Result<WorkspaceFsResult, WorkspaceFsError> {
        check_cancel(cancellation)?;
        revalidate_existing(&source)?;
        revalidate_missing(&destination)?;
        move_no_replace(
            source.resolved.system(),
            destination.target.system(),
            source.identity.kind,
        )?;
        log::debug!(
            "workspace fs moved path kind={:?} {} -> {}",
            source.identity.kind,
            source.identity.path,
            destination.target.native_text()
        );
        Ok(WorkspaceFsResult::PathMoved(MovePathResult {
            source: source.identity.path,
            destination: destination.target.native_text().to_string(),
            kind: source.identity.kind,
        }))
    }

    pub(super) fn delete_path(
        &self,
        target: ExistingPathPlan,
        recursive: bool,
        cancellation: &CancellationToken,
    ) -> Result<WorkspaceFsResult, WorkspaceFsError> {
        check_cancel(cancellation)?;
        revalidate_existing(&target)?;
        let system = target.resolved.system();
        // The file is gone once removed, so what an interface shows of it is
        // counted now: the bytes it had, and its lines when it is text.
        let lines = (target.identity.kind == WorkspacePathKind::File)
            .then(|| count_lines(system, target.identity.size))
            .transpose()
            .map_err(|error| WorkspaceFsError::Io(format!("count deleted lines: {error}")))?
            .flatten();
        match (target.identity.kind, recursive) {
            (WorkspacePathKind::File, _) => fs::remove_file(system),
            (WorkspacePathKind::Directory, false) => fs::remove_dir(system),
            (WorkspacePathKind::Directory, true) => fs::remove_dir_all(system),
        }
        .map_err(|error| WorkspaceFsError::Io(format!("delete path: {error}")))?;
        log::debug!(
            "workspace fs deleted path kind={:?} recursive={recursive} {}",
            target.identity.kind,
            target.identity.path
        );
        Ok(WorkspaceFsResult::PathDeleted(FileMutationResult {
            bytes: (target.identity.kind == WorkspacePathKind::File)
                .then_some(target.identity.size as usize),
            path: target.identity.path,
            kind: target.identity.kind,
            sha256: None,
            removed_lines: lines,
        }))
    }
}

/// The lines of the file at `path`, which is `size` bytes: its line
/// endings, and one more when it ends in none. None when its first
/// [`SNIFF_BYTES`] hold a NUL, as a binary file's may.
fn count_lines(path: &std::path::Path, size: u64) -> Result<Option<usize>, std::io::Error> {
    let mut reader = BufReader::with_capacity(IO_CHUNK_BYTES, File::open(path)?);
    let mut buffer = [0u8; IO_CHUNK_BYTES];
    let mut lines = 0usize;
    let mut position = 0usize;
    let mut ends_with_line_ending = true;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        if position < SNIFF_BYTES && buffer[..count].contains(&0) {
            return Ok(None);
        }
        position += count;
        lines += buffer[..count]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        ends_with_line_ending = buffer[count - 1] == b'\n';
    }
    if size == 0 {
        return Ok(Some(0));
    }
    Ok(Some(lines + usize::from(!ends_with_line_ending)))
}

/// How much of a file a delete reads to tell text from binary.
const SNIFF_BYTES: usize = 8 * 1024;
