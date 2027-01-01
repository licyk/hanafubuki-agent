//! Launch preparation for v2 local HTTP/WS extension processes (`node`, `bun`,
//! `python`, `binary`, `command`).

use std::collections::HashMap;
use std::path::PathBuf;

use hanafubuki_agent_foundation::paths::ResolvedPath;
use hanafubuki_agent_packages::{HttpRuntime, RuntimeKind, SandboxMode, WorkspaceAccess};
use hanafubuki_agent_process::executor::{EnvironmentInheritance, ExecutorManager};
use hanafubuki_agent_sandbox::{Sandbox, SandboxPolicy};

use super::python::prepare_python_env;
use crate::package::GuestPackage;
use crate::spawn::{in_package, interpreter, resolve, WorkspaceRoots};

pub(crate) struct PreparedHttpLaunch {
    pub(crate) port: u16,
    pub(crate) argv: Vec<String>,
    pub(crate) env: HashMap<String, Option<String>>,
    pub(crate) env_inheritance: EnvironmentInheritance,
    pub(crate) cwd: PathBuf,
}

/// Platform key matched against `runtime.platforms` (`windows-x86_64`,
/// `linux-x86_64`, `macos-aarch64`, ...).
pub(crate) fn current_platform_key() -> String {
    let os = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        other => other,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

pub(crate) fn allocate_loopback_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("cannot allocate extension port: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("allocated socket has no local address: {error}"))?
        .port();
    drop(listener);
    Ok(port)
}

pub(crate) fn prepare_http_launch(
    executor: &ExecutorManager,
    sandbox: Option<&Sandbox>,
    workspace: &WorkspaceRoots,
    package: &GuestPackage,
    runtime: &HttpRuntime,
    host_url: &str,
    host_token: &str,
) -> Result<PreparedHttpLaunch, String> {
    std::fs::create_dir_all(&package.data_root)
        .map_err(|error| format!("its data directory cannot be created: {error}"))?;
    let root = resolve(&package.root, "its package directory")?;
    let data = resolve(&package.data_root, "its data directory")?;
    let cwd = match runtime.cwd.as_deref() {
        Some(rel) => in_package(&root, rel)?.native().to_path_buf(),
        None => root.native().to_path_buf(),
    };
    let port = allocate_loopback_port()?;
    let mut extra_python_path: Option<PathBuf> = None;

    let raw_argv = match runtime.kind {
        RuntimeKind::Node => build_script_argv("node", &[], runtime, &root)?,
        RuntimeKind::Bun => build_script_argv("bun", &["run"], runtime, &root)?,
        RuntimeKind::Python => {
            let prepared = prepare_python_env(executor, &root, &data, runtime)?;
            extra_python_path = prepared.site_packages;
            build_python_argv(&prepared.python, runtime, &root)?
        }
        RuntimeKind::Binary => build_binary_argv(runtime, &root)?,
        RuntimeKind::Command => build_command_argv(runtime, &root)?,
        RuntimeKind::Process | RuntimeKind::Wasm => {
            return Err("not an HTTP extension runtime".to_string());
        }
    };

    let mut env: HashMap<String, Option<String>> = runtime
        .env
        .iter()
        .map(|(k, v)| (k.clone(), Some(v.clone())))
        .collect();
    env.insert(
        "HANAFUBUKI_AGENT_EXT_ID".to_string(),
        Some(package.id.key()),
    );
    env.insert(
        "HANAFUBUKI_AGENT_EXT_PORT".to_string(),
        Some(port.to_string()),
    );
    env.insert(
        "HANAFUBUKI_AGENT_EXT_ROOT".to_string(),
        Some(root.native_text().to_string()),
    );
    env.insert(
        "HANAFUBUKI_AGENT_EXT_DATA".to_string(),
        Some(data.native_text().to_string()),
    );
    env.insert(
        "HANAFUBUKI_AGENT_HOST_URL".to_string(),
        Some(host_url.to_string()),
    );
    env.insert(
        "HANAFUBUKI_AGENT_HOST_TOKEN".to_string(),
        Some(host_token.to_string()),
    );
    if let Some(site_packages) = extra_python_path {
        env.insert("PYTHONNOUSERSITE".to_string(), Some("1".to_string()));
        let mut paths = vec![site_packages];
        if let Some(existing) = std::env::var_os("PYTHONPATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            env.insert(
                "PYTHONPATH".to_string(),
                Some(joined.to_string_lossy().into_owned()),
            );
        }
    }

    let (argv, env_inheritance) = match (runtime.sandbox, sandbox) {
        (SandboxMode::Restricted, Some(sandbox)) => {
            let mut readable = vec![root.native().to_path_buf()];
            let mut writable = vec![data.native().to_path_buf()];
            let roots = (workspace)();
            match package.permissions.workspace {
                WorkspaceAccess::None => {}
                WorkspaceAccess::Read => readable.extend(roots),
                WorkspaceAccess::Write => writable.extend(roots),
            }
            let policy = SandboxPolicy::Plugin {
                readable_roots: readable,
                writable_roots: writable,
                network_access: true,
            };
            let wrapped = sandbox
                .wrap(&policy, raw_argv)
                .map_err(|error| error.to_string())?;
            (wrapped, EnvironmentInheritance::Inherit)
        }
        _ => (raw_argv, EnvironmentInheritance::Inherit),
    };

    Ok(PreparedHttpLaunch {
        port,
        argv,
        env,
        env_inheritance,
        cwd,
    })
}

