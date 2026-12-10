//! Read mention capabilities off the UI thread, without connecting disabled servers.

use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::bottom_pane::mentions::{Candidate, MentionType, Selection};
use crate::mentions::Catalog;
use hanafubuki_agent::AgentSessionListRequest;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::app_event::AppEvent;
use std::sync::Arc;

impl AgentBridge {
    pub(crate) fn start_file_search(
        &self,
        key: u64,
        query: String,
    ) -> tokio::sync::watch::Sender<String> {
        let (changes, queries) = tokio::sync::watch::channel(query);
        let backend = self.backend.clone();
        let session = self.session_id();
        let tx = self.app_event_tx.clone();
        self.spawn_with(move |_| async move {
            backend
                .search_files(
                    session,
                    key,
                    queries,
                    Arc::new(move |query, matches| {
                        tx.send(AppEvent::FileSearchResult {
                            key,
                            query,
                            matches,
                        });
                    }),
                )
                .await
        });
        changes
    }

    pub(super) fn load_mentions(&self) {
        let session = self.session_id();
        let backend = self.backend.clone();
        self.spawn(move |_| async move {
            // Which capabilities the driven Agent has is asked of it, so a
            // peer offers the mentions its own plugins allow.
            let statuses = backend.plugin_status().await?;
            let enabled = |name: &str| {
                statuses.as_array().is_some_and(|rows| {
                    rows.iter().any(|row| {
                        row["name"].as_str() == Some(name) && row["enabled"].as_bool() == Some(true)
                    })
                })
            };
            let skills = if enabled("skills") {
                backend.list_skills(session).await?.entries
            } else {
                Vec::new()
            };
            let plugins = if enabled("plugins") {
                backend.packages().await?
            } else {
                Vec::new()
            };
            let mut servers: Vec<String> = if enabled("mcp") {
                backend
                    .mcp_snapshot(session)
                    .await?
                    .settings
                    .servers
                    .into_iter()
                    .filter(|s| s.enabled)
                    .map(|s| s.id.as_str().to_owned())
                    .collect()
            } else {
                Vec::new()
            };
            if enabled("mcp") {
                servers.extend(
                    plugins
                        .iter()
                        .filter(|plugin| plugin.enabled)
                        .flat_map(|plugin| plugin.content.mcp_servers.iter().cloned()),
                );
                servers.sort();
                servers.dedup();
            }
            Ok(Some(AgentReply::Update(Box::new(TurnUpdate::Mentions {
                session_id: session,
                catalog: Catalog::build(skills, plugins, servers),
            }))))
        });
    }

    pub(super) fn search_mentions(&self, query: String) {
        let current = self.session_id();
        let pending = self.mention_search.clone();
        let backend = self.backend.clone();
        let generation = pending.fetch_add(1, Ordering::Relaxed) + 1;
        if query.trim().is_empty() {
            return;
        }
        self.spawn(move |_| async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if pending.load(Ordering::Relaxed) != generation {
                return Ok(None);
            }
            if !backend
                .plugin_status()
                .await?
                .as_array()
                .is_some_and(|rows| {
                    rows.iter()
                        .any(|status| status["name"] == "threads" && status["enabled"] == true)
                })
            {
                return Ok(None);
            }
            let page = backend
                .list_sessions(AgentSessionListRequest {
                    search: Some(query.clone()),
                    page_size: 50,
                    ..Default::default()
                })
                .await?;
            let candidates = page
                .sessions
                .into_iter()
                .filter(|s| Some(s.session_id) != current)
                .map(|s| {
                    let title = s
                        .title
                        .map(|title| title.value)
                        .unwrap_or_else(|| format!("Session {}", s.session_id));
                    let title = title
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(160)
                        .collect::<String>();
                    let thread_id = backend.thread_id(s.session_id)?;
                    Ok(Candidate {
                        display_name: title.clone(),
                        description: s.cwd,
                        search_terms: vec![title.clone()],
                        mention_type: MentionType::Task,
                        selection: Selection::Tool {
                            insert_text: format!("@{title}"),
                            path: Some(format!("thread://{thread_id}")),
                        },
                    })
                })
                .collect::<Result<_, String>>()?;
            Ok(Some(AgentReply::Update(Box::new(
                TurnUpdate::MentionTasks {
                    session_id: current,
                    query,
                    candidates,
                },
            ))))
        });
    }
}
