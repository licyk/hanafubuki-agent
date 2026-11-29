//! A native host supplies the editor's supported languages. Each admitted
//! turn reads one snapshot, even when it makes several model requests.
mod tool;

use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent::test_support::{
    assistant_events, configure_test_provider, service_with_host, test_host, tool_events,
    FakeServer, TEST_SHUTDOWN_DEADLINE,
};
use hanafubuki_agent::{
    AgentPluginDescriptor, AgentPluginGroup, AgentPluginRow, AgentSessionMode, AgentToolDisplay,
};
use hanafubuki_agent_contracts::{
    CancellationToken, ContextRenderer, ContextRendererRegistry, ContextRole, ContextSectionKind,
    ContextSlot, PromptContributor, PromptContributorRegistry, PromptFragment, PromptRequest,
    Register, ToolPresenterRegistry, ToolRegistry, TurnAdmissionContributor, TurnAdmissionFuture,
    TurnAdmissionRegistry, TurnAdmissionRequest, TurnExtensions,
};
use kardia_core::{Context, Inject, PluginDef, Service};
use parking_lot::RwLock;

const KIND: ContextSectionKind = ContextSectionKind::fixed("editor_languages");
struct Languages(Vec<String>);
struct Editor(Arc<RwLock<Vec<String>>>);

impl TurnAdmissionContributor for Editor {
    fn id(&self) -> &str {
        "editor-languages"
    }
    fn rank(&self) -> u32 {
        0
    }

    fn contribute<'a>(
        &'a self,
        _: &'a TurnAdmissionRequest,
        _: CancellationToken,
    ) -> TurnAdmissionFuture<'a> {
        Box::pin(async {
            Ok(TurnExtensions::default().with(Arc::new(Languages(self.0.read().clone()))))
        })
    }
}

struct LanguageList;

impl PromptContributor for LanguageList {
    fn id(&self) -> &str {
        "editor-languages"
    }
    fn rank(&self) -> u32 {
        0
    }

    fn contribute(&self, request: &PromptRequest<'_>) -> Vec<PromptFragment> {
        let Some(languages) = request.turn.get::<Languages>() else {
            return Vec::new();
        };
        vec![PromptFragment {
            kind: KIND,
            version: None,
            content: languages.0.join(", "),
        }]
    }
}

fn editor_plugin(languages: Arc<RwLock<Vec<String>>>) -> PluginDef {
    PluginDef::new(move |ctx: Context, _| {
        let editor = Editor(languages.clone());
        async move {
            ctx.get::<ToolRegistry>()?
                .register(Arc::new(tool::SupportsLanguage::new()?))?;
            ctx.get::<ToolPresenterRegistry>()?
                .register(Arc::new(tool::LanguagePresenter))?;
            ctx.get::<TurnAdmissionRegistry>()?
                .register(Arc::new(editor))?;
            ctx.get::<PromptContributorRegistry>()?
                .register(Arc::new(LanguageList))?;
            ctx.get::<ContextRendererRegistry>()?
                .register(ContextRenderer {
                    kind: KIND,
                    slot: ContextSlot::Capabilities,
                    order: 500,
                    role: ContextRole::User,
                    preamble: "Languages available in the editor:\n",
                    epilogue: "",
                    versioned: false,
                })?;
            Ok(())
        }
    })
    .name("editor-languages")
    .inject(
        Inject::new()
            .with(ToolRegistry::NAME)
            .with(ToolPresenterRegistry::NAME)
            .with(TurnAdmissionRegistry::NAME)
            .with(PromptContributorRegistry::NAME)
            .with(ContextRendererRegistry::NAME),
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = FakeServer::start(vec![
        (
            tool_events("editor_supports", r#"{"language":"Rust"}"#),
            Duration::ZERO,
        ),
        (assistant_events("Ready."), Duration::ZERO),
        (assistant_events("Ready."), Duration::ZERO),
    ])
    .await;
    let languages = Arc::new(RwLock::new(Vec::new()));
    let (service, paths, _) = service_with_host(
        "editor-languages",
        |paths| {
            let mut host = test_host(paths);
            host.plugins.push((
                AgentPluginRow::unconfigured(
                    AgentPluginGroup::Capability,
                    editor_plugin(languages.clone()),
                ),
                AgentPluginDescriptor::new(
                    "editor-languages",
                    "Languages available in the host editor",
                ),
            ));
            host
        },
        |_, config| {
            configure_test_provider(config, &server.base_url, None);
            config.set_plugin_disabled("titles", true).unwrap();
        },
    );
    service.start_plugins().await;
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await?;
    for language in ["Rust", "Python"] {
        *languages.write() = vec![language.to_owned()];
        service
            .start_turn(session.id, "Which languages are available?".into())
            .await?;
        let requests = server.requests();
        let request: serde_json::Value = serde_json::from_slice(&requests.last().unwrap().body)?;
        let expected = format!("Languages available in the editor:\n{language}");
        let mut messages = request["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.pointer("/content/0/text")?.as_str());
        assert!(
            messages.any(|text| text.contains(&expected)),
            "missing editor languages"
        );
        println!("{expected}");
    }
    let call = service.tool_display(session.id, "call-tool")?.unwrap();
    assert_eq!(call.subject.as_deref(), Some("Rust"));
    let Some(AgentToolDisplay::Text { text }) = call.display else {
        return Err("expected the recorded editor tool result".into());
    };
    assert_eq!(text, "Rust syntax highlighting is available.");
    println!("{text}");
    assert!(service
        .shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE)
        .is_empty());
    drop(service);
    std::fs::remove_dir_all(paths.app_data_dir)?;
    Ok(())
}
