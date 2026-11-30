use super::*;

impl AgentMemoryApplication {
    pub(crate) fn new(
        config: AgentConfig,
        core: AgentService,
        root: std::path::PathBuf,
        history: Arc<FileAgentHistoryStore>,
        workers: BackgroundWorkerGroup,
    ) -> Self {
        let (work_sender, work_receiver) = mpsc::sync_channel(64);
        let application = Self {
            config,
            core,
            root,
            history: history.clone(),
            session_versions: Default::default(),
            repositories: Default::default(),
            work_sender,
            supervisor_gone: Arc::default(),
            #[cfg(test)]
            scan_signals: Arc::default(),
        };
        let supervisor = application.clone();
        if let Err(error) = workers.spawn("agent-memory-supervisor", move |cancellation| {
            supervisor::run_memory_supervisor(supervisor, history, work_receiver, cancellation)
        }) {
            log::warn!("could not start memory supervisor: {error}");
        }
        application.signal_scan(None);
        application
    }

    pub fn repository(&self) -> Result<AgentMemoryRepository, String> {
        self.repository_for(self.read_version(&self.settings()?))
    }

    pub(crate) fn read_version(
        &self,
        settings: &hanafubuki_agent_config::AgentMemorySettings,
    ) -> MemoryVersion {
        settings.version.unwrap_or_else(|| {
            if settings.enabled
                && settings.dual_write != Some(false)
                && matches!(self.root.try_exists(), Ok(false))
            {
                MemoryVersion::V2
            } else {
                MemoryVersion::V1
            }
        })
    }

    pub(crate) fn session_version(
        &self,
        session: AgentSessionId,
        settings: &hanafubuki_agent_config::AgentMemorySettings,
    ) -> MemoryVersion {
        *self
            .session_versions
            .lock()
            .entry(session)
            .or_insert_with(|| self.read_version(settings))
    }

    pub(crate) fn forget_session_version(&self, session: AgentSessionId) {
        self.session_versions.lock().remove(&session);
    }

    fn store_root(&self, version: MemoryVersion) -> std::path::PathBuf {
        match version {
            MemoryVersion::V1 => self.root.clone(),
            MemoryVersion::V2 => self.root.with_file_name("memory_v2"),
        }
    }

    pub(crate) fn repository_for(
        &self,
        version: MemoryVersion,
    ) -> Result<AgentMemoryRepository, String> {
        let mut stores = self.repositories.lock();
        if let Some(repository) = stores.get(&version) {
            return Ok(repository.clone());
        }
        let mut paths = hanafubuki_agent_memory::AgentMemoryPaths::under(self.store_root(version));
        paths.version = version;
        let repository = AgentMemoryRepository::open(paths).map_err(|e| e.to_string())?;
        for source in self
            .history
            .list_memory_source_states()
            .map_err(|e| e.to_string())?
        {
            repository
                .sync_source_state(
                    &source.session_id.to_string(),
                    source.contribution.mode,
                    source.contribution.revision,
                    source.source_revision.value(),
                )
                .map_err(|e| e.to_string())?;
        }
        stores.insert(version, repository.clone());
        Ok(repository)
    }

    pub fn sync_session_contribution(
        &self,
        session_id: AgentSessionId,
        state: hanafubuki_agent_kernel::AgentMemoryContributionState,
        source_revision: u64,
    ) -> Result<(), String> {
        let mut result = Ok(());
        for repo in self.repositories.lock().values() {
            if let Err(error) = repo.sync_source_state(
                &session_id.to_string(),
                state.mode,
                state.revision,
                source_revision,
            ) {
                result = Err(error.to_string());
            }
        }
        result
    }

