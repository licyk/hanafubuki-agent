use super::*;
use std::io::Cursor;

pub(super) fn pixel_png() -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(1, 1)
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

#[test]
fn attachment_blob_is_published_before_reference_use_and_deleted_with_session() {
    let (_temporary, paths, _workers, store) = open_store();
    let session_id = AgentSessionId::new(1);
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 1),
            history_mutations: Vec::new(),
        })
        .unwrap();
    let attachment = store
        .stage_image_attachment(
            session_id,
            hanafubuki_agent_kernel::PreparedAgentImage {
                bytes: pixel_png(),
                mime_type: "image/png".to_string(),
                width: 1,
                height: 1,
                display_name: "pixel.png".to_string(),
                detail: hanafubuki_agent_kernel::AgentImageDetail::Auto,
            },
        )
        .unwrap();
    assert_eq!(
        store.load_image_attachment(&attachment).unwrap(),
        pixel_png()
    );
    let mut forged_mime = attachment.clone();
    forged_mime.mime_type = "image/jpeg".to_string();
    assert!(store.load_image_attachment(&forged_mime).is_err());
    let mut forged_dimensions = attachment.clone();
    forged_dimensions.width = 2;
    assert!(store.load_image_attachment(&forged_dimensions).is_err());
    let mut referenced_item = item(1, 0, "");
    referenced_item.content = ConversationItem::UserMessage {
        text: String::new(),
        images: vec![attachment.clone()],
    };
    store
        .append_commit(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 1, 2),
            history_mutations: vec![AgentHistoryMutation::AppendItem {
                item: referenced_item,
            }],
        })
        .unwrap();
    assert_eq!(
        store
            .load_visible_image_attachment(session_id, &attachment)
            .unwrap(),
        pixel_png()
    );
    assert!(store
        .load_visible_image_attachment(AgentSessionId::new(999), &attachment)
        .is_err());
    let blob = paths
        .attachments
        .join(session_id.value().to_string())
        .join("blobs")
        .join(format!("{}.blob", attachment.attachment_id.as_str()));
    assert!(blob.is_file());

    store.delete_sessions_confirmed(&[session_id]).unwrap();
    assert!(!paths
        .attachments
        .join(session_id.value().to_string())
        .exists());
}

/// A queued load reads on the session's writer and answers each attachment
/// in order, a forged reference with its own error.
#[test]
fn a_queued_attachment_load_answers_each_attachment_in_order() {
    let (_temporary, _paths, workers, store) = open_store();
    let session_id = AgentSessionId::new(1);
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 1),
            history_mutations: Vec::new(),
        })
        .unwrap();
    let attachment = store
        .stage_image_attachment(
            session_id,
            hanafubuki_agent_kernel::PreparedAgentImage {
                bytes: pixel_png(),
                mime_type: "image/png".to_string(),
                width: 1,
                height: 1,
                display_name: "pixel.png".to_string(),
                detail: hanafubuki_agent_kernel::AgentImageDetail::Auto,
            },
        )
        .unwrap();
    let mut forged = attachment.clone();
    forged.width = 2;
    let (sender, receiver) = std::sync::mpsc::channel();

    store.enqueue_image_attachment_load(
        session_id,
        vec![forged, attachment],
        hanafubuki_agent_kernel::AgentImageAttachmentLoadAck::new(move |loaded| {
            let _ = sender.send((std::thread::current().name().map(str::to_owned), loaded));
        }),
    );

    let (thread, loaded) = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(
        thread.as_deref(),
        Some(format!("agent-history-writer-{session_id}").as_str())
    );
    assert!(loaded[0].is_err());
    assert_eq!(loaded[1].as_ref().unwrap(), &pixel_png());
    store.shutdown_session(session_id).unwrap();
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}

/// A session's export is written under its attachments, replaced by the
/// next one of its name, refused for an unknown session or a name that is
/// not a plain file name, and deleted with the session.
#[test]
fn an_export_is_replaced_by_name_and_deleted_with_its_session() {
    let (_temporary, paths, _workers, store) = open_store();
    let session_id = AgentSessionId::new(1);
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 1),
            history_mutations: Vec::new(),
        })
        .unwrap();
    let first = store
        .write_session_export(session_id, "decompress-b1.txt", "first")
        .unwrap();
    let second = store
        .write_session_export(session_id, "decompress-b1.txt", "second")
        .unwrap();
    assert_eq!(first, second);
    let exports = paths
        .attachments
        .join(session_id.value().to_string())
        .join("exports");
    assert_eq!(
        std::fs::read_to_string(exports.join("decompress-b1.txt")).unwrap(),
        "second"
    );
    assert!(store
        .write_session_export(AgentSessionId::new(999), "decompress-b1.txt", "lost")
        .is_err());
    assert!(store
        .write_session_export(session_id, "../escape.txt", "lost")
        .is_err());

    store.delete_sessions_confirmed(&[session_id]).unwrap();
    assert!(!exports.exists());
}

/// A session's content store is written whole beside its attachments, read
/// back as it was written, set aside (not deleted) when it cannot be read,
/// left alone by the blob sweep and deleted with the session.
#[test]
fn a_content_store_is_read_back_set_aside_when_unreadable_and_deleted_with_its_session() {
    let (_temporary, paths, _workers, store) = open_store();
    let session_id = AgentSessionId::new(1);
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 1),
            history_mutations: Vec::new(),
        })
        .unwrap();
    assert_eq!(store.load_compression_store(session_id).unwrap(), None);
    let mut content = hanafubuki_agent_kernel::AgentContentStore::default();
    content
        .by_hash
        .insert("hash".to_string(), "the original".to_string());
    store.write_compression_store(session_id, &content).unwrap();
    assert_eq!(
        store.load_compression_store(session_id).unwrap(),
        Some(content.clone())
    );
    assert!(store
        .write_compression_store(AgentSessionId::new(999), &content)
        .is_err());
    store
        .cleanup_unreferenced_image_attachments(session_id)
        .unwrap();
    assert!(store.load_compression_store(session_id).unwrap().is_some());

    let session_root = paths.attachments.join(session_id.value().to_string());
    std::fs::write(session_root.join("compression-store.json"), "{ not json").unwrap();
    assert_eq!(store.load_compression_store(session_id).unwrap(), None);
    let aside = std::fs::read_dir(&session_root)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("compression-store.unreadable-"))
        .collect::<Vec<_>>();
    assert_eq!(aside.len(), 1);
    store.write_compression_store(session_id, &content).unwrap();
    assert_eq!(
        store.load_compression_store(session_id).unwrap(),
        Some(content)
    );

    store.delete_sessions_confirmed(&[session_id]).unwrap();
    assert!(!session_root.exists());
}
