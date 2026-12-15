// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The modal that asks the person to approve what the turn is about to do.
//! Codex builds one per kind of request (a command, a patch, an MCP
//! elicitation); the Agent's requests share one shape, an action with a kind,
//! a risk and a summary, so the kind picks the question and the summary is
//! what is shown.

use std::{cell::RefCell, rc::Rc};

use hanafubuki_agent_approval::{
    ApprovalActionKind, ApprovalRequest, ApprovalRequestId, ApprovalUserDecision,
};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Wrap;

use crate::app_event::{AppEvent, AppEventSender, Op};
use crate::bottom_pane::list_selection_view::ListSelectionView;
use crate::bottom_pane::list_selection_view::SelectionItem;
use crate::bottom_pane::list_selection_view::SelectionViewParams;
use crate::bottom_pane::BottomPaneView;
use crate::bottom_pane::CancellationEvent;
use crate::history_cell;
use crate::key_hint;
use crate::key_hint::KeyBinding;
use crate::render::renderable::ColumnRenderable;
use crate::render::renderable::Renderable;
use crate::text_formatting::strip_terminal_controls;

/// Modal overlay asking the user to approve or deny one or more requests.
pub(crate) struct ApprovalOverlay {
    current_request: Option<ApprovalRequest>,
    queue: Vec<ApprovalRequest>,
    app_event_tx: AppEventSender,
    list: ListSelectionView,
    patch_rows: Vec<Line<'static>>,
    patch_offset: usize,
    thread_preview: Option<Rc<ThreadPreview>>,
    options: Vec<ApprovalOption>,
    current_complete: bool,
    done: bool,
}

impl ApprovalOverlay {
    pub fn new(request: ApprovalRequest, app_event_tx: AppEventSender) -> Self {
        let mut view = Self {
            current_request: None,
            queue: Vec::new(),
            app_event_tx: app_event_tx.clone(),
            list: ListSelectionView::new(Default::default(), app_event_tx),
            patch_rows: Vec::new(),
            patch_offset: 0,
            thread_preview: None,
            options: Vec::new(),
            current_complete: false,
            done: false,
        };
        view.set_current(request);
        view
    }

    pub fn enqueue_request(&mut self, req: ApprovalRequest) {
        self.queue.push(req);
    }

    fn set_current(&mut self, request: ApprovalRequest) {
        self.current_complete = false;
        self.patch_offset = 0;
        self.patch_rows = request
            .action
            .patch_preview
            .as_ref()
            .map(proposed_rows)
            .unwrap_or_default();
        self.thread_preview =
            (request.action.kind == ApprovalActionKind::ThreadOperation).then(|| {
                Rc::new(ThreadPreview {
                    summary: strip_terminal_controls(&request.action.summary),
                    page: Default::default(),
                })
            });
        let (options, params) =
            Self::build_options(&request, &self.patch_rows, self.thread_preview.clone());
        self.options = options;
        self.list = ListSelectionView::new(params, self.app_event_tx.clone());
        self.current_request = Some(request);
    }

