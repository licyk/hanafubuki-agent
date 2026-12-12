// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{ChatComposer, Find, Mode, Motion, Operator, Target};
use std::ops::Range;

impl ChatComposer {
    pub(super) fn apply_target(
        &mut self,
        op: Option<Operator>,
        target: &Target,
        count: usize,
    ) -> bool {
        let t = &mut self.textarea;
        let at = t.cursor();
        let mut linewise = false;
        let mut final_empty = false;
        let range = match *target {
            Target::Motion(m) if op.is_none() => {
                t.move_vim_counted(m, count);
                return true;
            }
            Target::Line | Target::Motion(Motion::Up | Motion::Down) => {
                linewise = true;
                let up = matches!(target, Target::Motion(Motion::Up));
                let down = matches!(target, Target::Motion(Motion::Down));
                if op == Some(Operator::Change)
                    && (up && t.beginning_of_current_line() == 0
                        || down && t.end_of_current_line() == t.text().len())
                {
                    return false;
                }
                let range = if up {
                    t.linewise_range_for_vertical_motion(Motion::Up, count)
                        .unwrap_or(at..at)
                } else {
                    t.vim_counted_lines(count + usize::from(down))
                };
                final_empty = range.end == t.text().len()
                    && if up {
                        at == range.end
                    } else {
                        count + usize::from(down)
                            > t.text()[range.clone()]
                                .bytes()
                                .filter(|&b| b == b'\n')
                                .count()
                    };
                range
            }
            Target::Motion(Motion::WordForward)
                if op == Some(Operator::Change)
                    && t.text()[at..].starts_with(|c: char| !c.is_whitespace()) =>
            {
                let mut end = at;
                for _ in 0..count {
                    let next = t.end_of_next_word_from(end);
                    if next == end {
                        break;
                    }
                    end = next;
                }
                at..end
            }
            Target::Motion(m) => {
                let mut end = t.target_for_motion(m, count);
                if count == 1 && matches!(m, Motion::Right | Motion::WordForward) {
                    end = end.min(t.end_of_current_line());
                }
                at.min(end)..at.max(end)
            }
            Target::Character => {
                let mut end = at;
                for _ in 0..count {
                    if end >= t.end_of_current_line() {
                        break;
                    }
                    end = t.next_atomic_boundary(end);
                }
                at..end
            }
            Target::Backward => t.target_for_motion(Motion::Left, count)..at,
            Target::Object(object, scope) => {
                let Some(range) = t.text_object_range(object, scope) else {
                    return false;
                };
                range
            }
            Target::Find(find, ch) => {
                let Some(found) = t.find_vim_character(find, ch) else {
                    return false;
                };
                if op.is_none() {
                    t.set_cursor(match find {
                        Find::Forward | Find::Backward => found.start,
                        Find::TillForward => t.prev_atomic_boundary(found.start),
                        Find::TillBackward => found.end,
                    });
                    return true;
                }
                match find {
                    Find::Forward => at..found.end,
                    Find::Backward => found.start..at,
                    Find::TillForward => at..found.start,
                    Find::TillBackward => found.end..at,
                }
            }
            Target::Jump(last) => {
                if op.is_none() {
                    t.set_cursor(if last {
                        t.beginning_of_line(t.text().len())
                    } else {
                        0
                    });
                    t.set_cursor(t.first_non_blank_of_current_line());
                    return true;
                }
                linewise = true;
                let current = t.current_line_range_with_newline();
                final_empty = last || at == t.text().len();
                if last {
                    current.start..t.text().len()
                } else {
                    0..current.end
                }
            }
            Target::Search(ref query) => {
                let Some(end) = query.target(t) else {
                    return false;
                };
                if op.is_none() {
                    t.set_cursor(end);
                    return true;
                }
                if at == end {
                    return false;
                }
                let mut range = at.min(end)..at.max(end);
                if range.end == t.beginning_of_line(range.end) {
                    let start = t.beginning_of_line(range.start);
                    if t.text()[start..range.start].trim().is_empty() {
                        linewise = true;
                        range.start = start;
                    } else {
                        range.end -= 1;
                    }
                }
                range
            }
        };
        let Some(op) = op else { return false };
        if range.is_empty()
            && matches!(target,Target::Motion(m) if !matches!(m,Motion::WordForward|Motion::LineEnd))
        {
            return false;
        }
        self.operate(op, range, linewise, final_empty)
    }

    fn operate(
        &mut self,
        op: Operator,
        range: Range<usize>,
        linewise: bool,
        final_empty: bool,
    ) -> bool {
        let mut range = self.textarea.expand_range_to_element_boundaries(range);
        let ends_in_newline = self.textarea.text()[range.clone()].ends_with('\n');
        if !range.is_empty() {
            let mut fragment = self.textarea.fragment(range.clone());
            // A final empty line has no terminating byte in the draft.
            if linewise && final_empty && ends_in_newline {
                fragment.text.push('\n');
            }
            self.capture_register(fragment, linewise);
        } else if linewise {
            self.register = None;
        }
        if op == Operator::Yank {
            if !linewise {
                self.textarea.set_cursor(range.start);
            }
            return true;
        }
        if op == Operator::Change {
            self.vim.mode = Mode::Insert;
            if linewise && ends_in_newline && !final_empty {
                range.end -= 1;
            }
        }
        if range.is_empty() {
            return op == Operator::Change;
        }
        let elements = self.textarea.element_payloads();
        self.textarea.set_cursor(range.start);
        self.textarea.replace_range(range, "");
        self.reconcile_deleted_elements(elements);
        true
    }
}
