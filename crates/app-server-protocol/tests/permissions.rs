//! The permission methods' payloads: what a client writes, the server reads
//! back, and what it answers, the client reads back as the same value.

use hanafubuki_agent_app_server_protocol::{
    PermissionsApproveParams, SessionPermissionModesResult, SessionSetPermissionModeParams,
    SessionSetSandboxModeParams,
};

/// Each value crosses as the same JSON: what the client writes, the server
/// reads back, and what it answers, the client reads back. The comparison is
/// of the JSON, not of `PartialEq`, since that is what crosses.
fn round_trip<T>(value: T)
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    let json = serde_json::to_value(&value).unwrap();
    let back: serde_json::Value =
        serde_json::to_value(serde_json::from_value::<T>(json.clone()).unwrap()).unwrap();
    assert_eq!(back, json);
}

#[test]
fn a_permission_and_a_sandbox_mode_are_named_as_their_types_write_them() {
    let permission = SessionSetPermissionModeParams {
        session_id: 7,
        mode: "auto-review".to_string(),
    };
    assert_eq!(
        serde_json::to_value(&permission).unwrap(),
        serde_json::json!({ "sessionId": 7, "mode": "auto-review" })
    );
    round_trip(permission);

    let sandbox = SessionSetSandboxModeParams {
        session_id: 7,
        mode: "workspace-write".to_string(),
    };
    assert_eq!(
        serde_json::to_value(&sandbox).unwrap(),
        serde_json::json!({ "sessionId": 7, "mode": "workspace-write" })
    );
    round_trip(sandbox);
}

#[test]
fn what_permissions_reports_crosses_with_the_sandbox_override_alone_absent() {
    let overridden = SessionPermissionModesResult {
        permission: Some("full-access".to_string()),
        configured: "manual".to_string(),
        sandbox: "full-access".to_string(),
        sandbox_override: Some("full-access".to_string()),
        windows_setup: true,
        sandbox_available: true,
        sandbox_reason: None,
    };
    assert_eq!(
        serde_json::to_value(&overridden).unwrap(),
        serde_json::json!({
            "permission": "full-access",
            "configured": "manual",
            "sandbox": "full-access",
            "sandboxOverride": "full-access",
            "windowsSetup":true,
            "sandboxAvailable": true,
        }),
        "a reason nobody gave is not written"
    );
    round_trip(overridden);

    let configured = SessionPermissionModesResult {
        permission: None,
        configured: "manual".to_string(),
        sandbox: "read-only".to_string(),
        sandbox_override: None,
        windows_setup: true,
        sandbox_available: false,
        sandbox_reason: Some("no sandbox on this machine".to_string()),
    };
    round_trip(configured);
}

#[test]
fn an_approval_names_the_session_and_the_denial() {
    let approve = PermissionsApproveParams {
        session_id: 7,
        review_id: "review-1".to_string(),
    };
    assert_eq!(
        serde_json::to_value(&approve).unwrap(),
        serde_json::json!({ "sessionId": 7, "reviewId": "review-1" })
    );
    round_trip(approve);
}
#[test]
fn a_watch_names_itself_and_what_changed() {
    use hanafubuki_agent_app_server_protocol::{
        FsChangedNotification, FsUnwatchParams, FsWatchParams,
    };

    let watch = FsWatchParams {
        session_id: Some(7),
        path: "/workspace/a.md".to_string(),
        watch_id: "sidebar-1".to_string(),
    };
    assert_eq!(
        serde_json::to_value(&watch).unwrap(),
        serde_json::json!({
            "sessionId": 7,
            "path": "/workspace/a.md",
            "watchId": "sidebar-1",
        }),
        "the id is the client's, so it survives the trip"
    );
    round_trip(watch);

    round_trip(FsUnwatchParams {
        watch_id: "sidebar-1".to_string(),
    });
    round_trip(FsChangedNotification {
        watch_id: "sidebar-1".to_string(),
        changed_paths: vec!["/workspace/a.md".to_string()],
    });
}
