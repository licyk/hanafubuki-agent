use hanafubuki_agent_workspace_fs::FileReadResult;

/// Renders one page as `line<TAB>text` rows plus one note on how to continue,
/// the form the model reads.
pub(crate) fn render_model_text(read: &FileReadResult) -> String {
    let mut rows = String::new();
    for (index, line) in read.lines.iter().enumerate() {
        if index > 0 {
            rows.push('\n');
        }
        rows.push_str(&format!("{}\t{}", line.number, line.text));
        if let Some(full_chars) = line.full_chars {
            let shown_chars = line.text.chars().count();
            rows.push_str(&format!(
                " ... (the first {shown_chars} of {full_chars} characters; run a shell command to see the rest of this line)"
            ));
        }
    }
    let first = read.lines.first().map_or(read.offset, |line| line.number);
    let remark = if read.total_lines == 0 {
        "The file is empty.".to_string()
    } else if read.lines.is_empty() {
        format!(
            "The file has {} lines, none from line {} on.",
            read.total_lines, first
        )
    } else if read.truncated {
        format!(
            "Showing lines {}-{} of {}; offset={} goes on.",
            first,
            read.next_offset - 1,
            read.total_lines,
            read.next_offset
        )
    } else {
        String::new()
    };
    match (rows.is_empty(), remark.is_empty()) {
        (true, true) => String::new(),
        (false, true) => rows,
        (true, false) => format!("({remark})"),
        (false, false) => format!("{rows}\n\n({remark})"),
    }
}

pub(crate) struct ReadBody {
    pub(crate) start_line: Option<u64>,
    pub(crate) text: String,
    pub(crate) truncated: bool,
}

/// Recovers the unnumbered body of a rendered page for the interface, which
/// draws its own line-number gutter. Lines cut for display or the trailing
/// continuation note stay out of the body.
pub(crate) fn parse_model_text(text: &str) -> Option<ReadBody> {
    if text.trim().is_empty() {
        return Some(ReadBody {
            start_line: None,
            text: String::new(),
            truncated: false,
        });
    }
    let (rows_part, truncated) = match text.rsplit_once("\n\n(") {
        Some((rows, remark))
            if remark.ends_with(')')
                && (remark.starts_with("Showing lines ") || remark.starts_with("The file ")) =>
        {
            (rows, remark.contains("offset="))
        }
        None if text.starts_with('(') && text.ends_with(')') => {
            return Some(ReadBody {
                start_line: None,
                text: String::new(),
                truncated: false,
            });
        }
        _ => (text, false),
    };
    let mut body_lines = Vec::new();
    let mut start_line = None;
    let mut cut_line = false;
    for raw in rows_part.split('\n') {
        let (number, line) = raw.split_once('\t')?;
        let number: u64 = number.parse().ok()?;
        start_line.get_or_insert(number);
        let (line, cut) = cut_remark(line);
        cut_line |= cut;
        body_lines.push(line);
    }
    Some(ReadBody {
        start_line,
        text: body_lines.join("\n"),
        truncated: truncated || cut_line,
    })
}

fn cut_remark(line: &str) -> (&str, bool) {
    if let Some((before, tail)) = line.split_once(" ... (the first ") {
        if tail.contains("characters;") {
            return (before, true);
        }
    }
    (line, false)
}
