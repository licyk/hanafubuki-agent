//! The workspace-fs plugin registers its six tools and their presenter while
//! it runs and removes them when it stops.

use std::sync::Arc;

use hanafubuki_agent_contracts::{
    BlockingService, RegistryService, ToolAvailability, ToolEffect, ToolPlanContext,
    ToolPresenterRegistry, ToolRegistry,
};
use hanafubuki_agent_foundation::blocking::InlineBlockingOperationPort;
use hanafubuki_agent_plugin_workspace_fs::workspace_fs_plugin;
use hanafubuki_agent_tool_contracts::{ToolExecutionClass, ToolSpec};
use hanafubuki_agent_workspace_fs::{WorkspaceFsPolicy, WorkspaceFsService};
use kardia_core::{Context, FiberState, PluginDef, Service};
use serde_json::Value;

async fn root_with_host_services() -> (Context, Arc<ToolRegistry>, Arc<ToolPresenterRegistry>) {
    let tools = Arc::new(ToolRegistry::default());
    let presenters = Arc::new(ToolPresenterRegistry::default());
    let provided = (tools.clone(), presenters.clone());
    let root = Context::new();
    let host = PluginDef::new(move |ctx: Context, _| {
        let (tools, presenters) = provided.clone();
        async move {
            ctx.provide_arc(tools)?;
            ctx.provide_arc(presenters)?;
            ctx.provide(BlockingService::new(Arc::new(InlineBlockingOperationPort)))?;
            Ok(())
        }
    })
    .provides([
        ToolRegistry::NAME,
        ToolPresenterRegistry::NAME,
        BlockingService::NAME,
    ]);
    root.plugin_def(&host, Value::Null)
        .unwrap()
        .settled()
        .await
        .unwrap();
    (root, tools, presenters)
}

#[tokio::test]
async fn registers_the_filesystem_tools_and_removes_them_when_stopped() {
    let workspace = tempfile::tempdir().unwrap();
    let files = WorkspaceFsService::new(
        WorkspaceFsPolicy::rooted_at(workspace.path(), std::iter::empty::<std::path::PathBuf>())
            .unwrap(),
    );
    let (root, tools, presenters) = root_with_host_services().await;
    let fiber = root
        .plugin_def(&workspace_fs_plugin(files), Value::Null)
        .unwrap();
    fiber.settled().await.unwrap();
    assert_eq!(fiber.state(), FiberState::Active);

    let snapshot = tools.registry().snapshot();
    let mut registered = snapshot
        .items()
        .map(|tool| {
            let descriptor = tool.descriptor();
            (descriptor.name.qualified(), descriptor.effect)
        })
        .collect::<Vec<_>>();
    registered.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        registered,
        [
            ("apply_patch".to_string(), ToolEffect::Mutating),
            ("delete_path".to_string(), ToolEffect::Mutating),
            ("list_directory".to_string(), ToolEffect::ReadOnly),
            ("move_path".to_string(), ToolEffect::Mutating),
            ("read_file".to_string(), ToolEffect::ReadOnly),
            ("search_text".to_string(), ToolEffect::ReadOnly),
        ]
    );
    assert!(snapshot
        .items()
        .all(|tool| tool.descriptor().execution_class == ToolExecutionClass::Exclusive));

    let read = serde_json::json!({ "path": "src/lib.rs" });
    assert_eq!(
        presenters.subject("read_file", &read).as_deref(),
        Some("src/lib.rs")
    );

    fiber.dispose().await.unwrap();
    assert!(tools.registry().snapshot().is_empty());
    assert!(presenters.registry().snapshot().is_empty());
    root.fiber().dispose().await.unwrap();
}

#[tokio::test]
async fn apply_patch_is_a_freeform_tool_or_the_function_a_provider_takes() {
    let workspace = tempfile::tempdir().unwrap();
    let files = WorkspaceFsService::new(
        WorkspaceFsPolicy::rooted_at(workspace.path(), std::iter::empty::<std::path::PathBuf>())
            .unwrap(),
    );
    let (root, tools, _presenters) = root_with_host_services().await;
    let fiber = root
        .plugin_def(&workspace_fs_plugin(files), Value::Null)
        .unwrap();
    fiber.settled().await.unwrap();

    let snapshot = tools.registry().snapshot();
    let tool = snapshot
        .items()
        .find(|tool| tool.descriptor().name.qualified() == "apply_patch")
        .expect("apply_patch is registered");
    let freeform = ToolPlanContext {
        freeform_tools: true,
        ..ToolPlanContext::default()
    };
    assert!(matches!(
        tool.availability(&freeform),
        ToolAvailability::Freeform(_)
    ));
    assert_eq!(
        tool.availability(&ToolPlanContext::default()),
        ToolAvailability::Function
    );

    // A provider that takes function tools alone reads the patch as one
    // string argument, not as the descriptor's schema.
    let Some(ToolSpec::Function(function)) = tool.function_spec() else {
        panic!("apply_patch declares the function it takes");
    };
    assert_eq!(function.name.qualified(), "apply_patch");
    assert_eq!(
        function.input_schema["required"],
        serde_json::json!(["patch"])
    );
    assert_eq!(
        function.input_schema["properties"]["patch"]["type"],
        "string"
    );
    let other = snapshot
        .items()
        .find(|tool| tool.descriptor().name.qualified() == "read_file")
        .unwrap();
    assert!(
        other.function_spec().is_none(),
        "only the freeform tool replaces its descriptor's schema"
    );

    fiber.dispose().await.unwrap();
    root.fiber().dispose().await.unwrap();
}
