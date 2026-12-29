//! Formatting tables

use crate::format::{Pattern, State};
use crate::regexes::{ENV_BEGIN, ENV_END, RE_DOUBLE_SPACES, RE_TABLE_BREAK};
use crate::LINE_END;
use std::ops::Range;

// Remove all double spaces from the table
fn remove_double_spaces(text: &str, masked: &str) -> (String, String) {
    let mut output = String::with_capacity(text.len());
    let mut mask = String::with_capacity(masked.len());
    let mut start = 0;
    for m in RE_DOUBLE_SPACES.find_iter(masked) {
        let end = m.start() + m.as_str().trim_end_matches(' ').len() + 1;
        output.push_str(&text[start..end]);
        mask.push_str(&masked[start..end]);
        start = m.end();
    }
    output.push_str(&text[start..]);
    mask.push_str(&masked[start..]);
    (output, mask)
}

// Add line breaks after "\\"
fn add_line_breaks(text: &str, masked: &str) -> (String, String) {
    let mut new_text = String::new();
    let mut new_mask = String::new();
    for (line, mask) in text.lines().zip(masked.lines()) {
        let indent = mask.len() - mask.trim_start().len();
        let mut start = 0;
        let mut end = mask.len();
        for _ in 0.. {
            let Some(row_end) = RE_TABLE_BREAK.find(&mask[start..end]) else {
                break;
            };
            let split = start + row_end.start() + 2;
            for (input, output) in
                [(line, &mut new_text), (mask, &mut new_mask)]
            {
                output.push_str(&input[start..split]);
                output.push_str(LINE_END);
                output.push_str(&input[..indent]);
            }
            end = start + row_end.end();
            start = end - mask[split..end].trim_start().len();
        }
        for (input, output) in [(line, &mut new_text), (mask, &mut new_mask)] {
            output.push_str(&input[start..end]);
            output.push_str(LINE_END);
        }
    }
    (new_text, new_mask)
}

struct Row<'a> {
    text: &'a str,
    separators: Vec<usize>,
}

impl<'a> Row<'a> {
    fn new(text: &'a str, masked: &str) -> Self {
        let bytes = masked.as_bytes();
        let separators = masked
            .match_indices('&')
            .map(|(index, _)| index)
            .filter(|&index| index == 0 || bytes[index - 1] != b'\\')
            .collect();
        Self { text, separators }
    }

    /// Yield the cells that end in an alignment separator.
    fn cells(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.separators.iter().scan(0, move |start, &end| {
            let cell = &self.text[*start..end];
            *start = end + 1;
            Some(cell)
        })
    }
}

fn align_rows(text: &str, masked: &str, tables: &[String]) -> String {
    let rows: Vec<_> = text
        .lines()
        .zip(masked.lines())
        .map(|(line, mask)| Row::new(line, mask))
        .collect();

    // Each nested table is aligned independently of its parent
    let groups = nesting_groups(masked, tables);
    let mut widths: Vec<Vec<usize>> = vec![vec![]; groups.len()];
    for (row, &group) in rows.iter().zip(&groups) {
        let widths = &mut widths[group];
        for (column, cell) in row.cells().enumerate() {
            if column == widths.len() {
                widths.push(0);
            }
            widths[column] = widths[column].max(cell.chars().count());
        }
    }

    let mut output = String::with_capacity(text.len());
    for (row, &group) in rows.iter().zip(&groups) {
        for (cell, width) in row.cells().zip(&widths[group]) {
            output.push_str(cell);
            output
                .extend(std::iter::repeat_n(' ', width - cell.chars().count()));
            output.push('&');
        }

        let tail = row.separators.last().map_or(0, |index| index + 1);
        output.push_str(&row.text[tail..]);
        output.push_str(LINE_END);
    }
    output
}

/// Assign each line of a table to the (possibly nested) table it belongs to.
///
/// The outermost table is group 0 and each nested table gets a new group.
/// Lines opening or closing a nested table belong to the enclosing table.
fn nesting_groups(masked: &str, tables: &[String]) -> Vec<usize> {
    let mut stack: Vec<usize> = vec![];
    let mut count = 0;
    masked
        .lines()
        .map(|line| {
            let (opens, closes) = count_table_delims(line, tables);
            for _ in 0..closes.saturating_sub(opens) {
                stack.pop();
            }
            let group = stack.last().copied().unwrap_or(0);
            for _ in 0..opens.saturating_sub(closes) {
                if !stack.is_empty() {
                    count += 1;
                }
                stack.push(count);
            }
            group
        })
        .collect()
}

