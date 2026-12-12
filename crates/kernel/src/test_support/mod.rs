//! Deterministic fake tools for Agent contract tests.

mod fake_tools;

pub use fake_tools::{
    fake_mutation_action, standard_fake_tool_specs, FakeRegisteredExchange, FakeTools,
};

/// The view-latch digest that makes a session's compression state panic in
/// every projection and compression tool call, to test that the panic is
/// contained. The algorithm never writes it.
pub const COMPRESSION_PANIC_MARKER: &str = "test-support: panic";

/// A kernel over `model` whose caught kernel panics reach `kernel_faults`.
pub fn service_reporting_kernel_faults(
    model: std::sync::Arc<dyn hanafubuki_agent_model_api::ModelPort>,
    registries: crate::AgentKernelRegistries,
    kernel_faults: std::sync::Arc<dyn crate::AgentKernelFaultSink>,
) -> crate::AgentService {
    crate::AgentService::with_optional_model(
        Some(model),
        registries,
        std::sync::Arc::new(crate::EphemeralAgentHistoryStore::default()),
        hanafubuki_agent_approval::ApprovalService::manual(),
        crate::FIRST_BATCH_HARD_LIMITS,
        kernel_faults,
        std::sync::Arc::new(crate::model_metadata::NoopModelMetadataStore),
    )
}

pub fn bound_tool_output_for_test(
    output: hanafubuki_agent_tool_contracts::ToolOutput,
    maximum_bytes: usize,
) -> (
    hanafubuki_agent_tool_contracts::ToolOutput,
    Option<crate::AgentToolOutputTruncation>,
) {
    crate::tool_output::bound_tool_output(output, maximum_bytes)
        .expect("test tool output must satisfy the typed contract and canonical bound")
}

pub fn canonicalize_tool_output_for_test(
    output: hanafubuki_agent_tool_contracts::ToolOutput,
    maximum_bytes: usize,
) -> (
    hanafubuki_agent_tool_contracts::ToolOutput,
    Option<crate::AgentToolOutputTruncation>,
) {
    crate::tool_output::canonicalize_tool_output(output, maximum_bytes)
}

/// Enable the real capture path without requiring a facade in kernel contracts.
pub fn with_measurements(registries: crate::AgentKernelRegistries) -> crate::AgentKernelRegistries {
    use hanafubuki_agent_contracts::{MeasurementRegistry, RegistryService};
    registries
        .measurements
        .registry()
        .register_permanent("test-history", (), MeasurementRegistry::admit)
        .unwrap();
    registries
}

pub fn measurements(
    service: &crate::AgentService,
    session: crate::AgentSessionId,
) -> Vec<crate::trajectory::Measurement> {
    let mut query = crate::trajectory::TrajectoryPageRequest::latest(
        session,
        crate::AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
    );
    query.history.direction = crate::AgentHistorySortDirection::Ascending;
    let mut measurements = Vec::new();
    loop {
        let page = service.read_record_page(&query, false).unwrap().unwrap();
        measurements.extend(page.records.into_iter().flat_map(|r| r.measurements));
        query.history.through_revision = Some(page.revision);
        query.history.cursor = page.newer;
        if query.history.cursor.is_none() {
            break;
        }
    }
    measurements
}

/// The model loop has settled and the turn is waiting for admitted commands.
pub fn waiting_for_user_commands(service: &crate::AgentService, id: crate::AgentSessionId) -> bool {
    service.waiting_for_user_commands(id).unwrap()
}
