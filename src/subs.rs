//! Utilities for performing text substitutions

use crate::args::Args;
use crate::comments::Line;
use crate::format::{Pattern, State};
use crate::logging::Log;
use crate::regexes;
use crate::LINE_END;
use log::Level;
use log::LevelFilter;
use std::borrow::Cow;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

/// Remove multiple line breaks
#[must_use]
pub fn remove_extra_newlines(text: &str) -> String {
    collapse_newlines(text).into_owned()
}

pub(crate) fn collapse_newlines(text: &str) -> Cow<'_, str> {
    static TRIPLE_LINE_END: LazyLock<String> =
        LazyLock::new(|| LINE_END.repeat(3));
    let finder = memchr::memmem::Finder::new(TRIPLE_LINE_END.as_bytes());
    let mut output = String::new();
    let mut copied = 0;
    while let Some(offset) = finder.find(&text.as_bytes()[copied..]) {
        let run_start = copied + offset;
        output.push_str(&text[copied..run_start]);
        output.push_str(LINE_END);
        output.push_str(LINE_END);
        copied = run_start + LINE_END.len() * 3;
        while text[copied..].starts_with(LINE_END) {
            copied += LINE_END.len();
        }
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    output.push_str(&text[copied..]);
    Cow::Owned(output)
}

/// Replace tabs with spaces
#[must_use]
pub fn remove_tabs(text: &str, args: &Args) -> String {
    let replace = " ".repeat(usize::from(args.tabsize));
    text.replace('\t', &replace)
}

pub(crate) fn remove_tabs_outside_literals(text: &str, args: &Args) -> String {
    let spaces = " ".repeat(usize::from(args.tabsize));
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    // Jump between lines containing tabs, copying other lines unchanged.
    while let Some(tab) = memchr::memchr(b'\t', &bytes[copied..]) {
        let tab = copied + tab;
        let line_start = memchr::memrchr(b'\n', &bytes[copied..tab])
            .map_or(copied, |index| copied + index + 1);
        let line_end = memchr::memchr(b'\n', &bytes[tab..])
            .map_or(text.len(), |index| tab + index + 1);
        output.push_str(&text[copied..line_start]);
        let line = &text[line_start..line_end];
        let mut start = 0;
        for span in Line::literal_spans(line) {
            push_expanded_tabs(&mut output, &line[start..span.start], &spaces);
            output.push_str(&line[span.clone()]);
            start = span.end;
        }
        push_expanded_tabs(&mut output, &line[start..], &spaces);
        copied = line_end;
    }
    output.push_str(&text[copied..]);
    output
}

fn push_expanded_tabs(output: &mut String, text: &str, spaces: &str) {
    let mut parts = text.split('\t');
    output.push_str(parts.next().unwrap_or_default());
    for part in parts {
        output.push_str(spaces);
        output.push_str(part);
    }
}

/// Remove trailing spaces from line endings
#[must_use]
pub fn remove_trailing_spaces(text: &str) -> String {
    strip_trailing_spaces(text).into_owned()
}

pub(crate) fn strip_trailing_spaces(text: &str) -> Cow<'_, str> {
    static SPACE_LINE_END: LazyLock<String> =
        LazyLock::new(|| [" ", LINE_END].concat());
    let finder = memchr::memmem::Finder::new(SPACE_LINE_END.as_bytes());
    let mut matches = finder.find_iter(text.as_bytes()).peekable();
    if matches.peek().is_none() {
        return Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for space in matches {
        let line_end = space + 1;
        output.push_str(text[copied..line_end].trim_end_matches(' '));
        copied = line_end;
    }
    output.push_str(&text[copied..]);
    Cow::Owned(output)
}

/// Remove trailing blank lines from file
#[must_use]
pub fn remove_trailing_blank_lines(text: &str) -> String {
    let mut text = text.trim_end().to_owned();
    text.push_str(LINE_END);
    text
}

/// Check if a command should be split onto a new line.
#[must_use]
pub fn needs_split(line: &str, pattern: &Pattern) -> bool {
    find_line_split(&Line::new(line, pattern), pattern).is_some()
}