/// Find the end of the last table opener on a line, including its arguments
fn last_opener_end(mask: &str, tables: &[String]) -> Option<usize> {
    let bytes = mask.as_bytes();
    let mut last = None;
    for index in memchr::memchr_iter(b'\\', bytes) {
        let Some(name) = mask[index + 1..].strip_prefix("begin{") else {
            continue;
        };
        let Some(table) = tables.iter().find(|table| {
            name.strip_prefix(table.as_str())
                .is_some_and(|r| r.starts_with('}'))
        }) else {
            continue;
        };
        // Skip any arguments directly after the opener
        let mut end = index + "\\begin{".len() + table.len() + 1;
        while let Some(&open) = bytes.get(end) {
            let close = match open {
                b'{' => b'}',
                b'[' => b']',
                _ => break,
            };
            let mut depth = 0;
            let Some(offset) = bytes[end..].iter().position(|&b| {
                if b == open {
                    depth += 1;
                } else if b == close {
                    depth -= 1;
                }
                depth == 0
            }) else {
                break;
            };
            end += offset + 1;
        }
        last = Some(end);
    }
    last
}

// Move content following a table opener onto its own line, so that it is
// aligned with the rest of that table. When `split_any` is true, split even
// if no `&` appears after the opener (e.g. `\begin{tabular}{ll} \toprule`).
fn split_after_openers(
    text: &str,
    masked: &str,
    tables: &[String],
    indent: &str,
    split_any: bool,
) -> (String, String) {
    let mut new_text = String::with_capacity(text.len());
    let mut new_mask = String::with_capacity(masked.len());
    for (line, mask) in text.lines().zip(masked.lines()) {
        let split = last_opener_end(mask, tables).filter(|&end| {
            let rest = mask[end..].trim_start();
            !rest.starts_with('%')
                && if split_any {
                    !rest.is_empty()
                } else {
                    !Row::new(&line[end..], &mask[end..]).separators.is_empty()
                }
        });
        // Take the offsets from the mask so that both stay aligned
        let offsets = split.map(|end| {
            let leading = mask.len() - mask.trim_start().len();
            let before = mask[..end].trim_end().len();
            let after = mask.len() - mask[end..].trim_start().len();
            (leading, before, after)
        });
        for (input, output) in [(line, &mut new_text), (mask, &mut new_mask)] {
            if let Some((leading, before, after)) = offsets {
                output.push_str(&input[..before]);
                output.push_str(LINE_END);
                output.push_str(&input[..leading]);
                output.push_str(indent);
                output.push_str(&input[after..]);
            } else {
                output.push_str(input);
            }
            output.push_str(LINE_END);
        }
    }
    (new_text, new_mask)
}

// Format a single table horizontally (align ampersands into columns)
fn format_table(
    text: &str,
    masked: &str,
    tables: &[String],
    indent: &str,
) -> String {
    let (text, masked) = remove_double_spaces(text, masked);
    let (text, masked) =
        split_after_openers(&text, &masked, tables, indent, false);
    let (text, masked) = add_line_breaks(&text, &masked);
    align_rows(&text, &masked, tables)
}

/// Byte offset of the first unescaped `%` comment in `mask`, or `mask.len()`.
fn comment_start(mask: &str) -> usize {
    let bytes = mask.as_bytes();
    for index in memchr::memchr_iter(b'%', bytes) {
        let escapes = bytes[..index]
            .iter()
            .rev()
            .take_while(|&&b| b == b'\\')
            .count();
        if escapes % 2 == 0 {
            return index;
        }
    }
    mask.len()
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).is_some_and(|b| *b == b' ' || *b == b'\t') {
        i += 1;
    }
    i
}

/// Return the index after a balanced `open..close` group starting at `start`.
fn skip_delimited(
    bytes: &[u8],
    start: usize,
    open: u8,
    close: u8,
) -> Option<usize> {
    if bytes.get(start) != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b if b == open => depth += 1,
            b if b == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Match a table row break `\\`, optional `*`, and optional `[spacing]`.
fn match_row_break(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start..start + 2) != Some(b"\\\\") {
        return None;
    }
    let mut end = start + 2;
    if bytes.get(end) == Some(&b'*') {
        end += 1;
    }
    let after_ws = skip_ws(bytes, end);
    if let Some(opt_end) = skip_delimited(bytes, after_ws, b'[', b']') {
        end = opt_end;
    }
    Some(end)
}

