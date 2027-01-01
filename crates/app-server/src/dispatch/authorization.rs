use super::method;

pub(super) fn requires_management(name: &str) -> bool {
    use method::*;
    matches!(
        name,
        METHOD_SHUTDOWN
            | METHOD_DAEMON_FORCE_SHUTDOWN
            | METHOD_EXTENSIONS_INVOKE
            | METHOD_EXTENSIONS_LIST
            | METHOD_STATUS_WIDGETS_LIST
            | METHOD_SESSION_THREAD_SEARCH
            | METHOD_SESSION_THREAD_PROGRESS
            | METHOD_SETTINGS_SECRET
            | METHOD_MANAGEMENT_APPLY
            | METHOD_MAINTENANCE
            | METHOD_SETTINGS_ACTION
            | METHOD_SETTINGS_WRITE
            | METHOD_SETTINGS_VIEW
            | METHOD_SETTINGS_CATALOG
            | METHOD_PROVIDERS_REGISTRY
            | METHOD_MCP_SNAPSHOT
            | METHOD_MCP_OAUTH_START
            | METHOD_MCP_OAUTH_COMPLETE
            | METHOD_MCP_OAUTH_CANCEL
            | METHOD_PACKAGES_GRANT_PERMISSIONS
            | METHOD_PACKAGES_SET_SETTINGS
            | METHOD_PERMISSIONS_APPROVE
            | METHOD_MODEL_FORGET
            | METHOD_MEMORY_RESET
            | METHOD_TUI_PATCH
            | METHOD_INTERFACE_PATCH
            | METHOD_PACKAGES_STATUS
            | METHOD_SESSION_SET_SANDBOX_MODE
            | METHOD_SESSION_SET_PERMISSION_MODE
    )
}
