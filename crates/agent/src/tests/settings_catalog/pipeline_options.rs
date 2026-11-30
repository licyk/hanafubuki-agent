use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn the_catalog_sets_and_resets_the_memory_pipeline_and_patch_preview() {
    let (service, paths, config) = service_with_config("memory-patch-options", |_, _| {});
    let keys = [
        ("memory.version", json!("v1")),
        ("memory.dualWrite", json!(true)),
        ("memory.dedicatedTools", json!(true)),
        (
            "pluginOptions.workspace-fs.applyPatchStreamingEvents",
            json!(true),
        ),
    ];
    for reset in [false, true] {
        let changes = keys
            .iter()
            .map(|(key, value)| SettingChange {
                key: (*key).into(),
                op: if reset {
                    SettingWriteOp::Reset
                } else {
                    SettingWriteOp::Set(value.clone())
                },
            })
            .collect();
        service
            .write_setting_values(SettingsWrite { changes })
            .await
            .unwrap();
        let catalog = service.settings_catalog().await.unwrap();
        for (key, expected) in &keys {
            let state = catalog
                .sections
                .iter()
                .flat_map(|section| &section.values)
                .find(|state| state.key == *key)
                .unwrap();
            if reset {
                assert_ne!(state.source, SettingSource::User, "{key}");
            } else {
                assert_eq!(state.source, SettingSource::User, "{key}");
                assert_eq!(state.value.as_ref().unwrap().to_json(), *expected, "{key}");
            }
        }
        if reset {
            assert_eq!(config.settings().unwrap().memory, Default::default());
        }
    }
    done(service, paths);
}