/// Match a horizontal rule command (`\toprule`, `\midrule`, `\bottomrule`,
/// `\hline`, `\cline{...}`, `\cmidrule(...)[...]{...}`).
fn match_rule_command(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'\\') {
        return None;
    }
    let rest = &bytes[start + 1..];
    let simple = [
        b"toprule".as_slice(),
        b"midrule".as_slice(),
        b"bottomrule".as_slice(),
        b"hline".as_slice(),
    ];
    for name in simple {
        if rest.starts_with(name)
            && !rest.get(name.len()).is_some_and(u8::is_ascii_alphabetic)
        {
            let mut end = start + 1 + name.len();
            let after_ws = skip_ws(bytes, end);
            if let Some(opt_end) = skip_delimited(bytes, after_ws, b'[', b']') {
                end = opt_end;
            }
            return Some(end);
        }
    }
    if rest.starts_with(b"cline")
        && !rest.get(5).is_some_and(u8::is_ascii_alphabetic)
    {
        let after_ws = skip_ws(bytes, start + 6);
        return skip_delimited(bytes, after_ws, b'{', b'}');
    }
    if rest.starts_with(b"cmidrule")
        && !rest.get(8).is_some_and(u8::is_ascii_alphabetic)
    {
        let mut end = start + 9;
        let after_ws = skip_ws(bytes, end);
        if let Some(trim_end) = skip_delimited(bytes, after_ws, b'(', b')') {
            end = trim_end;
        }
        let after_ws = skip_ws(bytes, end);
        if let Some(opt_end) = skip_delimited(bytes, after_ws, b'[', b']') {
            end = opt_end;
        }
        let after_ws = skip_ws(bytes, end);
        return skip_delimited(bytes, after_ws, b'{', b'}');
    }
    None
}

/// Find the start of the last `\end{<table>}` matching `tables` on a line.
fn last_closer_start(mask: &str, tables: &[String]) -> Option<usize> {
    let mut last = None;
    for index in memchr::memchr_iter(b'\\', mask.as_bytes()) {
        let Some(name) = mask[index + 1..].strip_prefix("end{") else {
            continue;
        };
        if tables.iter().any(|table| {
            name.strip_prefix(table.as_str())
                .is_some_and(|r| r.starts_with('}'))
        }) {
            last = Some(index);
        }
    }
    last
}

/// Emit one vertical line segment, returning whether anything was written.
fn push_vertical_segment(
    out: &mut String,
    leading: &str,
    prefix: &str,
    body: &str,
) -> bool {
    let body = body.trim();
    if prefix.is_empty() && body.is_empty() {
        return false;
    }
    out.push_str(leading);
    out.push_str(prefix);
    if !prefix.is_empty() && !body.is_empty() {
        out.push(' ');
    }
    out.push_str(body);
    out.push_str(LINE_END);
    true
}

/// Split one body line into vertical segments (`&` starts a line; `\\` and
/// rule commands sit on their own lines) while preserving any trailing comment.
fn format_vertical_line(
    out: &mut String,
    line: &str,
    mask: &str,
    leading: &str,
) {
    let code_len = comment_start(mask);
    let code_bytes = &mask.as_bytes()[..code_len];
    let code_text = &line[..code_len];
    let comment = &line[code_len..];
    let comment_sep = if code_text.ends_with([' ', '\t']) {
        &code_text[code_text.trim_end().len()..]
    } else {
        ""
    };

    let mut brace_depth = 0usize;
    let mut seg_start = 0usize;
    let mut prefix = "";
    let mut emitted = false;
    let mut i = 0usize;

    while i < code_bytes.len() {
        if brace_depth == 0 {
            if let Some(end) = match_row_break(code_bytes, i)
                .or_else(|| match_rule_command(code_bytes, i))
            {
                emitted |= push_vertical_segment(
                    out,
                    leading,
                    prefix,
                    &code_text[seg_start..i],
                );
                emitted |=
                    push_vertical_segment(out, leading, "", &code_text[i..end]);
                prefix = "";
                seg_start = end;
                i = end;
                continue;
            }
        }
        match code_bytes[i] {
            b'\\' => i += 2,
            b'{' => {
                brace_depth += 1;
                i += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
            }
            b'&' if brace_depth == 0 => {
                emitted |= push_vertical_segment(
                    out,
                    leading,
                    prefix,
                    &code_text[seg_start..i],
                );
                prefix = "&";
                seg_start = i + 1;
                i += 1;
            }
            _ => i += 1,
        }
    }

    emitted |=
        push_vertical_segment(out, leading, prefix, &code_text[seg_start..]);

    if !comment.is_empty() {
        if emitted {
            out.truncate(out.len() - LINE_END.len());
            out.push_str(comment_sep);
            out.push_str(comment);
            out.push_str(LINE_END);
        } else {
            out.push_str(line);
            out.push_str(LINE_END);
        }
    } else if !emitted {
        out.push_str(line);
        out.push_str(LINE_END);
    }
}

