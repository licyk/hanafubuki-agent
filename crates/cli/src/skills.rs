//! `skills list|install|remove`, through the running Agent's Skill catalog.

use hanafubuki_agent::{LocalSkillInstallRequest, SkillId};

use crate::admin::{block_on, with_admin};
use crate::cli::{GlobalArgs, SkillsCommand};
use crate::exit::Failure;
use hanafubuki_agent_app_server::ManagementAction;

pub(crate) fn run(global: &GlobalArgs, command: SkillsCommand) -> Result<(), Failure> {
    with_admin(global, |agent| match command {
        SkillsCommand::List => {
            let catalog = block_on(agent, |agent| async move { agent.list_skills().await })?;
            for entry in &catalog.entries {
                let state = if entry.enabled { "" } else { " (disabled)" };
                println!("{}{state}  {}", entry.id, entry.description);
            }
            for issue in &catalog.issues {
                eprintln!("warning: {}: {}", issue.path, issue.message);
            }
            Ok(())
        }
        SkillsCommand::Install {
            directory,
            overwrite,
        } => {
            let source_directory = std::path::absolute(&directory)
                .map_err(|error| Failure::usage(format!("{}: {error}", directory.display())))?;
            let entry: hanafubuki_agent::SkillCatalogEntry =
                block_on(agent, move |agent| async move {
                    agent
                        .apply(ManagementAction::InstallSkill {
                            request: LocalSkillInstallRequest {
                                source_directory,
                                overwrite,
                            },
                        })
                        .await
                })?;
            println!("installed {}", entry.id);
            Ok(())
        }
        SkillsCommand::Remove { id } => {
            let id =
                SkillId::from_untrusted(id).map_err(|error| Failure::usage(error.to_string()))?;
            block_on(agent, move |agent| async move {
                agent.apply(ManagementAction::DeleteSkill { id }).await
            })
        }
    })
}
