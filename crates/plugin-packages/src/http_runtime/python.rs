//! Python runtime resolution and private `PYTHONUSERBASE` dependency isolation
//! (Decision 2 = Plan A: never creates a venv; installs `requirements` into
//! `<data_root>/python-packages/cp<major><minor>.user/` with `.requirements.sha256`
//! caching, and supports local dev `runtime.python` interpreter override).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use std::time::Duration;

use hanafubuki_agent_foundation::paths::ResolvedPath;
use hanafubuki_agent_packages::HttpRuntime;
use hanafubuki_agent_process::executor::manager::run_and_wait;
use hanafubuki_agent_process::executor::{
    EnvironmentInheritance, ExecutorIoMode, ExecutorManager, ExecutorStartRequest,
};
use sha2::{Digest, Sha256};

use crate::spawn::{in_package, interpreter, resolve};

static NEXT_PIP_RUN: AtomicU64 = AtomicU64::new(1);

pub(crate) struct PreparedPythonEnv {
    pub(crate) python: ResolvedPath,
    pub(crate) site_packages: Option<PathBuf>,
}

/// Resolves the Python interpreter for `runtime`: explicit `runtime.python`
/// override (relative `./...` inside the package, absolute path, or `PATH`
/// name), else `python3` / `python` on `PATH`.
pub(crate) fn resolve_python(
    runtime: &HttpRuntime,
    package_root: &ResolvedPath,
) -> Result<ResolvedPath, String> {
    if let Some(configured) = runtime.python.as_deref() {
        return if configured.starts_with("./") {
            in_package(package_root, configured)
        } else {
            interpreter(configured)
        };
    }
    let candidates: &[&str] = if cfg!(windows) {
        &["python", "python3"]
    } else {
        &["python3", "python"]
    };
    for candidate in candidates {
        if let Ok(found) = interpreter(candidate) {
            return Ok(found);
        }
    }
    Err("no Python interpreter (`python3` / `python`) was found on PATH".to_string())
}

/// Ensures `runtime.requirements` (when declared) is installed into the
/// extension's private `PYTHONUSERBASE` directory and returns the user
/// site-packages path to prepend to `PYTHONPATH`.
pub(crate) fn prepare_python_env(
    executor: &ExecutorManager,
    package_root: &ResolvedPath,
    data_root: &ResolvedPath,
    runtime: &HttpRuntime,
) -> Result<PreparedPythonEnv, String> {
    let python = resolve_python(runtime, package_root)?;
    let Some(requirements_rel) = runtime.requirements.as_deref() else {
        return Ok(PreparedPythonEnv {
            python,
            site_packages: None,
        });
    };
    let requirements_path = in_package(package_root, requirements_rel)?;
    let requirements_bytes = std::fs::read(requirements_path.system())
        .map_err(|error| format!("cannot read requirements file `{requirements_rel}`: {error}"))?;
    let version_tag = query_python_tag(executor, &python)?;
    let userbase = data_root
        .native()
        .join("python-packages")
        .join(format!("{version_tag}.user"));
    std::fs::create_dir_all(&userbase)
        .map_err(|error| format!("cannot create python userbase directory: {error}"))?;
    let userbase_resolved = resolve(&userbase, "python userbase directory")?;

    let mut hasher = Sha256::new();
    hasher.update(&requirements_bytes);
    hasher.update(b"\0");
    hasher.update(version_tag.as_bytes());
    hasher.update(b"\0");
    hasher.update(python.native_text().as_bytes());
    let expected_digest = hex::encode(hasher.finalize());
    let stamp_path = userbase_resolved.system().join(".requirements.sha256");

    let up_to_date = std::fs::read_to_string(&stamp_path)
        .ok()
        .is_some_and(|stored| stored.trim() == expected_digest);
    if !up_to_date {
        install_requirements(executor, &python, &requirements_path, &userbase_resolved)?;
        std::fs::write(&stamp_path, format!("{expected_digest}\n"))
            .map_err(|error| format!("cannot write requirements digest stamp: {error}"))?;
    }
    let site_packages = query_user_site(executor, &python, &userbase_resolved)?;
    Ok(PreparedPythonEnv {
        python,
        site_packages: Some(site_packages),
    })
}

fn query_python_tag(executor: &ExecutorManager, python: &ResolvedPath) -> Result<String, String> {
    let output = run_short_command(
        executor,
        vec![
            python.native_text().to_string(),
            "-c".to_string(),
            "import sys; print(f'cp{sys.version_info[0]}{sys.version_info[1]}')".to_string(),
        ],
        HashMap::new(),
        None,
        30_000,
    )?;
    let tag = output.trim().to_string();
    if !tag.starts_with("cp") || tag.len() < 4 {
        return Err(format!("unexpected Python version tag: `{tag}`"));
    }
    Ok(tag)
}

fn query_user_site(
    executor: &ExecutorManager,
    python: &ResolvedPath,
    userbase: &ResolvedPath,
) -> Result<PathBuf, String> {
    let mut env = HashMap::new();
    env.insert(
        "PYTHONUSERBASE".to_string(),
        Some(userbase.native_text().to_string()),
    );
    let output = run_short_command(
        executor,
        vec![
            python.native_text().to_string(),
            "-c".to_string(),
            "import site; print(site.getusersitepackages())".to_string(),
        ],
        env,
        None,
        30_000,
    )?;
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Err("Python returned an empty user site-packages path".to_string());
    }
    Ok(PathBuf::from(trimmed))
}

fn install_requirements(
    executor: &ExecutorManager,
    python: &ResolvedPath,
    requirements: &ResolvedPath,
    userbase: &ResolvedPath,
) -> Result<(), String> {
    let mut env = HashMap::new();
    env.insert(
        "PYTHONUSERBASE".to_string(),
        Some(userbase.native_text().to_string()),
    );
    env.insert("PYTHONNOUSERSITE".to_string(), Some("1".to_string()));
    env.insert(
        "PIP_DISABLE_PIP_VERSION_CHECK".to_string(),
        Some("1".to_string()),
    );
    run_short_command(
        executor,
        vec![
            python.native_text().to_string(),
            "-m".to_string(),
            "pip".to_string(),
            "install".to_string(),
            "--user".to_string(),
            "--no-warn-script-location".to_string(),
            "-r".to_string(),
            requirements.native_text().to_string(),
        ],
        env,
        requirements.native().parent(),
        600_000,
    )?;
    Ok(())
}

fn run_short_command(
    executor: &ExecutorManager,
    command: Vec<String>,
    env: HashMap<String, Option<String>>,
    cwd: Option<&Path>,
    timeout_ms: u64,
) -> Result<String, String> {
    let executor_id = format!(
        "plugin-python-setup-{}",
        NEXT_PIP_RUN.fetch_add(1, Ordering::Relaxed)
    );
    let request = ExecutorStartRequest {
        executor_id: Some(executor_id),
        command,
        cwd: cwd.map(Path::to_path_buf),
        environment_inheritance: EnvironmentInheritance::Inherit,
        env,
        io_mode: ExecutorIoMode::Pipe,
        stream_stdin: false,
        stream_output: false,
        cols: None,
        rows: None,
        timeout_ms: Some(timeout_ms),
        output_bytes_cap: Some(256 * 1024),
    };
    let result = run_and_wait(executor, request, Duration::from_millis(timeout_ms))
        .map_err(|error| format!("python setup command failed: {error}"))?;
    if result.exit_code != Some(0) {
        return Err(format!(
            "python setup command exited with {:?}: {}",
            result.exit_code,
            result.output.trim()
        ));
    }
    Ok(result.output)
}
