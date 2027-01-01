use std::fs;

use hanafubuki_agent_packages::{
    load_manifest, lower_config_schema, ManifestFormat, PackageRuntime, RuntimeKind, SandboxMode,
};
use serde_json::json;

#[test]
fn v2_node_python_and_binary_manifests_parse_and_lower_settings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join(".hanafubuki-plugin")).unwrap();
    fs::write(
        root.join(".hanafubuki-plugin/plugin.json"),
        json!({
            "name": "git-insights",
            "version": "1.0.0",
            "runtime": {
                "type": "python",
                "entry": "./main.py",
                "requirements": "./requirements.txt",
                "python": "./.venv/bin/python",
                "env": { "PYTHONUTF8": "1" },
                "sandbox": "restricted"
            },
            "settings": [
                {
                    "id": "branch",
                    "label": "Default branch",
                    "type": "string",
                    "default": "main"
                },
                {
                    "id": "apiToken",
                    "label": "API Token",
                    "type": "secret"
                },
                {
                    "id": "mode",
                    "label": "Mode",
                    "type": "select",
                    "options": ["fast", "thorough"],
                    "default": "fast"
                }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let loaded = load_manifest(root).unwrap();
    assert_eq!(loaded.format, ManifestFormat::Hanafubuki);
    assert!(loaded.issues.is_empty(), "issues: {:?}", loaded.issues);
    let code = loaded.manifest.code.expect("code block");
    let Some(PackageRuntime::Http(rt)) = code.runtime else {
        panic!("expected Http runtime");
    };
    assert_eq!(rt.kind, RuntimeKind::Python);
    assert_eq!(rt.entry.as_deref(), Some("./main.py"));
    assert_eq!(rt.requirements.as_deref(), Some("./requirements.txt"));
    assert_eq!(rt.python.as_deref(), Some("./.venv/bin/python"));
    assert_eq!(rt.sandbox, SandboxMode::Restricted);
    assert_eq!(rt.env.get("PYTHONUTF8").map(String::as_str), Some("1"));

    let schema = code.config_schema.expect("lowered settings schema");
    let (lowered, issues) = lower_config_schema(&schema);
    assert!(issues.is_empty(), "lowering issues: {issues:?}");
    let keys: Vec<&str> = lowered.options.iter().map(|opt| opt.key.as_str()).collect();
    assert_eq!(keys, ["apiToken", "branch", "mode"]);
}

#[test]
fn v2_binary_runtime_reads_platforms_map() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join(".hanafubuki-plugin")).unwrap();
    fs::write(
        root.join(".hanafubuki-plugin/plugin.json"),
        json!({
            "name": "native-tool",
            "version": "0.2.0",
            "runtime": {
                "type": "binary",
                "platforms": {
                    "windows-x86_64": "./bin/native-tool.exe",
                    "linux-x86_64": "./bin/native-tool"
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let loaded = load_manifest(root).unwrap();
    assert!(loaded.issues.is_empty(), "issues: {:?}", loaded.issues);
    let Some(PackageRuntime::Http(rt)) = loaded.manifest.code.unwrap().runtime else {
        panic!("expected Http runtime");
    };
    assert_eq!(rt.kind, RuntimeKind::Binary);
    assert_eq!(rt.sandbox, SandboxMode::None);
    assert_eq!(
        rt.platforms.get("windows-x86_64").map(String::as_str),
        Some("./bin/native-tool.exe")
    );
}
