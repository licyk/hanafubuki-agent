use std::{fs, path::Path, process::Command};

use hanafubuki_agent_workspace_fs::{
    SearchResults, SearchTextRequest, WorkspaceFsPolicy, WorkspaceFsRequest, WorkspaceFsResult,
    WorkspaceFsService,
};
use tempfile::tempdir;

fn request(path: &str, query: &str) -> SearchTextRequest {
    SearchTextRequest {
        path: path.into(),
        query: query.into(),
        max_depth: None,
        max_results: 50,
        max_bytes: None,
    }
}

fn search(dir: &Path, request: SearchTextRequest) -> SearchResults {
    let policy =
        WorkspaceFsPolicy::rooted_at(dir, std::iter::empty::<std::path::PathBuf>()).unwrap();
    let result = WorkspaceFsService::new(policy)
        .execute(
            &WorkspaceFsRequest::SearchText(request),
            None,
            &Default::default(),
        )
        .unwrap();
    let WorkspaceFsResult::SearchResults(result) = result else {
        panic!("expected search results")
    };
    result
}

#[test]
fn uncapped_scan_reaches_deep_large_files_and_keeps_the_match_in_the_preview() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let deep = dir.join("1/2/3/4/5/6/7/8/9");
    fs::create_dir_all(&deep).unwrap();
    let line = "中".repeat(1_500_000);
    fs::write(deep.join("large"), format!("{line}needle\n")).unwrap();
    fs::write(dir.join("z"), "needle\n").unwrap();
    let mut req = request(".", "needle$");
    let result = search(dir, req.clone());
    assert!(!result.truncated);
    assert_eq!(result.matches.len(), 2);
    let hit = &result.matches[0];
    assert_eq!(hit.column, line.len() + 1);
    assert!(hit.preview.starts_with('…') && hit.preview.ends_with("needle"));
    req.max_bytes = Some(7);
    let limited = search(dir, req.clone());
    assert!(limited.truncated);
    assert_eq!(limited.matches.len(), 1);
    assert!(limited.matches[0].path.ends_with('z'));
    req.max_bytes = None;
    req.max_depth = Some(1);
    assert_eq!(search(dir, req).matches, limited.matches);
}

#[test]
fn line_anchors_empty_matches_and_explicit_binary_paths_use_byte_columns() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    fs::write(dir.join("lines"), "中x\n\r\nx").unwrap();
    let positions = |pattern| {
        search(dir, request("lines", pattern))
            .matches
            .into_iter()
            .map(|m| (m.line, m.column))
            .collect::<Vec<_>>()
    };
    assert_eq!(positions("x$"), [(1, 4), (3, 1)]);
    assert_eq!(positions("$"), [(1, 5), (2, 2)]);
    assert_eq!(positions("^"), [(1, 1), (2, 1), (3, 1)]);
    fs::write(dir.join("binary"), b"x\0needle\n").unwrap();
    assert_eq!(
        search(dir, request("binary", "needle")).matches[0].column,
        3
    );
    assert!(search(dir, request(".", "needle")).matches.is_empty());
}

#[test]
#[ignore = "differential test against the local ripgrep executable"]
fn compare_matches_with_ripgrep_json() {
    use serde_json::Value;
    let temp = tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join(".git")).unwrap();
    fs::write(dir.join(".gitignore"), "ignored\n").unwrap();
    fs::write(dir.join("ignored"), "needle\n").unwrap();
    fs::write(dir.join(".hidden"), "needle\n").unwrap();
    fs::write(dir.join("binary"), b"needle\n\0other needle\n").unwrap();
    fs::write(dir.join("text"), "中needle needle\n\r\n\nno newline").unwrap();
    for path in [".", "text", ".hidden", "ignored", "binary"] {
        for query in [
            "needle",
            "",
            " ",
            "^",
            "$",
            "needle$",
            "\\A.",
            ".*",
            "(?i)NEEDLE",
        ] {
            let mut actual: Vec<_> = search(dir, request(path, query))
                .matches
                .into_iter()
                .map(|m| {
                    (
                        Path::new(&m.path)
                            .file_name()
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .to_owned(),
                        m.line,
                        m.column,
                    )
                })
                .collect();
            let cmd = Command::new("rg")
                .current_dir(dir)
                .args(["--no-config", "--json", "-e", query, "--", path])
                .output()
                .unwrap();
            assert!(
                matches!(cmd.status.code(), Some(0 | 1)),
                "{}",
                String::from_utf8_lossy(&cmd.stderr)
            );
            let mut expected = Vec::new();
            for line in cmd
                .stdout
                .split(|b| *b == b'\n')
                .filter(|line| !line.is_empty())
            {
                let event: Value = serde_json::from_slice(line).unwrap();
                if event["type"] != "match" {
                    continue;
                }
                let data = &event["data"];
                for m in data["submatches"].as_array().unwrap() {
                    expected.push((
                        Path::new(data["path"]["text"].as_str().unwrap())
                            .file_name()
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .to_owned(),
                        data["line_number"].as_u64().unwrap() as usize,
                        m["start"].as_u64().unwrap() as usize + 1,
                    ));
                }
            }
            actual.sort();
            expected.sort();
            assert_eq!(actual, expected, "path={path} query={query:?}");
        }
    }
}
