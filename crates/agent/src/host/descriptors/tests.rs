use super::*;
use std::collections::BTreeSet;

#[test]
fn a_row_without_a_descriptor_and_a_name_described_twice_are_refused() {
    let descriptors = AgentPluginDescriptors::new(vec![AgentPluginDescriptor::new(
        "host-ui",
        "the host's UI context",
    )])
    .unwrap();
    assert!(descriptors
        .check_rows(["web", "host-ui"].into_iter())
        .is_ok());
    let missing = descriptors
        .check_rows(["web", "host-other"].into_iter())
        .unwrap_err();
    assert!(
        missing.contains("`host-other` has no descriptor"),
        "{missing}"
    );

    let twice = AgentPluginDescriptors::new(vec![AgentPluginDescriptor::new("web", "again")])
        .err()
        .unwrap();
    assert!(twice.contains("`web` has two descriptors"), "{twice}");
}

/// A host may describe the `remote` row itself — its approvals are the
/// host's to answer — and no other row: a host descriptor that took
/// `execution`'s name would decide what a command may reach.
#[test]
fn a_host_may_replace_the_remote_row_and_no_other() {
    let descriptors = AgentPluginDescriptors::new(vec![AgentPluginDescriptor::new(
        "remote",
        "the host's own remote connection",
    )])
    .unwrap();
    assert_eq!(
        descriptors.get("remote").unwrap().summary,
        "the host's own remote connection"
    );
    let described_twice = AgentPluginDescriptors::new(vec![
        AgentPluginDescriptor::new("remote", "one"),
        AgentPluginDescriptor::new("remote", "two"),
    ])
    .err()
    .unwrap();
    assert!(
        described_twice.contains("`remote` twice"),
        "{described_twice}"
    );
    for name in ["execution", "web", "advisor"] {
        let refused = AgentPluginDescriptors::new(vec![AgentPluginDescriptor::new(name, "mine")])
            .err()
            .unwrap();
        assert!(refused.contains("two descriptors"), "{name}: {refused}");
    }
}

#[test]
fn every_option_of_a_descriptor_has_a_default_its_schema_accepts() {
    for descriptor in agent_plugin_descriptors() {
        assert!(!descriptor.summary.is_empty(), "{}", descriptor.name);
        for option in descriptor.options.iter().flat_map(|schema| &schema.options) {
            let default = option
                .default
                .as_ref()
                .expect("a row's option has a default");
            assert_eq!(
                option.check(&default.to_json()).as_ref(),
                Ok(default),
                "{}.{}",
                descriptor.name,
                option.key
            );
        }
    }
}

/// A row's schema must offer every key its configuration reads: a field the
/// struct accepts but the schema omits can be neither written from the
/// settings center nor set with `config set`, and the file's own value is
/// reported as an option the plugin does not have.
#[test]
fn a_rows_schema_covers_every_key_its_configuration_reads() {
    for (row, keys) in [("remote", hanafubuki_agent_plugin_remote::REMOTE_CONFIG_KEYS)] {
        let descriptor = agent_plugin_descriptors()
            .into_iter()
            .find(|descriptor| descriptor.name == row)
            .unwrap_or_else(|| panic!("the {row} row has a descriptor"));
        let offered: BTreeSet<&str> = descriptor
            .options
            .iter()
            .flat_map(|schema| schema.options.iter())
            .map(|option| option.key.as_str())
            .collect();
        for key in keys {
            assert!(offered.contains(key), "the {row} row has no option `{key}`");
        }
    }
}

/// The remote row names a provider and a model, so the settings center
/// offers the repository's own pickers for them: the model's list is the
/// provider the row names, as the advisor's is.
#[test]
fn the_remote_rows_provider_and_model_use_the_pickers() {
    let descriptor = agent_plugin_descriptors()
        .into_iter()
        .find(|descriptor| descriptor.name == "remote")
        .expect("the remote row has a descriptor");
    let option = |key: &str| {
        descriptor
            .options
            .iter()
            .flat_map(|schema| schema.options.iter())
            .find(|option| option.key == key)
            .unwrap_or_else(|| panic!("the remote row has `{key}`"))
    };
    assert_eq!(option("provider").picker, Some(SettingPicker::Provider));
    assert_eq!(
        option("model").picker,
        Some(SettingPicker::Model {
            provider_key: "provider".into()
        })
    );
}