/// Format a single table vertically: each cell (`&`), row break (`\\`), and
/// rule command sits on its own line at the table body indent.
fn format_table_vertical(
    text: &str,
    masked: &str,
    tables: &[String],
    indent: &str,
) -> String {
    let (text, masked) =
        split_after_openers(text, masked, tables, indent, true);
    let mut out = String::with_capacity(text.len() + text.len() / 2);
    let mut opener_leading = "";
    for (line, mask) in text.lines().zip(masked.lines()) {
        if line.trim().is_empty()
            || (!mask.is_empty() && mask.bytes().all(|b| b == b'.'))
        {
            out.push_str(line);
            out.push_str(LINE_END);
            continue;
        }
        let (opens, closes) = count_table_delims(mask, tables);
        let leading = &line[..line.len() - line.trim_start().len()];
        match opens.cmp(&closes) {
            std::cmp::Ordering::Greater => {
                opener_leading = leading;
                out.push_str(line);
                out.push_str(LINE_END);
            }
            std::cmp::Ordering::Less => {
                if let Some(pos) = last_closer_start(mask, tables) {
                    if !mask[..pos].trim().is_empty() {
                        format_vertical_line(
                            &mut out,
                            &line[..pos],
                            &mask[..pos],
                            leading,
                        );
                        out.push_str(opener_leading);
                        out.push_str(line[pos..].trim_end());
                        out.push_str(LINE_END);
                        continue;
                    }
                }
                out.push_str(line);
                out.push_str(LINE_END);
            }
            std::cmp::Ordering::Equal => {
                format_vertical_line(&mut out, line, mask, leading);
            }
        }
    }
    out
}

// Count the table environments opened and closed on a line
fn count_table_delims(line: &str, tables: &[String]) -> (usize, usize) {
    let mut opens = 0;
    let mut closes = 0;
    for index in memchr::memchr_iter(b'\\', line.as_bytes()) {
        let rest = &line[index + 1..];
        let (name, count) = if let Some(name) = rest.strip_prefix("begin{") {
            (name, &mut opens)
        } else if let Some(name) = rest.strip_prefix("end{") {
            (name, &mut closes)
        } else {
            continue;
        };
        if tables.iter().any(|table| {
            name.strip_prefix(table).is_some_and(|r| r.starts_with('}'))
        }) {
            *count += 1;
        }
    }
    (opens, closes)
}

// Locate the byte ranges of the lines of all the outermost tables in the
// text, excluding the final line break
fn find_table_positions(text: &str, tables: &[String]) -> Vec<Range<usize>> {
    // Only lines with an environment delimiter can change the depth, so jump
    // between the next begin and end commands.
    let bytes = text.as_bytes();
    let begins = memchr::memmem::Finder::new(ENV_BEGIN);
    let ends = memchr::memmem::Finder::new(ENV_END);
    let next = |finder: &memchr::memmem::Finder<'_>, from: usize| {
        finder.find(&bytes[from..]).map_or(text.len(), |i| from + i)
    };
    let mut table_positions = vec![];
    let mut begin: usize = 0;
    let mut depth: usize = 0;
    let mut next_begin = next(&begins, 0);
    let mut next_end = next(&ends, 0);
    loop {
        let index = next_begin.min(next_end);
        if index == text.len() {
            break;
        }
        let before = &bytes[..index];
        let start = memchr::memrchr(b'\n', before).map_or(0, |i| i + 1);
        let end = memchr::memchr(b'\n', &bytes[index..])
            .map_or(text.len(), |i| index + i);
        let (opens, closes) = count_table_delims(&text[start..end], tables);
        if depth == 0 && opens > closes {
            begin = start;
        }
        let previous_depth = depth;
        depth = (depth + opens).saturating_sub(closes);
        if previous_depth > 0 && depth == 0 {
            let end = start + text[start..end].trim_end_matches('\r').len();
            table_positions.push(begin..end);
        }
        if next_begin < end {
            next_begin = next(&begins, end);
        }
        if next_end < end {
            next_end = next(&ends, end);
        }
    }
    table_positions
}

