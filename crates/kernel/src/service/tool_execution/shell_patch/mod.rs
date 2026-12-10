// Derived from OpenAI Codex e03a040551 (Apache-2.0), codex-rs/apply-patch/src/invocation.rs.
use super::*;
use std::sync::LazyLock;
use tree_sitter::{Node, Parser, Query, QueryCursor, StreamingIterator};
use tree_sitter_bash::LANGUAGE as BASH;
mod literal;
use literal::parse_literal_shell_word;

fn extract(windows: bool, src: &str) -> Result<Option<(String, Option<String>)>, &'static str> {
    static APPLY_PATCH_QUERY: LazyLock<Query> = LazyLock::new(|| {
        let language = BASH.into();
        Query::new(
            &language,
            r#"
            (program
              . (redirected_statement
                  body: [
                    (command name: (command_name (word)) @apply_name .) @apply
                    (list
                      . (command name: (command_name (word)) @cd_name .
                                 argument: (_) @cd_path .)
                      "&&"
                      . (command name: (command_name (word)) @apply_name) @apply .)
                  ]
                  redirect: (heredoc_redirect
                              . (heredoc_start)
                              . (heredoc_body) @heredoc
                              . (heredoc_end) .)
                  (#eq? @cd_name "cd")
                  (#any-of? @apply_name "apply_patch" "applypatch")) @statement
              .)
            "#,
        )
        .expect("valid bash query")
    });

    let lang = BASH.into();
    let mut parser = Parser::new();
    parser
        .set_language(&lang)
        .map_err(|_| "failed to load the shell grammar")?;
    let tree = parser
        .parse(src, None)
        .ok_or("failed to parse shell invocation")?;

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&APPLY_PATCH_QUERY, tree.root_node(), src.as_bytes());
    let Some(m) = matches.next() else {
        return quoted_patch(tree.root_node(), src);
    };

    if tree.root_node().has_error() {
        return Err("unsupported apply_patch invocation");
    }

    let mut heredoc = None;
    let mut cd_path = None;
    for capture in m.captures {
        let node = capture.node;
        let text = &src[node.byte_range()];
        match APPLY_PATCH_QUERY.capture_names()[capture.index as usize] {
            "heredoc" => heredoc = Some(text.trim_end_matches('\n')),
            "statement" if node.named_child_count() != 2 => {
                return Err("unsupported apply_patch invocation");
            }
            "cd_name" if node.prev_named_sibling().is_some() => {
                return Err("unsupported apply_patch invocation");
            }
            // Keep assignments like LANG=C, but a redirect can fail before the patch runs.
            "apply"
                if node.child_by_field_name("redirect").is_some()
                    || node.child_by_field_name("argument").is_some() =>
            {
                return Err("unsupported apply_patch invocation");
            }
            "cd_path" => {
                let dir = match node.kind() {
                    // Windows paths keep their backslashes, including the UNC prefix.
                    "word" if windows => text
                        .chars()
                        .all(|c| c.is_alphanumeric() || r"/\._-:@+".contains(c))
                        .then(|| text.to_owned()),
                    "string" if windows => text
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .filter(|s| !s.contains(['"', '$', '`', '%', '!', '*', '?', '[', ']']))
                        .map(str::to_owned),
                    // A concatenation can omit punctuation, e.g. the '$' in src$.
                    "word" | "string" | "raw_string" => parse_literal_shell_word(node, src),
                    _ => None,
                }
                // PathUri::join strips tabs and line breaks, which can select a different directory.
                .filter(|dir| {
                    !dir.is_empty() && !dir.starts_with('-') && !dir.contains(['\t', '\n', '\r'])
                })
                .ok_or("unsupported apply_patch invocation")?;
                cd_path = Some(dir);
            }
            _ => {}
        }
    }
    Ok(Some((
        heredoc.ok_or("missing patch body")?.to_owned(),
        cd_path,
    )))
}

fn quoted_patch(
    root: Node<'_>,
    src: &str,
) -> Result<Option<(String, Option<String>)>, &'static str> {
    let Some(cmd) = root
        .named_child(0)
        .filter(|node| root.named_child_count() == 1 && node.kind() == "command")
    else {
        return Ok(None);
    };
    let Some(name) = cmd.child_by_field_name("name") else {
        return Ok(None);
    };
    if !matches!(&src[name.byte_range()], "apply_patch" | "applypatch") {
        return Ok(None);
    }
    let arg = cmd
        .child_by_field_name("argument")
        .filter(|_| cmd.named_child_count() == 2 && !root.has_error())
        .and_then(|arg| parse_literal_shell_word(arg, src))
        .ok_or("pass one literal patch argument or a patch heredoc")?;
    Ok(Some((arg, None)))
}

pub(super) fn route(
    plan: &crate::AgentToolPlan,
    call: &mut ModelToolCall,
    disposition: CallDisposition,
) -> CallDisposition {
    let CallDisposition::Run(source) = &disposition else {
        return disposition;
    };
    if source.model_spec.name != "exec_command" || !registered_by(source, "execution") {
        return disposition;
    }
    let Some(cmd) = call.arguments.get("cmd").and_then(|v| v.as_str()) else {
        return disposition;
    };
    let reject = |reason: &str| CallDisposition::Reject {
        registration: Some(source.clone()),
        output: Box::new(AgentToolOutput::model_visible_error(
            json!({"error":reason}),
        )),
    };
    if cmd.trim_start().starts_with("*** Begin Patch") {
        return reject("invoke apply_patch explicitly to apply a patch");
    }
    if !(cmd.contains("apply_patch") || cmd.contains("applypatch")) {
        return disposition;
    }
    let windows = match call.arguments.get("shell").and_then(|s| s.as_str()) {
        None => cfg!(windows),
        Some("posix" | "bash" | "sh") => false,
        Some("cmd" | "pwsh" | "power_shell" | "powershell") => true,
        _ => return disposition,
    };
    let (patch, cd) = match extract(windows, cmd) {
        Ok(Some(p)) => p,
        Ok(None) => return disposition,
        Err(e) => return reject(e),
    };
    let Some(target) = plan
        .resolve(None, "apply_patch")
        .ok()
        .filter(|target| registered_by(target, "workspace-fs"))
    else {
        return reject("apply_patch is unavailable in this step");
    };
    let workdir = call.arguments.get("workdir");
    if workdir.is_some_and(|v| !v.is_string() && !v.is_null()) {
        return reject("invalid patch working directory");
    }
    call.arguments = json!({"patch":patch,"workdir":workdir,"cd":cd});
    CallDisposition::Run(target.clone())
}

fn registered_by(tool: &crate::AgentPlannedTool, owner: &str) -> bool {
    tool.handler
        .as_ref()
        .is_some_and(|h| !h.is_sourced() && h.owner() == owner)
}

#[cfg(test)]
mod tests;
