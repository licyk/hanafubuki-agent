// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::*;
use nucleo::pattern::{AtomKind, Pattern};
use nucleo::Utf32Str;
use std::fs;
use std::sync::{Condvar, Mutex};
use tempfile::TempDir;

#[test]
fn verify_score_is_none_for_non_match() {
    let mut utf32buf = Vec::<char>::new();
    let line = "hello";
    let mut matcher = Matcher::new(Config::DEFAULT);
    let haystack: Utf32Str<'_> = Utf32Str::new(line, &mut utf32buf);
    let pattern = Pattern::new(
        "zzz",
        CaseMatching::Smart,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let score = pattern.score(haystack, &mut matcher);
    assert_eq!(score, None);
}

/// Long enough for a loaded runner; every wait ends as soon as its outcome is in.
const WAIT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct RecordingReporter {
    updates: Mutex<Vec<FileSearchSnapshot>>,
    update_times: Mutex<Vec<Instant>>,
    complete_times: Mutex<Vec<Instant>>,
    complete_cv: Condvar,
    update_cv: Condvar,
    /// Bumped by every update and completion. `wait_for_settled` sleeps on
    /// it instead of polling: its lock is taken by the producers before they
    /// notify, so a change cannot slip between the waiter's check and wait.
    changed: Mutex<u64>,
    changed_cv: Condvar,
}

impl RecordingReporter {
    fn wait_for_complete(&self, timeout: Duration) -> bool {
        let completes = self.complete_times.lock().unwrap();
        let (completes, _) = self
            .complete_cv
            .wait_timeout_while(completes, timeout, |completes| completes.is_empty())
            .unwrap();
        !completes.is_empty()
    }

    /// The matches of `query`'s last update, once a completion arrived after
    /// it: what a reader sees when the session went idle with that query on
    /// screen. Wakes on every update and completion instead of polling.
    fn wait_for_settled(&self, query: &str, timeout: Duration) -> Vec<FileMatch> {
        let deadline = Instant::now() + timeout;
        let mut seen = self.changed.lock().unwrap();
        loop {
            if let Some(matches) = self.settled(query) {
                return matches;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "the search never completed");
            let version = *seen;
            let (guard, _) = self
                .changed_cv
                .wait_timeout_while(seen, remaining, |seen| *seen == version)
                .unwrap();
            seen = guard;
        }
    }

    /// The matches of `query` when a completion follows its last update.
    fn settled(&self, query: &str) -> Option<Vec<FileMatch>> {
        let updates = self.updates.lock().unwrap();
        let at = self.update_times.lock().unwrap();
        let completes = self.complete_times.lock().unwrap();
        match (at.last(), updates.last()) {
            (Some(at), Some(snapshot)) => completes
                .last()
                .is_some_and(|completed| completed >= at && snapshot.query == query)
                .then(|| snapshot.matches.clone()),
            _ => None,
        }
    }
    fn clear(&self) {
        self.updates.lock().unwrap().clear();
        self.complete_times.lock().unwrap().clear();
    }

    fn updates(&self) -> Vec<FileSearchSnapshot> {
        self.updates.lock().unwrap().clone()
    }

    fn wait_for_updates_at_least(&self, min_len: usize, timeout: Duration) -> bool {
        let updates = self.updates.lock().unwrap();
        let (updates, _) = self
            .update_cv
            .wait_timeout_while(updates, timeout, |updates| updates.len() < min_len)
            .unwrap();
        updates.len() >= min_len
    }

    fn snapshot(&self) -> FileSearchSnapshot {
        self.updates
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

impl SessionReporter for RecordingReporter {
    fn on_update(&self, snapshot: &FileSearchSnapshot) {
        let mut updates = self.updates.lock().unwrap();
        self.update_times.lock().unwrap().push(Instant::now());
        updates.push(snapshot.clone());
        self.update_cv.notify_all();
        drop(updates);
        let mut changed = self.changed.lock().unwrap();
        *changed += 1;
        self.changed_cv.notify_all();
    }

    fn on_complete(&self) {
        {
            let mut complete_times = self.complete_times.lock().unwrap();
            complete_times.push(Instant::now());
        }
        self.complete_cv.notify_all();
        let mut changed = self.changed.lock().unwrap();
        *changed += 1;
        self.changed_cv.notify_all();
    }
}

fn create_temp_tree(file_count: usize) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..file_count {
        let path = dir.path().join(format!("file-{i:04}.txt"));
        fs::write(path, format!("contents {i}")).unwrap();
    }
    dir
}

fn session(dir: &Path, reporter: &Arc<RecordingReporter>) -> FileSearchSession {
    create_session(vec![dir.to_path_buf()], reporter.clone())
}

#[test]
fn session_scanned_file_count_is_monotonic_across_queries() {
    let dir = create_temp_tree(200);
    let reporter = Arc::new(RecordingReporter::default());
    let session = session(dir.path(), &reporter);

    session.update_query("file-00");
    thread::sleep(Duration::from_millis(20));
    let first_snapshot = reporter.snapshot();
    session.update_query("file-01");
    thread::sleep(Duration::from_millis(20));
    let second_snapshot = reporter.snapshot();
    let _ = reporter.wait_for_complete(WAIT);
    let completed_snapshot = reporter.snapshot();

    assert!(second_snapshot.scanned_file_count >= first_snapshot.scanned_file_count);
    assert!(completed_snapshot.scanned_file_count >= second_snapshot.scanned_file_count);
}

#[test]
fn session_streams_updates_before_walk_complete() {
    let dir = create_temp_tree(600);
    let reporter = Arc::new(RecordingReporter::default());
    let session = session(dir.path(), &reporter);

    session.update_query("file-0");
    let completed = reporter.wait_for_complete(WAIT);

    assert!(completed);
    let updates = reporter.updates();
    assert!(updates.iter().any(|snapshot| !snapshot.walk_complete));
}

/// `on_complete` reports the session idle; an update after it would break
/// that contract and leave a reader that waits for "completion after the
/// last update" waiting for a second completion the session never sends.
#[test]
fn nothing_is_reported_after_the_session_went_idle() {
    let dir = create_temp_tree(40);
    let reporter = Arc::new(RecordingReporter::default());
    let session = session(dir.path(), &reporter);
    session.update_query("file-0");
    assert!(reporter.wait_for_complete(WAIT));
    // Let any pass nucleo still had in flight finish before checking.
    thread::sleep(Duration::from_millis(200));
    let updates = reporter.updates();
    let at = reporter.update_times.lock().unwrap();
    let completes = reporter.complete_times.lock().unwrap();
    let idle_at = *completes.last().expect("the session completed");
    assert!(
        at.last().is_some_and(|updated| *updated <= idle_at),
        "an update arrived after the session completed"
    );
    assert!(!updates.is_empty());
}

#[test]
fn session_accepts_query_updates_after_walk_complete() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("alpha.txt"), "alpha").unwrap();
    fs::write(dir.path().join("beta.txt"), "beta").unwrap();
    let reporter = Arc::new(RecordingReporter::default());
    let session = session(dir.path(), &reporter);

    session.update_query("alpha");
    assert!(reporter.wait_for_complete(WAIT));
    let updates_before = reporter.updates().len();

    session.update_query("beta");
    assert!(reporter.wait_for_updates_at_least(updates_before + 1, WAIT,));

    let updates = reporter.updates();
    let last_update = updates.last().cloned().expect("update");
    assert!(last_update
        .matches
        .iter()
        .any(|file_match| file_match.path.to_string_lossy().contains("beta.txt")));
}

