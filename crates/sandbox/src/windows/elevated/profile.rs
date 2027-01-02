//! Bound persistent grants before changing the first DACL.
use hanafubuki_agent_foundation::paths::ResolvedPath;

pub(super) fn check_root(profile: &ResolvedPath, path: &ResolvedPath) -> Result<(), String> {
    let refused = || {
        let path = path.native_text();
        format!("refusing a sandbox grant on {path}: select a project outside private user data")
    };
    if path.native().parent().is_none() || profile.starts_with(path) {
        return Err(refused());
    }
    if path.starts_with(profile) {
        for name in [
            ".ssh",
            ".tsh",
            ".brev",
            ".gnupg",
            ".aws",
            ".azure",
            ".kube",
            ".docker",
            ".config",
            ".npm",
            ".pki",
            ".terraform.d",
            ".codex",
            ".claude",
            ".hanafubuki-agent",
        ] {
            let private =
                ResolvedPath::resolve_child(profile, name.as_ref()).map_err(|e| e.to_string())?;
            if path.starts_with(&private) {
                return Err(refused());
            }
        }
        let app_data =
            ResolvedPath::resolve_child(profile, "AppData".as_ref()).map_err(|e| e.to_string())?;
        if path.starts_with(&app_data) {
            let local = ResolvedPath::resolve_child(&app_data, "Local".as_ref())
                .map_err(|e| e.to_string())?;
            let temp =
                ResolvedPath::resolve_child(&local, "Temp".as_ref()).map_err(|e| e.to_string())?;
            if !path.starts_with(&temp) {
                return Err(refused());
            }
        }
    }
    Ok(())
}

pub(crate) fn profile_grants(repair: bool) -> Result<crate::WindowsGrantReport, String> {
    use super::{security, setup};
    let install = setup::load(setup::directory()?)?;
    let credentials = install.credentials;
    if repair {
        credentials.online.verify()?;
        credentials.offline.verify()?;
    }
    let accounts = [
        security::account_sid(&credentials.online.name)?,
        security::account_sid(&credentials.offline.name)?,
    ];
    let group = security::account_sid(&credentials.group())?;
    inspect(&security::profile()?, &accounts, &group, repair)
}

fn inspect(
    profile: &ResolvedPath,
    accounts: &[super::super::token::LocalSid],
    group: &super::super::token::LocalSid,
    repair: bool,
) -> Result<crate::WindowsGrantReport, String> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let mut report = crate::WindowsGrantReport::default();
    let entries = std::fs::read_dir(profile.system()).map_err(|e| e.to_string())?;
    let visit = |path: &ResolvedPath, report: &mut crate::WindowsGrantReport| {
        let name = path.native_text();
        match super::super::acl::profile_grants(path.system(), accounts, group, repair) {
            Ok((matched, review)) => {
                if matched {
                    report.matched.push(name.to_owned());
                }
                if review {
                    report.review.push(name.to_owned());
                }
            }
            Err(error) => report.errors.push(format!("{name}: {error}")),
        }
    };
    visit(profile, &mut report);
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                report.errors.push(error.to_string());
                continue;
            }
        };
        let path = match ResolvedPath::resolve_child(profile, &entry.file_name()) {
            Ok(path) => path,
            Err(error) => {
                report.errors.push(error.to_string());
                continue;
            }
        };
        match entry.metadata() {
            Ok(meta) if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
                report.review.push(path.native_text().to_owned());
            }
            Ok(_) => visit(&path, &mut report),
            Err(error) => report
                .errors
                .push(format!("{}: {error}", path.native_text())),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests;
