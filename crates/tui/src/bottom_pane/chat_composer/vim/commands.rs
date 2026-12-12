// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::insert::Change;
use super::{ChatComposer, Command, Find, Mode, Motion, Operator, Pending, Scope, Target};
use crate::keymap::Action;

impl ChatComposer {
    pub(super) fn vim_action(&mut self, action: Action, op: Option<Operator>) {
        use Action::*;
        if let Some(motion) = motion(action) {
            if op.is_none()
                && self.vim.counts.digits == 0
                && matches!(motion, Motion::Up | Motion::Down)
                && self.textarea.selected().is_none()
                && self.navigate_direction(motion == Motion::Up)
            {
                return;
            }
            self.run_vim(Command::Apply(op, Target::Motion(motion)));
            return;
        }
        let target = match action {
            VimJumpTop | VimOperatorMotionJumpTop => Target::Jump(false),
            VimJumpBottom | VimOperatorMotionJumpBottom => Target::Jump(true),
            VimFindForward
            | VimFindBackward
            | VimTillForward
            | VimTillBackward
            | VimOperatorMotionFindForward
            | VimOperatorMotionFindBackward
            | VimOperatorMotionTillForward
            | VimOperatorMotionTillBackward => {
                let find = match action {
                    VimFindForward | VimOperatorMotionFindForward => Find::Forward,
                    VimFindBackward | VimOperatorMotionFindBackward => Find::Backward,
                    VimTillForward | VimOperatorMotionTillForward => Find::TillForward,
                    _ => Find::TillBackward,
                };
                self.vim.pending = Some(Pending::Find(find, op));
                return;
            }
            VimOperatorDeleteLine if op == Some(Operator::Delete) => Target::Line,
            VimOperatorYankLine if op == Some(Operator::Yank) => Target::Line,
            VimStartChangeOperator if op == Some(Operator::Change) => Target::Line,
            VimOperatorSelectInnerTextObject | VimOperatorSelectAroundTextObject => {
                let scope = if action == VimOperatorSelectInnerTextObject {
                    Scope::Inner
                } else {
                    Scope::Around
                };
                self.vim.pending = op.map(|operator| Pending::Object(operator, scope));
                return;
            }
            _ => {
                if op.is_none() {
                    self.normal_action(action);
                }
                return;
            }
        };
        self.run_vim(Command::Apply(op, target));
    }

    fn normal_action(&mut self, action: Action) {
        use Action::*;
        let apply = |op, target| Command::Apply(Some(op), target);
        let command = match action {
            VimEnterInsert | VimAppendAfterCursor | VimInsertLineStart | VimAppendLineEnd
            | VimOpenLineBelow | VimOpenLineAbove | VimEnterReplaceMode => Command::Insert(action),
            VimDeleteChar => apply(Operator::Delete, Target::Character),
            VimDeleteCharBackward => apply(Operator::Delete, Target::Backward),
            VimChangeToLineEnd => apply(Operator::Change, Target::Motion(Motion::LineEnd)),
            VimDeleteToLineEnd => apply(Operator::Delete, Target::Motion(Motion::LineEnd)),
            VimYankLine => apply(Operator::Yank, Target::Line),
            VimSubstituteLine => apply(Operator::Change, Target::Line),
            VimSubstituteChar => apply(Operator::Change, Target::Character),
            VimPasteBefore | VimPasteAfter => Command::Put(action == VimPasteBefore),
            VimStartDeleteOperator | VimStartChangeOperator | VimStartYankOperator => {
                self.vim.pending = Some(Pending::Operator(match action {
                    VimStartDeleteOperator => Operator::Delete,
                    VimStartChangeOperator => Operator::Change,
                    _ => Operator::Yank,
                }));
                self.vim.counts.operator = std::mem::take(&mut self.vim.counts.digits);
                return;
            }
            VimReplaceChar => {
                self.vim.pending = Some(Pending::Replace);
                return;
            }
            VimRepeatLastChange => return self.repeat_vim(),
            VimUndo | VimRedo => {
                let count = self.vim.counts.take();
                for _ in 0..count {
                    self.step_edit(action == VimRedo);
                }
                return;
            }
            _ => return,
        };
        self.run_vim(command);
    }

    pub(super) fn run_vim(&mut self, command: Command) {
        let count = self.vim.counts.take();
        self.history.cancel_pending_navigation();
        if matches!(command, Command::Apply(None | Some(Operator::Yank), _)) {
            self.apply_vim(&command, count);
            return;
        }
        self.edits.separate();
        self.direct_edit(|c| {
            if c.apply_vim(&command, count) {
                let change = Change::new(command, count);
                if c.vim.normal() {
                    c.vim.last = Some(change);
                } else {
                    c.vim.insert.change = Some(change);
                }
            }
        });
    }

    pub(super) fn apply_vim(&mut self, command: &Command, count: usize) -> bool {
        self.textarea.clear_selection();
        match command {
            Command::Apply(op, target) => self.apply_target(*op, target, count),
            Command::Put(before) => self.vim_put(*before, count),
            Command::Replace(ch) => {
                let at = self.textarea.cursor();
                if at == self.textarea.end_of_current_line()
                    || !self.textarea.is_vim_command_target(at)
                {
                    return false;
                }
                let end = self.textarea.next_atomic_boundary(at);
                self.textarea.replace_range(at..end, &ch.to_string());
                self.textarea.set_cursor(at + usize::from(*ch == '\n'));
                true
            }
            Command::Insert(action) => {
                self.vim.mode = Mode::Insert;
                let t = &mut self.textarea;
                match action {
                    Action::VimAppendAfterCursor => t.set_cursor(
                        t.next_atomic_boundary(t.cursor())
                            .min(t.end_of_current_line()),
                    ),
                    Action::VimInsertLineStart => t.set_cursor(t.first_non_blank_of_current_line()),
                    Action::VimAppendLineEnd => t.set_cursor(t.end_of_current_line()),
                    Action::VimOpenLineAbove => {
                        let start = t.beginning_of_current_line();
                        t.insert_str_at(start, "\n");
                        t.set_cursor(start);
                    }
                    Action::VimOpenLineBelow => {
                        t.set_cursor(t.end_of_current_line());
                        t.insert_str("\n");
                    }
                    Action::VimEnterReplaceMode => self.vim.mode = Mode::Replace,
                    _ => {}
                }
                true
            }
        }
    }
}

fn motion(action: Action) -> Option<Motion> {
    use Action::*;
    Some(match action {
        VimMoveLeft | VimOperatorMotionLeft => Motion::Left,
        VimMoveRight | VimOperatorMotionRight => Motion::Right,
        VimMoveUp | VimOperatorMotionUp => Motion::Up,
        VimMoveDown | VimOperatorMotionDown => Motion::Down,
        VimMoveWordForward | VimOperatorMotionWordForward => Motion::WordForward,
        VimMoveWordBackward | VimOperatorMotionWordBackward => Motion::WordBackward,
        VimMoveWordEnd | VimOperatorMotionWordEnd => Motion::WordEnd,
        VimMoveLineStart | VimOperatorMotionLineStart => Motion::LineStart,
        VimMoveLineEnd | VimOperatorMotionLineEnd => Motion::LineEnd,
        _ => return None,
    })
}