#[test]
fn session_emits_complete_when_query_changes_with_no_matches() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("alpha.txt"), "alpha").unwrap();
    fs::write(dir.path().join("beta.txt"), "beta").unwrap();
    let reporter = Arc::new(RecordingReporter::default());
    let session = session(dir.path(), &reporter);

    session.update_query("asdf");
    assert!(reporter.wait_for_complete(WAIT));

    let completed_snapshot = reporter.snapshot();
    assert_eq!(completed_snapshot.matches, Vec::new());
    assert_eq!(completed_snapshot.total_match_count, 0);

    reporter.clear();

    session.update_query("asdfa");
    assert!(reporter.wait_for_complete(WAIT));
    assert!(!reporter.updates().is_empty());
}

#[test]
fn session_emits_updates_when_query_changes() {
    let dir = create_temp_tree(200);
    let reporter = Arc::new(RecordingReporter::default());
    let session = session(dir.path(), &reporter);

    session.update_query("zzzzzzzz");
    let completed = reporter.wait_for_complete(WAIT);
    assert!(completed);

    reporter.clear();

    session.update_query("zzzzzzzzq");
    let completed = reporter.wait_for_complete(WAIT);
    assert!(completed);

    let updates = reporter.updates();
    assert_eq!(updates.len(), 1);
}