    fn build_options(
        request: &ApprovalRequest,
        rows: &[Line<'static>],
        preview: Option<Rc<ThreadPreview>>,
    ) -> (Vec<ApprovalOption>, SelectionViewParams) {
        let options = approval_options(
            request.offers_allow_for_session,
            request.action.sandbox_escalation.is_some(),
        );
        let header = approval_header(request, rows, 0, preview);
        let items = options
            .iter()
            .map(|opt| SelectionItem {
                name: opt.label.to_string(),
                display_shortcut: opt
                    .display_shortcut
                    .or_else(|| opt.additional_shortcuts.first().copied()),
                dismiss_on_select: false,
                ..Default::default()
            })
            .collect();

        let params = SelectionViewParams {
            footer_hint: Some("enter confirm · esc cancel".into()),
            items,
            header,
            ..Default::default()
        };

        (options, params)
    }

    fn apply_selection(&mut self, actual_idx: usize) {
        if self.current_complete {
            return;
        }
        let Some(decision) = self.options.get(actual_idx).map(|option| option.decision) else {
            return;
        };
        self.send_decision(decision);
        self.current_complete = true;
        self.advance_queue();
    }

    fn send_decision(&self, decision: ApprovalUserDecision) {
        let Some(request) = self.current_request.as_ref() else {
            return;
        };
        let approved = !matches!(decision, ApprovalUserDecision::Deny);
        let cell = history_cell::new_approval_decision_cell(
            &strip_terminal_controls(&request.action.summary),
            Some(approved),
        );
        self.app_event_tx.send(AppEvent::TurnNote(cell));
        self.app_event_tx.send(AppEvent::Op(Op::Approval {
            request_id: request.request_id,
            decision,
        }));
    }

    /// The next request in the order they were asked.
    fn advance_queue(&mut self) {
        if self.queue.is_empty() {
            self.done = true;
        } else {
            let next = self.queue.remove(0);
            self.set_current(next);
        }
    }

    fn try_handle_shortcut(&mut self, key_event: &KeyEvent) -> bool {
        if let Some(idx) = self
            .options
            .iter()
            .position(|opt| opt.shortcuts().any(|s| s.is_press(*key_event)))
        {
            self.apply_selection(idx);
            true
        } else {
            false
        }
    }
}

impl BottomPaneView for ApprovalOverlay {
    fn captures_keys(&self) -> bool {
        true
    }
    fn hover_targets(&self, out: &mut Vec<ratatui::layout::Rect>) {
        self.list.hover_targets(out);
    }

    fn pointer_key(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<ratatui::crossterm::event::KeyCode> {
        self.list.pointer_key(mouse)
    }

    fn handle_key_event(&mut self, key_event: KeyEvent) {
        use ratatui::crossterm::event::KeyEventKind;
        if key_event.kind == KeyEventKind::Release
            || key_event.kind == KeyEventKind::Repeat
                && !matches!(
                    key_event.code,
                    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                )
        {
            return;
        }
        if crate::keymap::matches(crate::keymap::Action::ToggleThinking, &key_event) {
            self.app_event_tx.send(AppEvent::Command(
                crate::app_event::AppCommand::ToggleThinking,
            ));
            return;
        }
        if self
            .thread_preview
            .as_ref()
            .is_some_and(|preview| preview.page_key(key_event.code))
        {
            return;
        }
        if self.patch_rows.len() > PATCH_PAGE
            && matches!(key_event.code, KeyCode::PageUp | KeyCode::PageDown)
        {
            let last = (self.patch_rows.len() - 1) / PATCH_PAGE * PATCH_PAGE;
            self.patch_offset = match key_event.code {
                KeyCode::PageUp => self.patch_offset.saturating_sub(PATCH_PAGE),
                _ => last.min(self.patch_offset + PATCH_PAGE),
            };
            if let Some(request) = &self.current_request {
                self.list.set_header(approval_header(
                    request,
                    &self.patch_rows,
                    self.patch_offset,
                    None,
                ));
            }
            return;
        }
        if self.try_handle_shortcut(&key_event) {
            return;
        }
        self.list.handle_key_event(key_event);
        if let Some(idx) = self.list.take_last_selected_index() {
            self.apply_selection(idx);
        }
    }

    /// Denies the current request and every queued one: the turn should not
    /// go on waiting for answers nobody will give.
    fn on_ctrl_c(&mut self) -> CancellationEvent {
        if self.done {
            return CancellationEvent::Handled;
        }
        if !self.current_complete {
            self.send_decision(ApprovalUserDecision::Deny);
        }
        for request in std::mem::take(&mut self.queue) {
            self.set_current(request);
            self.send_decision(ApprovalUserDecision::Deny);
        }
        self.done = true;
        CancellationEvent::Handled
    }

    fn is_complete(&self) -> bool {
        self.done
    }

    fn try_consume_approval_request(
        &mut self,
        request: ApprovalRequest,
    ) -> Option<ApprovalRequest> {
        self.enqueue_request(request);
        None
    }

    fn dismiss_approval(&mut self, request_id: ApprovalRequestId) {
        self.queue
            .retain(|request| request.request_id != request_id);
        let is_current = self
            .current_request
            .as_ref()
            .is_some_and(|request| request.request_id == request_id);
        if is_current && !self.current_complete {
            self.current_complete = true;
            self.advance_queue();
        }
    }
}

impl Renderable for ApprovalOverlay {
    fn desired_height(&self, width: u16) -> u16 {
        self.list.desired_height(width)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.list.render(area, buf);
    }

    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        self.list.cursor_pos(area)
    }
}

const PATCH_PAGE: usize = 3;

fn proposed_rows(preview: &hanafubuki_agent_contracts::AgentPatchPreview) -> Vec<Line<'static>> {
    use hanafubuki_agent_contracts::AgentPatchLineKind;
    let mut rows = Vec::new();
    for file in &preview.files {
        rows.push(crate::diff_render::file_row(file));
        for line in &file.lines {
            let value = strip_terminal_controls(&line.text);
            rows.push(Line::from(match line.kind {
                AgentPatchLineKind::Added => format!("+{value}").green(),
                AgentPatchLineKind::Removed => format!("-{value}").red(),
                AgentPatchLineKind::Context => format!(" {value}").into(),
                AgentPatchLineKind::Hunk => format!("@@ {value}").dim(),
                AgentPatchLineKind::Marker => value.dim(),
            }));
        }
        if file.omitted_lines > 0 {
            rows.push(Line::from(format!("… {} more lines", file.omitted_lines)).dim());
        }
    }
    rows
}