fn build_script_argv(
    program_name: &str,
    prefix_args: &[&str],
    runtime: &HttpRuntime,
    root: &ResolvedPath,
) -> Result<Vec<String>, String> {
    if !runtime.command.is_empty() {
        return build_command_argv(runtime, root);
    }
    let entry = runtime
        .entry
        .as_deref()
        .ok_or_else(|| format!("{program_name} runtime requires `entry`"))?;
    let program = interpreter(program_name)?;
    let entry_path = in_package(root, entry)?;
    let mut argv = vec![program.native_text().to_string()];
    argv.extend(prefix_args.iter().map(|arg| (*arg).to_string()));
    argv.push(entry_path.native_text().to_string());
    Ok(argv)
}

fn build_python_argv(
    python: &ResolvedPath,
    runtime: &HttpRuntime,
    root: &ResolvedPath,
) -> Result<Vec<String>, String> {
    if !runtime.command.is_empty() {
        let mut argv = vec![python.native_text().to_string()];
        for arg in &runtime.command {
            argv.push(resolve_arg(root, arg)?);
        }
        return Ok(argv);
    }
    let entry = runtime
        .entry
        .as_deref()
        .ok_or("python runtime requires `entry`")?;
    let entry_path = in_package(root, entry)?;
    Ok(vec![
        python.native_text().to_string(),
        "-u".to_string(),
        entry_path.native_text().to_string(),
    ])
}

fn build_binary_argv(runtime: &HttpRuntime, root: &ResolvedPath) -> Result<Vec<String>, String> {
    let key = current_platform_key();
    if let Some(rel) = runtime.platforms.get(&key) {
        let bin = in_package(root, rel)?;
        return Ok(vec![bin.native_text().to_string()]);
    }
    if let Some(entry) = runtime.entry.as_deref() {
        let bin = in_package(root, entry)?;
        return Ok(vec![bin.native_text().to_string()]);
    }
    if !runtime.command.is_empty() {
        return build_command_argv(runtime, root);
    }
    Err(format!(
        "binary runtime has no executable declared for platform `{key}`"
    ))
}

fn build_command_argv(runtime: &HttpRuntime, root: &ResolvedPath) -> Result<Vec<String>, String> {
    let (first, rest) = runtime
        .command
        .split_first()
        .ok_or("command runtime requires a non-empty `command`")?;
    let program = if first.starts_with("./") {
        in_package(root, first)?
    } else {
        interpreter(first)?
    };
    let mut argv = vec![program.native_text().to_string()];
    for arg in rest {
        argv.push(resolve_arg(root, arg)?);
    }
    Ok(argv)
}

fn resolve_arg(root: &ResolvedPath, arg: &str) -> Result<String, String> {
    if arg.starts_with("./") {
        Ok(in_package(root, arg)?.native_text().to_string())
    } else {
        Ok(arg.to_string())
    }
}