/// How to hide a line of text from table formatting
pub enum LineMask {
    /// Hide the whole line, which is verbatim or ignored
    Raw,
    /// Hide the literals in the line, as given by this masked copy of it
    Text(String),
}

// Apply the masks to the given lines, keeping byte positions, so that table
// formatting neither detects nor changes the masked text
fn mask_lines(text: &str, masks: &[(usize, LineMask)]) -> String {
    let mut masked = text.as_bytes().to_vec();
    let ends = memchr::memchr_iter(b'\n', text.as_bytes())
        .chain(std::iter::once(text.len()));
    let mut masks = masks.iter().peekable();
    let mut start = 0;
    for (index, end) in ends.enumerate() {
        let Some((next, mask)) = masks.peek() else {
            break;
        };
        if *next == index {
            masks.next();
            // Trailing spaces may have been removed since masking.
            let len = text[start..end].trim_end_matches('\r').len();
            let line = &mut masked[start..start + len];
            match mask {
                LineMask::Raw => line.fill(b'.'),
                LineMask::Text(mask) => {
                    let len = len.min(mask.len());
                    line[..len].copy_from_slice(&mask.as_bytes()[..len]);
                }
            }
        }
        start = end + 1;
    }
    String::from_utf8(masked).expect("Masks only replace literals with dots")
}

/// Format all the tables in the text, leaving masked text unchanged.
///
/// Tables whose opening environment is listed in `vertical_envs` are laid out
/// vertically (one cell, row break or rule per line); all other environments
/// in `tables` are aligned horizontally.
#[must_use]
pub fn format_tables(
    text: &str,
    tables: &[String],
    vertical_envs: &[String],
    indent: &str,
    masks: &[(usize, LineMask)],
) -> String {
    // Mask first, as a table opener in a literal would hide later tables.
    let masked = (!masks.is_empty()).then(|| mask_lines(text, masks));
    let mask = masked.as_deref().unwrap_or(text);
    let table_positions = find_table_positions(mask, tables);
    if table_positions.is_empty() {
        return text.to_string();
    }

    let mut new_text = String::with_capacity(text.len());
    let mut next = 0;
    for range in table_positions {
        new_text.push_str(&text[next..range.start]);
        let table_text = &text[range.clone()];
        let table_mask = &mask[range.clone()];
        let first_mask = table_mask.lines().next().unwrap_or("");
        let is_vertical = !vertical_envs.is_empty()
            && count_table_delims(first_mask, vertical_envs).0 > 0;
        if is_vertical {
            new_text.push_str(&format_table_vertical(
                table_text, table_mask, tables, indent,
            ));
        } else {
            new_text.push_str(&format_table(
                table_text, table_mask, tables, indent,
            ));
        }
        // Each formatted row already ends with a line break.
        next = text[range.end..]
            .find('\n')
            .map_or(text.len(), |index| range.end + index + 1);
    }
    new_text.push_str(&text[next..]);
    if !new_text.ends_with('\n') {
        new_text.push_str(LINE_END);
    }
    new_text
}

/// Information on the table state of a line
#[derive(Clone, Debug)]
pub struct Table {
    /// The number of tables enclosing the end of the line
    pub depth: usize,
    /// Whether the line appears to be in a table
    pub visual: bool,
}

impl Table {
    /// Construct a new table state
    #[must_use]
    pub const fn new() -> Self {
        Self {
            depth: 0,
            visual: false,
        }
    }
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

// Check if a line is inside a table
#[must_use]
pub fn is_inside_table(
    line: &str,
    state: &State,
    pattern: &Pattern,
    tables: &[String],
) -> Table {
    let (opens, closes) =
        if pattern.contains_env_begin || pattern.contains_env_end {
            count_table_delims(line, tables)
        } else {
            (0, 0)
        };
    let depth = (state.table.depth + opens).saturating_sub(closes);
    let visual = opens > 0 || state.table.depth > 0;
    Table { depth, visual }
}
