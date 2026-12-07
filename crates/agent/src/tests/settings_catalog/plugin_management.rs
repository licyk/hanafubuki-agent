//! Managing the plugins is its own tab: what is installed, where it came
//! from and what a new one starts as are not settings a plugin reads, and a
//! person looking for one should not have to search a plugin's own page.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn managing_the_plugins_is_a_group_of_its_own() {
    let (service, paths, _config) = service_with_config("settings-plugin-management", |_, _| {});
    let catalog = service.settings_catalog().await.unwrap();
    let group = |id: &str| {
        catalog
            .collections
            .iter()
            .find(|collection| collection.id == id)
            .unwrap_or_else(|| panic!("the catalog has `{id}`"))
            .group
    };
    for id in ["plugins", "packages", "packageDefaults", "marketplaces"] {
        assert_eq!(
            group(id),
            SettingsGroup::PluginManagement,
            "`{id}` is management, not a plugin's settings"
        );
    }
    done(service, paths);
}
