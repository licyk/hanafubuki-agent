use std::io;

use grep_matcher::Matcher;
use grep_regex::RegexMatcher;
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use ignore::WalkBuilder;

use super::*;

struct FileMatches<'a> {
    matcher: &'a RegexMatcher,
    path: &'a str,
    matches: &'a mut Vec<SearchMatch>,
    limit: usize,
    more: bool,
    cancellation: &'a CancellationToken,
}

impl Sink for FileMatches<'_> {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, matched: &SinkMatch<'_>) -> io::Result<bool> {
        let bytes = matched.bytes();
        let line = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        let number = matched.line_number().unwrap_or(1) as usize;
        let offset = matched.bytes_range_in_buffer().start;
        let haystack = &matched.buffer()[..offset + line.len()];
        self.matcher
            .find_iter_at(haystack, offset, |m| {
                // rg JSON excludes empty submatches past the last byte of an unterminated line.
                if m.start() - offset == bytes.len() {
                    return false;
                }
                if self.cancellation.is_cancelled() {
                    return false;
                }
                if self.matches.len() == self.limit {
                    self.more = true;
                    return false;
                }
                self.matches.push(SearchMatch {
                    path: self.path.to_owned(),
                    line: number,
                    column: m.start() - offset + 1,
                    preview: match_preview(line, m.start() - offset),
                });
                true
            })
            .map_err(io::Error::other)?;
        Ok(!self.more && !self.cancellation.is_cancelled())
    }
}

fn match_preview(line: &[u8], column: usize) -> String {
    let mut start = if line.len() > MAX_PREVIEW_BYTES {
        column.saturating_sub(MAX_PREVIEW_BYTES / 2)
    } else {
        0
    };
    while start < column && line[start] & 0xc0 == 0x80 {
        start += 1;
    }
    let mut end = line.len().min(start.saturating_add(MAX_PREVIEW_BYTES));
    while end > start && end < line.len() && line[end] & 0xc0 == 0x80 {
        end -= 1;
    }
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        String::from_utf8_lossy(&line[start..end]),
        if end < line.len() { "…" } else { "" }
    )
}

/// Check between reads even when a large file has no matching lines.
struct SearchReader<'a> {
    file: File,
    cancellation: &'a CancellationToken,
}

impl Read for SearchReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancellation.is_cancelled() {
            return Err(io::Error::other("search cancelled"));
        }
        self.file.read(buf)
    }
}

impl WorkspaceFsService {
    pub(super) fn search_text(
        &self,
        root: ExistingPathPlan,
        matcher: &RegexMatcher,
        max_depth: Option<usize>,
        max_results: usize,
        max_bytes: Option<u64>,
        cancellation: &CancellationToken,
    ) -> Result<WorkspaceFsResult, WorkspaceFsError> {
        revalidate_existing(&root)?;
        let single = root.identity.kind == WorkspacePathKind::File;
        let mut searcher = SearcherBuilder::new()
            // Keep preceding line context across read buffers for absolute anchors in explicit files.
            .before_context(usize::from(single))
            .line_number(true)
            .binary_detection(if single {
                BinaryDetection::none()
            } else {
                BinaryDetection::quit(0)
            })
            .build();
        let mut result = SearchResults {
            root: root.identity.path.clone(),
            matches: Vec::new(),
            scanned_files: 0,
            scanned_bytes: 0,
            truncated: false,
        };
        let walker = WalkBuilder::new(root.resolved.system())
            .add_custom_ignore_filename(".rgignore")
            .max_depth(max_depth)
            .sort_by_file_name(|left, right| left.cmp(right))
            .build();
        for entry in walker {
            check_cancel(cancellation)?;
            let Ok(entry) = entry else {
                result.truncated = true;
                continue;
            };
            let Some(kind) = entry.file_type() else {
                continue;
            };
            if entry.depth() == 0 && kind.is_dir() {
                result.truncated |= max_depth == Some(0);
                continue;
            }
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            let plan = if single {
                root.clone()
            } else {
                let Ok(child) = ResolvedPath::resolve(entry.path()) else {
                    result.truncated = true;
                    continue;
                };
                if !child.starts_with(&root.resolved) {
                    return Err(WorkspaceFsError::PathChanged);
                }
                self.policy().ensure_unprotected(&child)?;
                if kind.is_dir() {
                    result.truncated |= Some(entry.depth()) == max_depth;
                    continue;
                }
                let Ok(metadata) = fs::symlink_metadata(child.system()) else {
                    result.truncated = true;
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                let identity = identity_from_metadata(&child, &metadata)?;
                ExistingPathPlan {
                    resolved: child,
                    identity,
                }
            };
            if max_bytes.is_some_and(|limit| {
                plan.identity.size > limit.saturating_sub(result.scanned_bytes)
            }) {
                result.truncated = true;
                continue;
            }
            revalidate_existing(&plan)?;
            let previous_matches = result.matches.len();
            let mut sink = FileMatches {
                path: &plan.identity.path,
                matcher,
                matches: &mut result.matches,
                limit: max_results,
                more: false,
                cancellation,
            };
            let searched = File::open(plan.resolved.system()).and_then(|file| {
                searcher.search_reader(matcher, SearchReader { file, cancellation }, &mut sink)
            });
            check_cancel(cancellation)?;
            if let Err(error) = searched {
                result.matches.truncate(previous_matches);
                if single {
                    return Err(WorkspaceFsError::Io(format!(
                        "search {}: {error}",
                        plan.identity.path
                    )));
                }
                result.truncated = true;
                continue;
            }
            revalidate_existing(&plan)?;
            result.scanned_bytes = result.scanned_bytes.saturating_add(plan.identity.size);
            result.scanned_files += 1;
            if sink.more {
                result.truncated = true;
                break;
            }
        }
        revalidate_existing(&root)?;
        Ok(WorkspaceFsResult::SearchResults(result))
    }
}
