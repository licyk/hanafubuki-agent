use super::*;

use std::collections::HashMap;

#[test]
fn child_process_environment_replaces_one_atomic_snapshot() {
    let environment = ChildProcessEnvironment::default();
    environment.replace(HashMap::from([
        (
            "HTTP_PROXY".to_string(),
            Some("http://proxy:8080".to_string()),
        ),
        ("HTTPS_PROXY".to_string(), None),
        ("=C:".to_string(), Some(r"C:\Users\example".to_string())),
    ]));
    assert_eq!(
        environment.snapshot(),
        HashMap::from([
            (
                "HTTP_PROXY".to_string(),
                Some("http://proxy:8080".to_string())
            ),
            ("HTTPS_PROXY".to_string(), None),
            ("=C:".to_string(), Some(r"C:\Users\example".to_string())),
        ])
    );

    environment.replace(HashMap::from([(
        "NO_PROXY".to_string(),
        Some("localhost".to_string()),
    )]));
    assert_eq!(
        environment.snapshot(),
        HashMap::from([("NO_PROXY".to_string(), Some("localhost".to_string()))])
    );
}

#[test]
fn child_process_environment_keeps_inherited_and_final_overlays_separate() {
    let environment = ChildProcessEnvironment::with_inherited_overlay(HashMap::from([
        ("LD_LIBRARY_PATH".to_string(), None),
        (
            "PATH".to_string(),
            Some("/home/user/bin:/usr/bin".to_string()),
        ),
    ]));
    environment.replace(HashMap::from([(
        "HTTP_PROXY".to_string(),
        Some("http://proxy:8080".to_string()),
    )]));

    assert_eq!(
        environment.inherited_snapshot(),
        HashMap::from([
            ("LD_LIBRARY_PATH".to_string(), None),
            (
                "PATH".to_string(),
                Some("/home/user/bin:/usr/bin".to_string())
            ),
        ])
    );
    assert_eq!(
        environment.snapshot(),
        HashMap::from([(
            "HTTP_PROXY".to_string(),
            Some("http://proxy:8080".to_string())
        )])
    );
}

#[test]
fn desktop_routes_fill_holes_and_manual_overlays_leave_other_host_values_intact() {
    let environment = ChildProcessEnvironment::with_inherited_overlay(HashMap::from([(
        "all_proxy".into(),
        Some("http://inherited".into()),
    )]));
    environment.replace(HashMap::from([("APP_FLAG".into(), Some("keep".into()))]));
    environment.set_proxy_environment(
        HashMap::from([("HTTP_PROXY".into(), Some("http://desktop".into()))]),
        HashMap::new(),
    );
    let mut inherited = HashMap::new();
    environment.apply_proxy_defaults(&mut inherited, true);
    assert!(inherited.is_empty());
    let mut clear = HashMap::new();
    environment.apply_proxy_defaults(&mut clear, false);
    assert_eq!(clear["HTTP_PROXY"].as_deref(), Some("http://desktop"));
    for value in [Some("http://manual".to_owned()), None] {
        environment.set_proxy_environment(
            HashMap::new(),
            HashMap::from([("HTTP_PROXY".into(), value.clone())]),
        );
        let snapshot = environment.snapshot();
        assert_eq!(snapshot["APP_FLAG"].as_deref(), Some("keep"));
        assert_eq!(snapshot["HTTP_PROXY"], value);
    }
}
