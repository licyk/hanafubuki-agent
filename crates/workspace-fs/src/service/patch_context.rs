use super::*;
use std::collections::BTreeMap;
use std::path::PathBuf;

impl WorkspaceFsService {
    /// Bind additional host-owned filesystem policies. The session owns the default local environment.
    pub fn with_patch_environments(
        mut self,
        mut environments: BTreeMap<String, WorkspaceFsPolicy>,
    ) -> Result<Self, WorkspaceFsError> {
        for (id, policy) in &mut environments {
            if id.trim().is_empty() || id.trim() != id || id.contains(['\r', '\n']) || id == "local"
            {
                return Err(WorkspaceFsError::InvalidRequest(format!(
                    "invalid additional patch environment {id:?}"
                )));
            }
            policy.patch_environment = id.clone();
        }
        self.patch_environments = Arc::new(environments);
        Ok(self)
    }

    pub fn patch_environment_hint(&self) -> Option<String> {
        (!self.patch_environments.is_empty()).then(||format!(" Include *** Environment ID: <id> after the begin marker. Available environments: {}.",std::iter::once("local").chain(self.patch_environments.keys().map(String::as_str)).collect::<Vec<_>>().join(", ")))
    }

    pub(super) fn bound_request(
        &self,
        request: &WorkspaceFsRequest,
    ) -> Result<Self, WorkspaceFsError> {
        match request {
            WorkspaceFsRequest::ApplyPatch(p) => self.select_patch_environment(&p.patch),
            _ => Ok(self.clone()),
        }
    }

    pub fn select_patch_environment(&self, patch: &str) -> Result<Self, WorkspaceFsError> {
        let mut bound = self.clone();
        if self.patch_environments.is_empty() {
            return Ok(bound);
        }
        let environment = crate::patch::parse_patch(patch)?
            .environment
            .ok_or_else(|| {
                WorkspaceFsError::InvalidRequest("select a patch Environment ID".into())
            })?;
        if environment != "local" {
            let policy = self.patch_environments.get(&environment).ok_or_else(|| {
                WorkspaceFsError::InvalidRequest(format!("unknown patch environment {environment}"))
            })?;
            bound.policy = Arc::new(RwLock::new(Arc::new(policy.clone())));
        }
        bound.patch_environments = Default::default();
        Ok(bound)
    }

    pub fn workspace_roots(&self) -> Vec<PathBuf> {
        self.policy().roots().map(PathBuf::from).collect()
    }

    pub fn with_patch_workdir(mut self, dir: &str) -> Result<Self, WorkspaceFsError> {
        let mut policy = (*self.policy()).clone();
        policy.set_request_base(dir)?;
        self.policy = Arc::new(RwLock::new(Arc::new(policy)));
        Ok(self)
    }

    pub fn with_patch_writable_roots(mut self, roots: Option<Vec<PathBuf>>) -> Self {
        self.patch_writable_roots = roots.map(|roots| {
            roots
                .into_iter()
                .filter_map(|p| ResolvedPath::resolve(p).ok())
                .collect()
        });
        self
    }
}
