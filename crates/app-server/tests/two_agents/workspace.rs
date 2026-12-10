use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn review_reads_session_branches_and_a_new_controller_can_cancel_it() {
    use hanafubuki_agent::{AgentReviewTarget, AgentReviewTargets};
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_REVIEW_CANCEL,
        payload::{FsRootsResult, SessionIdParams},
    };
    let server = serve_responses(
        "review-session",
        vec![
            (assistant_events("Ready."), Duration::ZERO),
            (
                hanafubuki_agent::test_support::HOLD.as_bytes().to_vec(),
                Duration::ZERO,
            ),
        ],
    )
    .await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    let roots: FsRootsResult =
        serde_json::from_value(first.fs_roots(Some(session)).await.unwrap()).unwrap();
    let repo = Path::new(&roots.roots[0]).join("review-workspace");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-b", "peer-review"],
        vec![
            "-c",
            "user.name=Reviewer",
            "-c",
            "user.email=review@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "Only on the server",
        ],
    ] {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap()
            .status
            .success());
    }
    first
        .set_working_directory(session, &repo.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(drive(&first, session, "begin").await, "Ready.");
    let targets: AgentReviewTargets =
        serde_json::from_value(first.review_targets(session).await.unwrap()).unwrap();
    let status: hanafubuki_agent::AgentSessionStatusView = first
        .request(
            hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_STATUS_VIEW,
            &SessionIdParams {
                session_id: session,
            },
        )
        .await
        .unwrap();
    assert_eq!(status.git_branch.as_deref(), Some("peer-review"));
    assert_eq!(status.session.id.value(), session);
    assert_eq!(targets.current_branch.as_deref(), Some("peer-review"));
    assert_eq!(targets.commits[0].subject, "Only on the server");

    let reviewer = first.clone();
    let review = tokio::spawn(async move {
        reviewer
            .review_start(
                session,
                serde_json::to_value(AgentReviewTarget::Custom {
                    instructions: "Inspect the changes".into(),
                })
                .unwrap(),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(10), async {
        while server._model.requests().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), first.fs_roots(Some(session)))
        .await
        .unwrap()
        .unwrap();
    let second = client(server.address);
    second.connect().await.unwrap();
    let params = SessionIdParams {
        session_id: session,
    };
    assert!(second
        .request::<_, ()>(METHOD_REVIEW_CANCEL, &params)
        .await
        .is_err());
    second.resume(session).await.unwrap();
    second
        .request::<_, ()>(METHOD_REVIEW_CANCEL, &params)
        .await
        .unwrap();
    assert_eq!(review.await.unwrap().unwrap()["status"], "cancelled");
    first.disconnect();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn git_diff_uses_the_current_workspace_of_each_served_session() {
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_FS_DIFF,
        payload::{FsRootsParams, FsRootsResult},
    };
    let server = served("session-diff", &[]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let first = client.create_session(None, None).await.unwrap();
    let second = client.create_session(None, None).await.unwrap();
    let roots: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(first)).await.unwrap()).unwrap();
    let params = |session| FsRootsParams {
        session_id: Some(session),
    };
    for (session, name) in [(first, "first-repository"), (second, "second-repository")] {
        let dir = Path::new(&roots.roots[0]).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success());
        std::fs::write(dir.join("new file.txt"), format!("{name}\n")).unwrap();
        client
            .set_working_directory(session, &dir.to_string_lossy())
            .await
            .unwrap();
    }
    for (session, expected, other) in [
        (first, "first-repository", "second-repository"),
        (second, "second-repository", "first-repository"),
    ] {
        let patch = client
            .request::<_, Option<String>>(METHOD_FS_DIFF, &params(session))
            .await
            .unwrap()
            .unwrap();
        assert!(patch.contains(&format!("+{expected}")), "{patch}");
        assert!(!patch.contains(other));
    }
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn worktrees_use_the_session_repository_and_keep_the_original_workspace() {
    use hanafubuki_agent::AgentWorktree;
    use hanafubuki_agent_app_server_protocol::{
        method,
        payload::{FsRootsParams, FsRootsResult, WorktreeCreateParams, WorktreeRemoveParams},
    };
    let server = served("server-worktrees", &[]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let id = client.create_session(None, None).await.unwrap();
    let session = FsRootsParams {
        session_id: Some(id),
    };
    let roots: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(id)).await.unwrap()).unwrap();
    let repo = Path::new(&roots.roots[0]).join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=Reviewer",
            "-c",
            "user.email=review@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "Server commit",
        ],
    ] {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap()
            .status
            .success());
    }
    client
        .set_working_directory(id, &repo.to_string_lossy())
        .await
        .unwrap();
    assert!(client
        .request::<_, Option<String>>(method::METHOD_WORKTREE_AVAILABILITY, &session)
        .await
        .unwrap()
        .is_none());
    let created: AgentWorktree = client
        .request(
            method::METHOD_WORKTREE_CREATE,
            &WorktreeCreateParams {
                source_session_id: Some(id),
                session_id: None,
            },
        )
        .await
        .unwrap();
    assert!(created.owner.is_none());
    let fork = client.create_session(None, None).await.unwrap();
    client
        .worktree_bind(fork, &created.path.to_string_lossy())
        .await
        .unwrap();
    client
        .set_working_directory(fork, &created.path.to_string_lossy())
        .await
        .unwrap();
    let listed: Vec<AgentWorktree> = client
        .request(method::METHOD_WORKTREE_LIST, &session)
        .await
        .unwrap();
    assert_eq!(listed[0].owner.unwrap().value(), fork);
    let mut remove = WorktreeRemoveParams {
        session_id: Some(fork),
        path: created.path.to_string_lossy().into_owned(),
    };
    assert!(client
        .request::<_, ()>(method::METHOD_WORKTREE_REMOVE, &remove)
        .await
        .is_err());
    client
        .set_working_directory(fork, &repo.to_string_lossy())
        .await
        .unwrap();
    remove.session_id = Some(id);
    client
        .request::<_, ()>(method::METHOD_WORKTREE_REMOVE, &remove)
        .await
        .unwrap();
    assert!(!created.path.exists());
    let after: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(id)).await.unwrap()).unwrap();
    assert!(Path::new(&after.roots[0]).ends_with("repo"));
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mention_search_ranks_server_files_and_directories_and_inspects_images_there() {
    use base64::Engine;
    use hanafubuki_agent::RemoteEvent;
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_MENTION_SEARCH,
        payload::{FsRootsResult, MentionSearchParams},
    };
    let server = served("mention-search", &[]).await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let id = first.create_session(None, None).await.unwrap();
    let roots: FsRootsResult =
        serde_json::from_value(first.fs_roots(Some(id)).await.unwrap()).unwrap();
    let root = Path::new(&roots.roots[0]).join("search-root");
    std::fs::create_dir_all(root.join("needle-directory")).unwrap();
    std::fs::write(root.join("needle-picture"), base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aY7sAAAAASUVORK5CYII=").unwrap()).unwrap();
    first
        .set_working_directory(id, &root.to_string_lossy())
        .await
        .unwrap();
    let mut events = first.subscribe().unwrap();
    let p = |query: &str| MentionSearchParams {
        search_id: 9,
        session_id: Some(id),
        query: query.into(),
    };
    first
        .request::<_, ()>(METHOD_MENTION_SEARCH, &p("ndl"))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let RemoteEvent::MentionMatches(found) = events.recv().await.unwrap() {
                if found.query == "ndl" && found.matches.len() == 2 {
                    assert!(found.matches.iter().any(|entry| entry.is_dir));
                    let picture = found.matches.iter().find(|entry| entry.is_image).unwrap();
                    assert_eq!(picture.mention(), "needle-picture");
                    assert_eq!(picture.absolute_path, root.join("needle-picture"));
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    first
        .request::<_, ()>(METHOD_MENTION_SEARCH, &p("picture"))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let RemoteEvent::MentionMatches(found) = events.recv().await.unwrap() {
                if found.query == "picture" && found.matches.len() == 1 {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    first
        .request::<_, ()>(METHOD_MENTION_SEARCH, &p(""))
        .await
        .unwrap();
    first.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn document_watch_delivers_server_edits_after_reattaching() {
    use hanafubuki_agent::RemoteEvent;
    use hanafubuki_agent_app_server_protocol::payload::FsReadResult;

    let server = served("document-watch", &[]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let id = client.create_session(None, None).await.unwrap();
    let workspace = test_paths("watched-workspace").app_data_dir;
    std::fs::create_dir_all(&workspace).unwrap();
    client
        .set_working_directory(id, &workspace.to_string_lossy())
        .await
        .unwrap();
    let path = workspace.join("observed.txt");
    std::fs::write(&path, "").unwrap();
    for content in ["first edit", "second edit"] {
        client.resume(id).await.unwrap();
        let mut events = client.subscribe().unwrap();
        client
            .watch(Some(id), &path.to_string_lossy(), "document")
            .await
            .unwrap();
        std::fs::write(&path, content).unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if matches!(events.recv().await.unwrap(), RemoteEvent::FsChanged {watch_id,..} if watch_id == "document") {
                    break;
                }
            }
        }).await.unwrap();
        let result: FsReadResult = serde_json::from_value(
            client
                .fs_read(Some(id), &path.to_string_lossy(), None)
                .await
                .unwrap(),
        )
        .unwrap();
        use base64::Engine;
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(result.bytes_base64)
                .unwrap(),
            content.as_bytes()
        );
        client.unwatch("document").await.unwrap();
        client.disconnect();
        client.connect().await.unwrap();
    }
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn transcript_file_references_resolve_in_the_served_session() {
    use hanafubuki_agent::{AgentFileReferencePage, AgentSessionId, AgentTranscriptPageRequest};
    use hanafubuki_agent_app_server_protocol::method::METHOD_HISTORY_FILE_REFERENCES;
    let server = served("reference-links", &["Open [source](notes/source.rs#L3C2)."]).await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let id = first.create_session(None, None).await.unwrap();
    let root = test_paths("reference-workspace").app_data_dir;
    first
        .set_working_directory(id, &root.to_string_lossy())
        .await
        .unwrap();
    drive(&first, id, "Where is the source?").await;
    let request = AgentTranscriptPageRequest {
        session_id: AgentSessionId::new(id),
        page_size: 20,
        cursor: None,
        direction: Default::default(),
        through_revision: None,
    };
    let page: AgentFileReferencePage = first
        .request(METHOD_HISTORY_FILE_REFERENCES, &request)
        .await
        .unwrap();
    let file = page
        .items
        .iter()
        .flat_map(|item| &item.files)
        .next()
        .unwrap();
    let served_root = first.working_directory(id).await.unwrap().unwrap();
    assert_eq!(file.path, Path::new(&served_root).join("notes/source.rs"));
    assert_eq!(file.location.unwrap().column, Some(2));
    let second = client(server.address);
    second.connect().await.unwrap();
    assert!(second
        .request::<_, AgentFileReferencePage>(METHOD_HISTORY_FILE_REFERENCES, &request)
        .await
        .is_err());
    first.disconnect();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}