const THREAD_PAGE: usize = 6;

// The destination and task body may span many lines. Page the actual
// wrapped text, leaving room for the decision even in a narrow terminal.
struct ThreadPreview {
    summary: String,
    page: RefCell<ThreadPage>,
}

#[derive(Default)]
struct ThreadPage {
    width: u16,
    offset: usize,
    rows: Vec<Line<'static>>,
}

impl ThreadPreview {
    fn page_key(&self, key: KeyCode) -> bool {
        let mut page = self.page.borrow_mut();
        if page.rows.len() <= THREAD_PAGE {
            return false;
        }
        let last = (page.rows.len() - 1) / THREAD_PAGE * THREAD_PAGE;
        page.offset = match key {
            KeyCode::PageUp => page.offset.saturating_sub(THREAD_PAGE),
            KeyCode::PageDown => last.min(page.offset + THREAD_PAGE),
            _ => return false,
        };
        true
    }

    fn layout(&self, width: u16) -> std::cell::Ref<'_, ThreadPage> {
        let width = width.max(1);
        let mut page = self.page.borrow_mut();
        if page.width != width {
            page.width = width;
            page.offset = 0;
            page.rows = crate::wrapping::word_wrap_lines(
                self.summary.split('\n').map(Line::from),
                usize::from(width),
            );
        }
        drop(page);
        self.page.borrow()
    }
}

impl Renderable for Rc<ThreadPreview> {
    fn desired_height(&self, width: u16) -> u16 {
        let len = self.layout(width).rows.len();
        len.min(THREAD_PAGE) as u16 + u16::from(len > THREAD_PAGE)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let page = self.layout(area.width);
        let end = (page.offset + THREAD_PAGE).min(page.rows.len());
        let mut lines = page.rows[page.offset..end].to_vec();
        if page.rows.len() > THREAD_PAGE {
            lines.push(
                Line::from(format!(
                    "PgUp/PgDn · {}–{} of {}",
                    page.offset + 1,
                    end,
                    page.rows.len()
                ))
                .dim(),
            );
        }
        Paragraph::new(lines).render(area, buf);
    }
}

