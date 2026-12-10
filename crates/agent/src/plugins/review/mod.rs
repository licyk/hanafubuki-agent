//! The `review` plugin: Codex's `/review` over the session driver. A review
//! is a durable child session of origin `Review`, started empty with
//! Codex's rubric as a prompt fragment and the target's request as its
//! first message, kept read-only by an approval rule; its final answer is
//! read as findings, and the reviewed conversation is told how it ended.
//! The plugin provides [`ReviewService`] under its name, which the facade's
//! review calls resolve per call; with the plugin off, those calls are
//! unavailable, and a review session neither sees the rubric nor is kept
//! read-only.

mod output;
mod read_only;
mod request;
mod rubric;
mod service;

use std::sync::Arc;

use hanafubuki_agent_contracts::{
    ApprovalRuleRegistry, BlockingService, ContextRendererRegistry, PromptContributorRegistry,
    Register,
};
use hanafubuki_agent_worktree::GitQueries;
use kardia_core::{Context, Inject, PluginDef, Service};

pub use self::output::{
    AgentReviewCodeLocation, AgentReviewFinding, AgentReviewLineRange, AgentReviewOutput,
};
use self::read_only::ReviewIsReadOnly;
use self::rubric::{ReviewRubricPrompt, REVIEW_INSTRUCTIONS_RENDERER};
pub(crate) use self::service::ReviewService;
use crate::session_driver::AgentSessionDriver;

/// The plugin's name, under which it provides its [`ReviewService`].
pub(crate) const REVIEW_PLUGIN: &str = "review";

pub use hanafubuki_agent_client_types::{AgentReviewCommit, AgentReviewTarget, AgentReviewTargets};

/// Registers the rubric, the read-only rule and the [`ReviewService`] over
/// `driver`, with `git` for the targets.
pub(crate) fn review_plugin(driver: AgentSessionDriver, git: GitQueries) -> PluginDef {
    PluginDef::new(move |ctx: Context, _| {
        let driver = driver.clone();
        let git = git.clone();
        async move {
            let service = Arc::new(ReviewService {
                driver,
                git,
                blocking: ctx.get::<BlockingService>()?.arc().clone(),
            });
            ctx.get::<ApprovalRuleRegistry>()?
                .register(Arc::new(ReviewIsReadOnly))?;
            ctx.get::<PromptContributorRegistry>()?
                .register(Arc::new(ReviewRubricPrompt {
                    service: service.clone(),
                }))?;
            ctx.get::<ContextRendererRegistry>()?
                .register(REVIEW_INSTRUCTIONS_RENDERER)?;
            ctx.provide_arc_as(REVIEW_PLUGIN, service)?;
            Ok(())
        }
    })
    .name(REVIEW_PLUGIN)
    .provides([REVIEW_PLUGIN])
    .inject(
        Inject::new()
            .with(ApprovalRuleRegistry::NAME)
            .with(PromptContributorRegistry::NAME)
            .with(ContextRendererRegistry::NAME)
            .with(BlockingService::NAME),
    )
}

#[cfg(test)]
mod tests;
