//! How the context's size is measured from what the Provider reported and
//! what the Agent counted after it.

use super::*;

fn reported(consumed: u64, baseline: Option<u64>) -> AgentModelUsage {
    AgentModelUsage {
        last_response_input_tokens: consumed,
        last_response_output_tokens: 0,
        cumulative_input_tokens: consumed,
        cumulative_output_tokens: 0,
        context_window_tokens: Some(1_000_000),
        context_consumed_tokens: Some(consumed),
        context_reported_tokens: Some(consumed),
        context_route: None,
        context_estimated_tokens: baseline,
        source: AgentUsageSource::ProviderReported,
        last_response_cache_read_tokens: None,
        last_response_cache_write_tokens: None,
        cumulative_cache_read_tokens: 0,
        cumulative_cache_write_tokens: 0,
        cache_reporting_responses: 0,
    }
}

#[test]
fn a_reported_count_and_its_estimate_add_only_the_growth() {
    assert_eq!(
        reported(500_000, Some(400_000)).calibrated_context_tokens(430_000),
        Some(530_000)
    );
    // Nothing grew: the Provider's count stands, an estimate below it adds
    // nothing.
    assert_eq!(
        reported(500_000, Some(400_000)).calibrated_context_tokens(380_000),
        Some(500_000)
    );
}

#[test]
fn a_report_without_its_baseline_does_not_trigger_compaction() {
    assert_eq!(
        reported(667_997, None).calibrated_context_tokens(884_619),
        None
    );
}

#[test]
fn an_estimated_count_is_the_estimate() {
    let mut estimated = reported(500_000, Some(400_000));
    estimated.source = AgentUsageSource::Estimated;
    assert_eq!(estimated.calibrated_context_tokens(120_000), Some(120_000));
}

#[test]
fn a_compaction_counts_the_installed_context_alone() {
    // The instalment drops the count of the context it replaced.
    let mut usage = reported(550_000, Some(800_000));
    usage.context_consumed_tokens = Some(240_000);
    usage.context_reported_tokens = None;
    usage.source = AgentUsageSource::Estimated;
    assert_eq!(usage.context_size_reported(), Some(240_000));
    assert_eq!(usage.calibrated_context_tokens(250_000), Some(250_000));
}

#[test]
fn an_unset_threshold_falls_back_to_eighty_percent() {
    let unset = AgentContextTokenStatus::calculate(80_000, Some(100_000), Some(10_000), true, None);
    assert_eq!(unset.auto_compact_threshold_percent, Some(80));
    assert_eq!(unset.proactive_compaction_token_limit, Some(80_000));
    assert!(unset.token_limit_reached);

    let custom =
        AgentContextTokenStatus::calculate(70_000, Some(100_000), Some(10_000), true, Some(70));
    assert_eq!(custom.auto_compact_threshold_percent, Some(70));
    assert!(custom.token_limit_reached);

    let disabled =
        AgentContextTokenStatus::calculate(90_000, Some(100_000), Some(10_000), false, None);
    assert_eq!(disabled.auto_compact_threshold_percent, None);
    assert!(!disabled.token_limit_reached);
}