    pub fn status(&self) -> Result<AgentMemoryStatus, String> {
        let settings = self.settings()?;
        let version = self.read_version(&settings);
        if !settings.enabled && matches!(self.store_root(version).try_exists(), Ok(false)) {
            return Ok(AgentMemoryStatus::default());
        }
        self.repository_for(version)?
            .status(settings.enabled)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn settings(&self) -> Result<hanafubuki_agent_config::AgentMemorySettings, String> {
        Ok(self.config.settings()?.memory)
    }

    pub fn enabled_for_use(&self) -> Result<bool, String> {
        let memory = self.config.settings()?.memory;
        Ok(memory.enabled && memory.use_memories)
    }

    pub fn enabled_for_generation(&self) -> Result<bool, String> {
        let memory = self.config.settings()?.memory;
        Ok(memory.enabled && memory.generate_memories)
    }

    pub fn append_ad_hoc_note(
        &self,
        request: hanafubuki_agent_memory::AppendAdHocMemoryNote,
    ) -> Result<hanafubuki_agent_memory::AdHocMemoryNote, String> {
        let note = self
            .repository()?
            .append_ad_hoc_note(request)
            .map_err(|error| error.to_string())?;
        self.signal_scan(None);
        Ok(note)
    }

    pub fn reset(&self, expected_generation: u64) -> Result<u64, String> {
        let selected = self.read_version(&self.settings()?);
        let generation = self
            .repository_for(selected)?
            .reset(expected_generation)
            .map_err(|error| error.to_string())?;
        for other in [MemoryVersion::V1, MemoryVersion::V2] {
            if other != selected
                && self
                    .store_root(other)
                    .try_exists()
                    .map_err(|e| e.to_string())?
            {
                let repo = self.repository_for(other)?;
                repo.generation()
                    .and_then(|current| repo.reset(current))
                    .map_err(|e| e.to_string())?;
            }
        }
        self.signal_scan(None);
        Ok(generation)
    }

    pub fn signal_scan(&self, current_session_id: Option<AgentSessionId>) {
        #[cfg(test)]
        self.scan_signals
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match self
            .work_sender
            .try_send(MemoryWork::Scan(current_session_id))
        {
            Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
            // The supervisor stops at shutdown, or when its worker panicked
            // (logged by its worker group); either way memory stops being
            // generated, which is worth one warning.
            Err(mpsc::TrySendError::Disconnected(_)) => {
                if !self
                    .supervisor_gone
                    .swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    log::warn!(
                        "Agent memory supervisor is not running (stopped by shutdown or ended by a panic); memory scans are not run until the application restarts"
                    );
                }
            }
        }
    }

    /// How many scans have been signalled, whether or not the queue took
    /// them.
    #[cfg(test)]
    pub(crate) fn test_scan_signals(&self) -> usize {
        self.scan_signals.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Queues a usage update for the memory sources a committed answer
    /// cited.
    pub fn record_citation_usage(
        &self,
        citations: &[AgentMemoryCitationSnapshot],
    ) -> Result<(), String> {
        for version in [MemoryVersion::V1, MemoryVersion::V2] {
            let source_session_ids = citations
                .iter()
                .filter(|citation| citation.version == version)
                .flat_map(|citation| {
                    citation
                        .source_session_ids
                        .iter()
                        .filter(|id| id.parse::<u64>().is_ok())
                        .cloned()
                })
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            for chunk in source_session_ids.chunks(hanafubuki_agent_memory::MAX_USAGE_SOURCES) {
                self.work_sender
                    .try_send(MemoryWork::RecordCitationUsage {
                        version,
                        source_session_ids: chunk.to_vec(),
                    })
                    .map_err(|error| format!("Agent memory usage queue unavailable: {error}"))?;
            }
        }
        Ok(())
    }

    pub fn revoke_session(&self, session_id: AgentSessionId) -> Result<(), String> {
        self.forget_session_version(session_id);
        let mut result = Ok(());
        for version in [MemoryVersion::V1, MemoryVersion::V2] {
            if self.store_root(version).exists() {
                if let Err(error) = self.repository_for(version).and_then(|repo| {
                    repo.revoke_source(&session_id.to_string())
                        .map_err(|e| e.to_string())
                }) {
                    result = Err(error);
                }
            }
        }
        self.signal_scan(None);
        result
    }
}
