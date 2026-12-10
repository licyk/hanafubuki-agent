// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! A patch entry shows each file's first changed rows and expands to its full diff.

use hanafubuki_agent_contracts::AgentPatchPreview;

use super::{clipped, wrapped, Extent, View, PREVIEW_LINES};
use crate::diff_render::{
    current_diff_render_style_context, file_diff_lines, file_row, patch_diff_lines,
    patch_has_lines, patch_summary_rows, patch_title,
};
use crate::history_cell::ActivityDisclosure;

pub(super) fn view(preview: &AgentPatchPreview, failed: bool, extent: Extent) -> View {
    let mut view = View::title(
        patch_title(preview, failed),
        failed || preview.error.is_some(),
    );
    if patch_has_lines(preview) {
        view.hidden = Some(ActivityDisclosure::Generic);
        if extent.expanded {
            view.details = patch_diff_lines(preview, extent.columns);
        } else {
            if preview.error.is_some() {
                view.preview.extend(patch_summary_rows(preview));
            }
            let style = current_diff_render_style_context();
            for file in &preview.files {
                if preview.files.len() > 1 {
                    view.preview.push(clipped(file_row(file), extent.columns).0);
                }
                view.preview.extend(file_diff_lines(
                    file,
                    extent.columns,
                    style,
                    Some(PREVIEW_LINES),
                ));
            }
        }
        return view;
    }
    for row in patch_summary_rows(preview) {
        if extent.expanded {
            view.details.extend(wrapped(row, extent.columns, "  "));
        } else {
            let (row, cut) = clipped(row, extent.columns);
            view.preview.push(row);
            if cut {
                view.hidden = Some(ActivityDisclosure::Generic);
            }
        }
    }
    view
}
