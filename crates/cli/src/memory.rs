//! `memory status|reset`, through the running Agent's memory.

use crate::admin::{block_on, with_admin};
use crate::cli::{GlobalArgs, MemoryCommand};
use crate::exit::Failure;

pub(crate) fn run(global: &GlobalArgs, command: MemoryCommand) -> Result<(), Failure> {
    with_admin(global, |agent| {
        let status = block_on(agent, |agent| async move { agent.memory_status().await })?;
        match command {
            MemoryCommand::Status => {
                println!("enabled: {}", status.enabled);
                println!("sessions read: {}", status.source_count);
                println!("extracted memories: {}", status.phase_one_count);
                println!("running jobs: {}", status.running_jobs);
                if let Some(error) = &status.last_error {
                    println!("last error: {error}");
                }
                Ok(())
            }
            MemoryCommand::Reset => block_on(agent, move |agent| async move {
                agent.reset_memory(status.generation).await
            }),
        }
    })
}
