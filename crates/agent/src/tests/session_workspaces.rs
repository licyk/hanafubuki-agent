use super::*;
use hanafubuki_agent_contracts::TurnWorkspace;
use hanafubuki_agent_kernel::{
    AgentChildSessionBase, AgentChildSessionRequest, AgentSessionOrigin, AgentSessionPersistence,
};

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_sessions_keep_distinct_files_context_skills_and_execution_roots() {
    let arguments = json!({"path":"identity.txt", "offset":0, "maxBytes":128}).to_string();
    let server = FakeServer::start(vec![
        (tool_events("read_file", &arguments), Duration::ZERO),
        (tool_events("read_file", &arguments), Duration::ZERO),
        (assistant_events("Done."), Duration::ZERO),
        (assistant_events("Done."), Duration::ZERO),
    ])
    .await;
    let (service, paths) = configured_service("session-workspace-isolation", &server.base_url);
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    std::fs::write(left.path().join("identity.txt"), "left-unique-content").unwrap();
    std::fs::write(right.path().join("identity.txt"), "right-unique-content").unwrap();
    for (root, name) in [(left.path(), "left-skill"), (right.path(), "right-skill")] {
        let directory = root.join(".agents/skills").join(name);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("SKILL.md"),
            format!(
                "---\nname: {name}\ndescription: A workspace skill.\n---\nUse this workspace.\n"
            ),
        )
        .unwrap();
    }
    let secondary = left.path().join("extra");
    let skill = secondary.join(".agents/skills/secondary");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: secondary\ndescription: Secondary root skill.\n---\nUse the secondary root.",
    )
    .unwrap();
    let a = service
        .create_session_with_workspaces(
            AgentSessionMode::Default,
            None,
            vec![
                left.path().to_string_lossy().into(),
                secondary.to_string_lossy().into(),
            ],
        )
        .await
        .unwrap();
    let b = service
        .create_session_with_workspace(
            AgentSessionMode::Default,
            None,
            right.path().to_string_lossy().into(),
        )
        .await
        .unwrap();
    let ta = service
        .test_session_driver()
        .collect_turn_extensions(a.id, a.mode)
        .await
        .unwrap();
    let tb = service
        .test_session_driver()
        .collect_turn_extensions(b.id, b.mode)
        .await
        .unwrap();
    let ac = ta
        .get::<hanafubuki_agent_skills::SkillTurnCatalog>()
        .unwrap();
    let bc = tb
        .get::<hanafubuki_agent_skills::SkillTurnCatalog>()
        .unwrap();
    assert!(ac.entries.iter().any(|entry| entry.name == "left-skill"));
    assert!(!ac.entries.iter().any(|entry| entry.name == "right-skill"));
    assert!(ac.entries.iter().any(|entry| entry.name == "secondary"));
    assert!(!bc.entries.iter().any(|entry| entry.name == "secondary"));
    assert!(bc.entries.iter().any(|entry| entry.name == "right-skill"));
    assert!(!bc.entries.iter().any(|entry| entry.name == "left-skill"));
    let ar = ta.get::<TurnWorkspace>().unwrap().roots.clone();
    let br = tb.get::<TurnWorkspace>().unwrap().roots.clone();
    assert_eq!(ar.len(), 2);
    assert_ne!(ar, br);
    let ae = service.test_executions().with_workspace_roots(ar.clone());
    let be = service.test_executions().with_workspace_roots(br.clone());
    assert_eq!(ae.working_directory(), ar.first().cloned());
    assert_eq!(be.working_directory(), br.first().cloned());
    let (a_result, b_result) = tokio::join!(
        service.start_turn(a.id, "Read identity.txt".to_string().into()),
        service.start_turn(b.id, "Read identity.txt".to_string().into())
    );
    a_result.unwrap();
    b_result.unwrap();
    for (session, expected, other) in [
        (a.id, "left-unique-content", "right-unique-content"),
        (b.id, "right-unique-content", "left-unique-content"),
    ] {
        let page = service
            .read_transcript_page(crate::AgentTranscriptPageRequest {
                session_id: session,
                page_size: 50,
                cursor: None,
                direction: crate::AgentHistorySortDirection::Ascending,
                through_revision: None,
            })
            .unwrap();
        let events = serde_json::to_string(&page).unwrap();
        assert!(events.contains(expected), "{events}");
        assert!(!events.contains(other), "{events}");
    }
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test]
async fn workspace_binding_survives_fork_child_and_reopen_and_refuses_missing_paths() {
    let (service, paths, config) = service_with_config("session-workspace-reopen", |_, config| {
        configure_test_provider(config, "http://127.0.0.1:1/v1", None)
    });
    let root = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let secondary =
        hanafubuki_agent_foundation::paths::ResolvedPath::resolve(second.path()).unwrap();
    let path = root.path().to_string_lossy().to_string();
    let expected = hanafubuki_agent_foundation::paths::ResolvedPath::resolve(root.path()).unwrap();
    let session = service
        .create_session_with_workspaces(
            AgentSessionMode::Default,
            None,
            vec![path, secondary.native_text().into()],
        )
        .await
        .unwrap();
    let fork = service
        .fork_session_at_head(AgentSessionHeadForkRequest {
            source_session_id: session.id,
            source_generation: session.generation,
            source_revision: session.revision,
        })
        .unwrap()
        .session;
    let child = service
        .test_session_driver()
        .create_child(AgentChildSessionRequest {
            parent_session_id: session.id,
            origin: AgentSessionOrigin::Side,
            persistence: AgentSessionPersistence::Durable,
            base: AgentChildSessionBase::Empty,
            context: Vec::new(),
            scope: Default::default(),
            role_instructions: None,
        })
        .unwrap();
    assert_eq!(
        service.session_summary(session.id).unwrap().cwd.as_deref(),
        Some(expected.native_text())
    );
    for id in [session.id, fork.id, child.id] {
        let roots = service.session_workspace_roots(id).unwrap();
        assert_eq!(roots.roots().len(), 2);
        assert_eq!(roots.roots()[1], secondary.native());
        assert_eq!(
            service
                .core
                .session_workspace(id)
                .unwrap()
                .execution_root
                .as_deref(),
            Some(expected.native_text())
        );
    }
    let invalid = root.path().join("not-directory");
    std::fs::write(&invalid, "file").unwrap();
    assert!(service
        .create_session_with_workspace(
            AgentSessionMode::Default,
            None,
            invalid.to_string_lossy().into()
        )
        .await
        .is_err());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    drop(service);
    let reopened = AgentApplicationService::new_with_host(
        config,
        test_host(&paths),
        AgentStoragePaths::under(paths.data_dir.join("agent-test")),
        SkillRoots {
            system: paths.data_dir.join("agent-test/skills-bundled"),
            user: paths.data_dir.join("agent-test/skills-user"),
            install_bundled_system_skills: false,
            state_file: paths.data_dir.join("agent-test/skills-state.json"),
        },
        hanafubuki_agent_process::executor::ExecutorManager::default(),
    )
    .unwrap();
    assert_eq!(
        reopened
            .session_workspace_roots(session.id)
            .unwrap()
            .primary()
            .to_string_lossy(),
        expected.native_text()
    );
    assert_eq!(
        reopened
            .session_workspace_roots(session.id)
            .unwrap()
            .roots()[1],
        secondary.native()
    );
    drop(second);
    assert!(reopened.session_workspace_roots(session.id).is_err());
    assert_eq!(
        reopened.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test]
async fn clipboard_images_are_normalized_staged_and_readable_without_a_file_path() {
    use image::{DynamicImage, ImageFormat};
    let (service, paths) = configured_service("clipboard-bytes", "http://127.0.0.1:1/v1");
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    let mut bytes = std::io::Cursor::new(Vec::new());
    DynamicImage::new_rgba8(4, 3)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    let attachment = service
        .import_image_bytes(
            session.id,
            bytes.into_inner(),
            "clipboard.png".into(),
            hanafubuki_agent_kernel::AgentImageDetail::Auto,
        )
        .unwrap();
    let staged = crate::prepare_and_stage_images(
        &service.core,
        &service.files,
        session.id,
        vec![DesktopAgentImageInput {
            path: None,
            attachment: Some(attachment.clone()),
            display_name: "clipboard.png".into(),
            detail: hanafubuki_agent_kernel::AgentImageDetail::Auto,
        }],
    )
    .unwrap();
    assert_eq!(staged, vec![attachment.clone()]);
    let preview = service.read_image_preview(session.id, attachment).unwrap();
    assert!(preview.width <= 512 && preview.height <= 512);
    assert_eq!(preview.width * 3, preview.height * 4);
    assert!(preview.data_url.starts_with("data:image/png;base64,"));
    assert!(service
        .import_image_bytes(
            session.id,
            b"bad image".to_vec(),
            "bad.png".into(),
            hanafubuki_agent_kernel::AgentImageDetail::Auto
        )
        .is_err());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test]
async fn workspace_browser_reads_outside_the_workspace_and_filters_protected_children() {
    use hanafubuki_agent_foundation::paths::{PathKey, ResolvedPath};
    let parent = tempfile::tempdir().unwrap();
    let extra = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let extra_root = extra.path().to_path_buf();
    #[cfg(unix)]
    let extra_root = {
        let alias = outside.path().join("extra-root");
        std::os::unix::fs::symlink(&extra_root, &alias).unwrap();
        alias
    };
    let secret = parent.path().join("private");
    std::fs::create_dir(&secret).unwrap();
    std::fs::write(secret.join("credential"), "protected").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), parent.path().join("external")).unwrap();
        std::os::unix::fs::symlink(&secret, parent.path().join("alias")).unwrap();
    }
    let (service, paths, _) = service_with_host(
        "file-browser",
        |paths| {
            let mut host = test_host(paths);
            host.workspace = Arc::new(FixedWorkspaceRoots {
                roots: agent_workspace_roots_from([parent.path().to_owned()]).unwrap(),
                protected_roots: vec![secret.clone()],
            });
            host
        },
        |_, cfg| configure_test_provider(cfg, "http://127.0.0.1:1/v1", None),
    );
    let id = service
        .create_session_with_workspaces(
            AgentSessionMode::Default,
            None,
            vec![
                parent.path().to_string_lossy().into_owned(),
                extra_root.to_string_lossy().into_owned(),
            ],
        )
        .await
        .unwrap()
        .id;
    std::fs::write(parent.path().join("main.txt"), "hello").unwrap();
    let sibling = extra_root.join("extra.txt");
    std::fs::write(&sibling, "next").unwrap();
    let entries = service
        .browse_workspace_directory(Some(id), parent.path())
        .unwrap();
    let names: Vec<_> = entries
        .entries
        .iter()
        .map(|entry| {
            entry
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    // Even the workspace root's parent is reachable now.
    let expected_parent = ResolvedPath::resolve(parent.path().parent().unwrap()).unwrap();
    assert_eq!(
        &PathKey::of(entries.parent.as_deref().unwrap()),
        expected_parent.key()
    );
    assert!(names.iter().any(|name| name == "main.txt"), "{names:?}");
    // The protected directory is hidden, whatever the workspace allows.
    assert!(!names.iter().any(|name| name == "private"), "{names:?}");
    #[cfg(unix)]
    assert!(
        !names.iter().any(|name| name == "alias"),
        "a symlink into the protected roots is filtered: {names:?}"
    );
    assert_eq!(
        service
            .read_workspace_document(Some(id), std::path::Path::new("main.txt"), 5)
            .unwrap()
            .bytes,
        b"hello"
    );
    assert!(service
        .read_workspace_document(Some(id), std::path::Path::new("main.txt"), 4)
        .is_err());
    let source = parent.path().join("main.txt");
    let linked = service
        .resolve_document_link(Some(id), &source, std::path::Path::new("main.txt"))
        .unwrap();
    assert_eq!(
        &PathKey::of(&linked),
        ResolvedPath::resolve(&source).unwrap().key()
    );
    // A document link may leave the workspace; the protected roots do not.
    assert!(service
        .resolve_document_link(Some(id), &source, &secret.join("credential"))
        .is_err());
    let read = service
        .read_workspace_document(Some(id), &sibling, 4)
        .unwrap();
    let resolved = ResolvedPath::resolve(&sibling).unwrap();
    assert_eq!(&PathKey::of(&read.path), resolved.key());
    assert!(service
        .read_workspace_document(Some(id), &secret.join("credential"), 100)
        .is_err());
    // Outside the workspace is readable like anything else: the boundary
    // is the model tools' (`workspace-fs`), not the person's browser's.
    std::fs::create_dir_all(outside.path().join("a-project")).unwrap();
    std::fs::write(outside.path().join("a-file"), "x").unwrap();
    let outside_file = outside.path().join("a-file");
    let entries = service
        .browse_workspace_directory(Some(id), outside.path())
        .unwrap();
    let names: Vec<_> = entries
        .entries
        .iter()
        .map(|entry| {
            entry
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(names.iter().any(|name| name == "a-project"), "{names:?}");
    assert!(names.iter().any(|name| name == "a-file"), "{names:?}");
    assert_eq!(
        service
            .read_workspace_document(Some(id), &outside_file, 100)
            .unwrap()
            .bytes,
        b"x"
    );
    let linked = service
        .resolve_document_link(Some(id), &outside_file, std::path::Path::new("."))
        .unwrap();
    assert_eq!(
        &PathKey::of(&linked),
        ResolvedPath::resolve(outside.path()).unwrap().key()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let _watch = service
        .watch_workspace_document(Some(id), &outside_file, move || {
            let _ = tx.send(());
        })
        .unwrap();
    let replacement = outside.path().join("replacement");
    std::fs::write(&replacement, "changed").unwrap();
    std::fs::rename(replacement, &outside_file).unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let listed = service.list_directories(outside.path()).unwrap();
    let names: Vec<_> = listed
        .entries
        .iter()
        .map(|entry| {
            entry
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(names.iter().any(|name| name == "a-project"), "{names:?}");
    // Files are not offered: `/cd` takes a directory, so a file would be a
    // row that cannot be chosen.
    assert!(!names.iter().any(|name| name == "a-file"), "{names:?}");
    assert!(listed.entries.iter().all(|entry| entry.directory));
    let (tx, rx) = std::sync::mpsc::channel();
    let _watch = service
        .watch_workspace_document(Some(id), &sibling, move || {
            let _ = tx.send(());
        })
        .unwrap();
    let replacement = extra.path().join("replacement");
    std::fs::write(&replacement, "changed").unwrap();
    std::fs::rename(replacement, resolved.system()).unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        service
            .read_workspace_document(Some(id), &sibling, 7)
            .unwrap()
            .bytes,
        b"changed"
    );
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}
