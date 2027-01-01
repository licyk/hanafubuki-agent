use hanafubuki_agent_foundation::cancellation::CancellationToken;
use hanafubuki_agent_workspace_fs::{
    ReadFileRequest, WorkspaceFsError, WorkspaceFsPolicy, WorkspaceFsRequest, WorkspaceFsResult,
    WorkspaceFsService, DEFAULT_READ_PAGE_BYTES, MAX_READ_LINE_CHARS,
};
use std::fs;
use tempfile::TempDir;

#[test]
fn read_file_reads_line_ranges_and_pages_by_next_offset() {
    let temp = TempDir::new().unwrap();
    fs::write(temp.path().join("lines"), "一\n二\n三\n四\n").unwrap();
    let service = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(temp.path(), []).unwrap());
    let read = |offset, limit| {
        let request = WorkspaceFsRequest::ReadFile(ReadFileRequest {
            path: "lines".into(),
            offset,
            limit,
            max_bytes: DEFAULT_READ_PAGE_BYTES,
        });
        let WorkspaceFsResult::FileRead(page) =
            service.execute(&request, None, &CancellationToken::default())?
        else {
            panic!("a page")
        };
        Ok::<_, WorkspaceFsError>(page)
    };
    let first = read(2, 2).unwrap();
    assert_eq!(
        (first.offset, first.total_lines, first.next_offset),
        (2, 4, 4)
    );
    assert_eq!(
        first
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>(),
        ["二", "三"]
    );
    assert!(first.truncated);

    let rest = read(first.next_offset, 2).unwrap();
    assert_eq!(
        rest.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>(),
        ["四"]
    );
    assert_eq!((rest.next_offset, rest.truncated), (5, false));

    let past = read(10, 5).unwrap();
    assert!(past.lines.is_empty() && !past.truncated);
    assert_eq!((past.total_lines, past.next_offset), (4, 10));
}

#[test]
fn wide_lines_cut_and_byte_budget_pages_on_whole_lines() {
    let temp = TempDir::new().unwrap();
    let wide = "x".repeat(MAX_READ_LINE_CHARS + 50);
    fs::write(temp.path().join("wide"), format!("{wide}\nshort\n")).unwrap();
    let service = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(temp.path(), []).unwrap());
    let request = WorkspaceFsRequest::ReadFile(ReadFileRequest {
        path: "wide".into(),
        offset: 1,
        limit: 10,
        max_bytes: DEFAULT_READ_PAGE_BYTES,
    });
    let WorkspaceFsResult::FileRead(page) = service
        .execute(&request, None, &CancellationToken::default())
        .unwrap()
    else {
        panic!("a page")
    };
    assert_eq!(page.lines[0].text.chars().count(), MAX_READ_LINE_CHARS);
    assert_eq!(page.lines[0].full_chars, Some(MAX_READ_LINE_CHARS + 50));
    assert_eq!(page.next_offset, 3);

    let tiny = WorkspaceFsRequest::ReadFile(ReadFileRequest {
        path: "wide".into(),
        offset: 1,
        limit: 10,
        max_bytes: 1024,
    });
    let WorkspaceFsResult::FileRead(tiny_page) = service
        .execute(&tiny, None, &CancellationToken::default())
        .unwrap()
    else {
        panic!("a tiny page")
    };
    assert!(tiny_page.lines[0].text.len() <= 1024);
    assert_eq!(tiny_page.next_offset, 2);
    assert!(tiny_page.truncated);
}
