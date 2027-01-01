use super::{register_in, GuestCaller, GuestMethod};
use crate::GuestPackage;
use hanafubuki_agent_contracts::extensions::*;
use hanafubuki_agent_packages::PackageActionHandler;
use kardia_core::Context;
use std::sync::Arc;

pub(super) fn register(
    ctx: &Context,
    guest: &GuestCaller,
    package: &GuestPackage,
    issues: &mut Vec<String>,
) {
    for declaration in &package.contributes.user_actions {
        let handler = declaration.handler.clone();
        let guest = guest.clone();
        register_in::<UserActionRegistry>(
            ctx,
            UserAction {
                descriptor: ActionDescriptor {
                    id: ActionId {
                        owner: package.id.key(),
                        local_id: declaration.id.clone(),
                    },
                    title: declaration.title.clone(),
                    input: declaration.input,
                    placements: declaration.placements.clone(),
                    status_field: declaration.status_field,
                    status_pages: match &declaration.handler {
                        PackageActionHandler::Report(report)
                            if declaration.placements.contains(&ActionPlacement::Status) =>
                        {
                            report.pages.clone()
                        }
                        _ => Vec::new(),
                    },
                },
                invoke: Arc::new(move |context| {
                    let guest = guest.clone();
                    let handler = handler.clone();
                    Box::pin(async move {
                        let name = match handler {
                            PackageActionHandler::Report(report) => return Ok(report.into()),
                            PackageActionHandler::Guest(name) => name,
                        };
                        let args = serde_json::json!({
                            "id": name,
                            "argument": context.argument,
                            "continuation": context.continuation,
                            "sessionId": context.session.map(|id| id.value()),
                        });
                        let method = GuestMethod::UserAction;
                        let answer = guest
                            .call(method, args, guest.deadline(), &context.cancellation)
                            .await
                            .map_err(|error| guest.failure(method, error))?;
                        ActionOutcome::from_wire(answer).map_err(|_| {
                            format!("{} returned an invalid outcome for {name}", guest.id())
                        })
                    })
                }),
            },
            &format!("action {}", declaration.id),
            issues,
        );
    }
}
