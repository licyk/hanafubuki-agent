//! Live status bar widgets contributed by v2 extensions over Host Bridge.

use std::sync::LazyLock;

use hanafubuki_agent_app_server_protocol::extensions::{StatusWidget, StatusWidgetCatalog};
use parking_lot::RwLock;

static WIDGETS: LazyLock<RwLock<StatusWidgetCatalog>> =
    LazyLock::new(|| RwLock::new(StatusWidgetCatalog::default()));

pub(crate) fn replace(catalog: StatusWidgetCatalog) -> bool {
    let mut guard = WIDGETS.write();
    if *guard == catalog {
        return false;
    }
    *guard = catalog;
    true
}

pub(crate) fn clear() {
    let mut guard = WIDGETS.write();
    if !guard.widgets.is_empty() || guard.revision != 0 {
        *guard = StatusWidgetCatalog::default();
    }
}

pub(crate) fn widgets() -> Vec<StatusWidget> {
    WIDGETS.read().widgets.clone()
}