/// The matches of `query` once the session went idle after reporting them:
/// the walk may finish before or after the query reaches the matcher, and
/// either way the completion follows the query's last update.
///
/// Waits on the reporter itself rather than polling, and asks only that a
/// completion arrived after the last update of this query. A waiter that
/// compared the two timestamps could see an update land after a completion
/// and then wait for a second completion the session never has to send.
fn completed_matches(roots: Vec<PathBuf>, query: &str) -> Vec<FileMatch> {
    let reporter = Arc::new(RecordingReporter::default());
    let session = create_session(roots, reporter.clone());
    session.update_query(query);
    reporter.wait_for_settled(query, WAIT)
}

#[test]
fn a_session_finds_a_file_and_marks_what_matched() {
    let dir = create_temp_tree(40);
    let matches = completed_matches(vec![dir.path().to_path_buf()], "file-0000");

    let found = matches
        .iter()
        .find(|m| m.path == Path::new("file-0000.txt"))
        .expect("file-0000.txt is found");
    assert!(found.primary);
    assert_eq!(found.mention(), "file-0000.txt");
    assert!(!found.indices.is_empty());
    assert!(found.indices.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn ignored_files_are_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".gitignore"), "build/\n").unwrap();
    fs::create_dir_all(dir.path().join("build")).unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("build/output.rs"), "").unwrap();
    fs::write(dir.path().join("src/output.rs"), "").unwrap();

    let matches = completed_matches(vec![dir.path().to_path_buf()], "output");

    let paths: Vec<_> = matches.iter().map(|m| m.path.clone()).collect();
    assert_eq!(paths, vec![Path::new("src").join("output.rs")]);
}

#[test]
fn a_nested_root_is_walked_once_and_another_roots_file_is_mentioned_whole() {
    // The standalone roots: the working directory first, then the Git root
    // that holds it.
    let outer = tempfile::tempdir().unwrap();
    let inner = outer.path().join("project");
    fs::create_dir_all(&inner).unwrap();
    fs::write(inner.join("needle.rs"), "").unwrap();
    fs::write(outer.path().join("needle.md"), "").unwrap();

    let mut matches = completed_matches(vec![inner.clone(), outer.path().to_path_buf()], "needle");
    matches.sort_by(|a, b| a.path.cmp(&b.path));

    let mentions: Vec<_> = matches.iter().map(FileMatch::mention).collect();
    assert_eq!(
        mentions,
        vec![
            outer
                .path()
                .join("needle.md")
                .to_string_lossy()
                .into_owned(),
            "needle.rs".to_string(),
        ]
    );
}

#[test]
fn directories_are_searchable_and_ignored_directories_stay_hidden() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("nested/visible-folder")).unwrap();
    fs::create_dir_all(root.path().join("ignored-folder")).unwrap();
    fs::write(root.path().join(".gitignore"), "ignored-folder/\n").unwrap();
    let matches = completed_matches(vec![root.path().into()], "folder");
    assert_eq!(matches.len(), 1);
    assert!(matches[0].is_dir);
    assert_eq!(matches[0].path, Path::new("nested").join("visible-folder"));
    assert!(matches[0].score > 0);
}