fn approval_header(
    request: &ApprovalRequest,
    rows: &[Line<'static>],
    offset: usize,
    preview: Option<Rc<ThreadPreview>>,
) -> Box<dyn Renderable> {
    let risk = format!("{:?}", request.action.risk).to_lowercase();
    let mut children: Vec<Box<dyn Renderable>> = vec![
        Box::new(Line::from(question(request.action.kind).bold())),
        Box::new(Line::from("")),
        match preview {
            Some(page) => Box::new(page),
            None => Box::new(
                Paragraph::new(Line::from(strip_terminal_controls(&request.action.summary)))
                    .wrap(Wrap { trim: false }),
            ),
        },
        Box::new(Line::from(vec!["Risk: ".dim(), risk.into()])),
    ];
    if !rows.is_empty() {
        children.push(Box::new(Paragraph::new(
            rows.iter()
                .skip(offset)
                .take(PATCH_PAGE)
                .cloned()
                .collect::<Vec<_>>(),
        )));
    }
    if rows.len() > PATCH_PAGE {
        children.push(Box::new(
            Line::from(format!(
                "PgUp/PgDn · diff {}–{} of {}",
                offset + 1,
                (offset + PATCH_PAGE).min(rows.len()),
                rows.len()
            ))
            .dim(),
        ));
    }
    Box::new(ColumnRenderable::with(children))
}

/// What the modal asks for an action of `kind`.
fn question(kind: ApprovalActionKind) -> &'static str {
    match kind {
        ApprovalActionKind::CommandExecution
        | ApprovalActionKind::ShellExecution
        | ApprovalActionKind::CodeExecution
        | ApprovalActionKind::InteractiveExecution => {
            "Would you like to run the following command?"
        }
        ApprovalActionKind::FileWrite
        | ApprovalActionKind::FilePatch
        | ApprovalActionKind::FileMove
        | ApprovalActionKind::FileDelete => "Would you like to make the following edits?",
        ApprovalActionKind::FileRead => "Would you like to allow reading the following?",
        ApprovalActionKind::McpToolCall | ApprovalActionKind::PluginToolCall => {
            "Would you like to allow this tool call?"
        }
        ApprovalActionKind::SkillManagement => "Would you like to allow this Skill change?",
        ApprovalActionKind::ThreadOperation => "Would you like to allow this thread operation?",
        ApprovalActionKind::DomainMutation => "Would you like to allow this action?",
    }
}

#[derive(Clone)]
struct ApprovalOption {
    label: &'static str,
    decision: ApprovalUserDecision,
    display_shortcut: Option<KeyBinding>,
    additional_shortcuts: Vec<KeyBinding>,
}

impl ApprovalOption {
    fn shortcuts(&self) -> impl Iterator<Item = KeyBinding> + '_ {
        self.display_shortcut
            .into_iter()
            .chain(self.additional_shortcuts.iter().copied())
    }
}

/// An escalated command's session allowance covers that command only
/// (outside the sandbox), not the tool.
fn approval_options(offers_allow_for_session: bool, escalated: bool) -> Vec<ApprovalOption> {
    let mut options = vec![ApprovalOption {
        label: "Yes, proceed",
        decision: ApprovalUserDecision::AllowOnce,
        display_shortcut: None,
        additional_shortcuts: vec![key_hint::plain(KeyCode::Char('y'))],
    }];
    if offers_allow_for_session {
        options.push(ApprovalOption {
            label: if escalated {
                "Yes, and don't ask again for this command this session"
            } else {
                "Yes, and don't ask again this session"
            },
            decision: ApprovalUserDecision::AllowForSession,
            display_shortcut: None,
            additional_shortcuts: vec![key_hint::plain(KeyCode::Char('a'))],
        });
    }
    options.push(ApprovalOption {
        label: "No",
        decision: ApprovalUserDecision::Deny,
        display_shortcut: Some(key_hint::plain(KeyCode::Esc)),
        additional_shortcuts: vec![key_hint::plain(KeyCode::Char('n'))],
    });
    options
}

#[cfg(test)]
mod tests;