pub(crate) fn find_line_split(
    line: &Line<'_>,
    pattern: &Pattern,
) -> Option<[Range<usize>; 2]> {
    if !pattern.contains_splitting || line.incomplete {
        return None;
    }

    let masked = line.masked();
    let [before, after] = if masked.contains('\n') {
        let captures =
            regexes::RE_SPLITTING_SHARED_LINE_CAPTURE.captures(masked)?;
        [captures.get(1)?.range(), captures.get(2)?.range()]
    } else {
        let trimmed = masked.trim_start();
        let start = masked.len() - trimmed.len();
        let command = regexes::RE_SPLITTING_COMMAND
            .find_at(masked, start + trimmed.chars().next()?.len_utf8())?;
        [start..command.start(), command.start()..masked.len()]
    };
    (after.start <= line.code_len()).then_some([before, after])
}

/// Where to split a line which starts with `\begin{env}`, so that the text
/// after the environment's arguments goes on a new line
/// (`split-after-begin`).
///
/// The arguments are the `[...]` and `{...}` groups directly after
/// `\begin{env}`, as in `\begin{theorem}[Name]{Text}` or
/// `\begin{tabular}{p{3cm}l}`; a `[...]` group may follow spaces. There is
/// no split when nothing but a comment follows, when an argument is not
/// closed on the line, or for verbatim environments. A `\verb` after the
/// split point moves to the new line intact.
pub(crate) fn find_split_after_begin(
    line: &Line<'_>,
    pattern: &Pattern,
    args: &Args,
) -> Option<[Range<usize>; 2]> {
    if !args.split_after_begin || !pattern.contains_env_begin || line.incomplete
    {
        return None;
    }
    let masked = line.masked();
    let start = masked.len() - masked.trim_start().len();
    let after = masked[start..].strip_prefix(regexes::ENV_BEGIN)?;
    let env = &after[..after.find('}')?];
    if args.verbatims.iter().any(|v| v == env) {
        return None;
    }
    let bytes = masked.as_bytes();
    let mut i = start + regexes::ENV_BEGIN.len() + env.len() + 1;
    loop {
        let j = i + bytes[i..]
            .iter()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
        match bytes.get(j) {
            Some(b'[') => i = group_end(bytes, j, b']')?,
            Some(b'{') if j == i => i = group_end(bytes, j, b'}')?,
            _ => break,
        }
    }
    let trimmed_rest = line.text[i..].trim_start();
    if trimmed_rest.is_empty() || trimmed_rest.starts_with('%') {
        return None;
    }
    let after_start = line.text.len() - trimmed_rest.len();
    Some([0..i, after_start..line.text.len()])
}

/// The index after the `close` ending a group opened at `start`, skipping
/// nested braces and escaped characters, or `None` if the group is not
/// closed on the line.
fn group_end(bytes: &[u8], start: usize, close: u8) -> Option<usize> {
    let mut depth = 0;
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b if b == close && depth == 0 => return Some(i + 1),
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Ensure lines are split correctly.
///
/// Returns a tuple containing:
/// 1. a reference to the line that was given, shortened because of the split
/// 2. a reference to the part of the line that was split
///
/// # Panics
///
/// Panics if the line has no split point. Use [`needs_split`] to check first.
pub fn split_line<'a>(
    line: &'a str,
    state: &State,
    file: &Path,
    args: &Args,
    logs: &mut Vec<Log>,
) -> (&'a str, &'a str) {
    let pattern = Pattern::new(line);
    let [before, after] = find_line_split(&Line::new(line, &pattern), &pattern)
        .expect("Line has a split point");
    log_split(&line[before.start..after.end], state, file, args, logs);
    (&line[before], &line[after])
}

pub(crate) fn log_split(
    line: &str,
    state: &State,
    file: &Path,
    args: &Args,
    logs: &mut Vec<Log>,
) {
    if args.verbosity == LevelFilter::Trace {
        state.log_line(
            logs,
            Level::Trace,
            file,
            line,
            "Placing environment on new line.",
        );
    }
}
