//! Utilities for indenting source lines

use crate::args::{Args, TabChar};
use crate::comments::Line;
use crate::environment::EnvironmentMatcher;
use crate::format::{section_command, Pattern, State};
use crate::logging::Log;
use crate::regexes::{ENV_BEGIN, ENV_END, ITEM};
use core::cmp::min;
use log::Level;
use log::LevelFilter;
use std::iter::Peekable;
use std::path::Path;
use std::str::Chars;

/// Information on the indentation state of a line
#[derive(Debug, Clone)]
pub struct Indent {
    /// The indentation level of a line
    pub actual: i16,
    /// The visual indentation level of a line
    pub visual: i16,
    /// Visual indentation width in characters (spaces, or tabs when tabchar=tab)
    pub chars: usize,
}

impl Indent {
    /// Construct a new indentation state
    #[must_use]
    pub const fn new() -> Self {
        Self {
            actual: 0,
            visual: 0,
            chars: 0,
        }
    }
}

impl Default for Indent {
    fn default() -> Self {
        Self::new()
    }
}

/// Number of sectioning levels, from `\part` to `\subsubsection`
const SECTION_LEVELS: usize = 5;

/// Sectioning commands whose contents are currently being indented
#[derive(Debug, Clone, Copy)]
pub struct Sections {
    /// Number of open environments
    envs: i16,
    /// Number of open environments when each level was started, if open
    open: [Option<i16>; SECTION_LEVELS],
}

impl Sections {
    /// Construct a state with no open sections
    #[must_use]
    pub const fn new() -> Self {
        Self {
            envs: 0,
            open: [None; SECTION_LEVELS],
        }
    }

    /// Number of open sections
    fn depth(&self) -> i16 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let depth = self.open.iter().flatten().count() as i16;
        depth
    }

    /// Update the open sections for a line and return its extra indent.
    /// Sections close at the next command of the same or a higher level,
    /// or at the end of the environment they were started in.
    /// Commands inside braces, such as in macro definitions, are ignored.
    fn update(&mut self, code: &str, pattern: &Pattern, braces: i16) -> i16 {
        if pattern.contains_env_begin || pattern.contains_env_end {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_possible_wrap
            )]
            let change = code.matches(ENV_BEGIN).count() as i16
                - code.matches(ENV_END).count() as i16;
            self.envs = self.envs.saturating_add(change);
            let envs = self.envs;
            for open in &mut self.open {
                if open.is_some_and(|start| start > envs) {
                    *open = None;
                }
            }
        }
        let level = code
            .trim_start()
            .strip_prefix('\\')
            .filter(|_| pattern.contains_section && braces == 0)
            .and_then(|rest| section_command(rest.as_bytes()))
            .filter(|(_, after)| matches!(after.first(), Some(b'{' | b'[')))
            .map(|(level, _)| level);
        let Some(level) = level else {
            return self.depth();
        };
        self.open[level..].fill(None);
        let depth = self.depth();
        self.open[level] = Some(self.envs);
        depth
    }
}

impl Default for Sections {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct IndentEnvironments<T> {
    lists: EnvironmentMatcher<T>,
    no_indent: EnvironmentMatcher<T>,
}

impl IndentEnvironments<Vec<String>> {
    pub(crate) fn new(lists: &[String], no_indent: &[String]) -> Self {
        Self {
            lists: EnvironmentMatcher::new(lists),
            no_indent: EnvironmentMatcher::new(no_indent),
        }
    }
}

/// Extract the environment name after `\begin{` or `\end{`.
fn env_name_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    Some(&rest[..rest.find('}')?])
}

/// Return the indentation change for the next line and the current line's
/// dedent, in both levels and spaces.
#[inline]
fn environment_indent(
    line: &str,
    pattern: &Pattern,
    previous: i16,
    args: &Args,
    environments: &IndentEnvironments<impl AsRef<[String]>>,
) -> (i16, i16, i16, i16) {
    if !(pattern.contains_env_begin
        || pattern.contains_env_end
        || pattern.contains_item)
    {
        return (0, 0, 0, 0);
    }
    let tab = i16::from(args.tabsize);
    let env_step = |marker: &str, is_begin: bool| -> (i16, i16) {
        let no_indent = if is_begin {
            environments.no_indent.begins_on(line)
        } else {
            environments.no_indent.ends_on(line)
        };
        if no_indent {
            return (0, 0);
        }
        if let Some(name) = env_name_after(line, marker) {
            if let Some(&w) = args.env_indents.get(name) {
                return (i16::from(w > 0), i16::from(w));
            }
        }
        let is_list = if is_begin {
            environments.lists.begins_on(line)
        } else {
            environments.lists.ends_on(line)
        };
        if args.indent_items && is_list {
            (2, 2 * tab)
        } else {
            (1, tab)
        }
    };
    let begins = pattern.contains_env_begin && line.contains(ENV_BEGIN);
    let ends = pattern.contains_env_end && line.contains(ENV_END);
    let (closing_lvl, closing_sp) = if ends {
        env_step(ENV_END, false)
    } else {
        (0, 0)
    };
    let (change_lvl, change_sp) = if begins {
        env_step(ENV_BEGIN, true)
    } else {
        (-closing_lvl, -closing_sp)
    };
    let (dedent_lvl, dedent_sp) = if previous == 0 {
        (0, 0)
    } else if ends {
        (closing_lvl, closing_sp)
    } else if args.indent_items && pattern.contains_item && line.contains(ITEM)
    {
        (1, tab)
    } else {
        (0, 0)
    };
    (change_lvl, dedent_lvl, change_sp, dedent_sp)
}

/// Delimiter counts recorded at a `\begin{...}`
#[derive(Debug, Clone)]
pub struct EnvMark {
    /// Name of the environment
    name: String,
    /// Open unescaped braces at the `\begin`
    brace_depth: i16,
    /// Open parentheses, brackets and escaped braces at the `\begin`
    bracket_depth: i16,
    /// Open `\left` and command-block delimiters at the `\begin`
    other_depth: i16,
}

/// A command which affects delimiter counting
enum Command {
    Left,
    Right,
    Begin(String),
    End(String),
    /// Any other command, by name
    Name(String),
    Other,
}

/// Read the command or escaped character following a backslash.
///
/// The delimiter after `\left` or `\right` and the name after `\begin` or
/// `\end` are read as well.
fn read_command(chars: &mut Peekable<Chars>) -> Command {
    let Some(&first) = chars.peek() else {
        return Command::Other;
    };
    if !first.is_ascii_alphabetic() {
        // Skip escaped characters such as \\ or \%, but let \( \)
        // still count as parentheses.
        if !"()".contains(first) {
            chars.next();
        }
        return Command::Other;
    }
    let mut name = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_alphabetic) {
        name.push(c);
    }
    match name.as_str() {
        "left" | "right" => {
            skip_delimiter(chars);
            if name == "left" {
                Command::Left
            } else {
                Command::Right
            }
        }
        "begin" | "end" => {
            while chars.next_if(|c| c.is_whitespace()).is_some() {}
            if chars.next_if_eq(&'{').is_none() {
                return Command::Other;
            }
            let mut env = String::new();
            while let Some(c) = chars.next_if(|&c| c != '}') {
                env.push(c);
            }
            chars.next();
            if name == "begin" {
                Command::Begin(env)
            } else {
                Command::End(env)
            }
        }
        _ => Command::Name(name),
    }
}

/// Skip the delimiter after `\left` or `\right`: a control word such as
/// `\langle`, a control symbol such as `\{`, or a character such as `(`.
fn skip_delimiter(chars: &mut Peekable<Chars>) {
    while chars.next_if(|c| c.is_whitespace()).is_some() {}
    if chars.next() == Some('\\') {
        if chars.next_if(char::is_ascii_alphabetic).is_some() {
            while chars.next_if(char::is_ascii_alphabetic).is_some() {}
        } else {
            chars.next();
        }
    }
}

/// Count a command which opens, continues or closes a command block.
///
/// An opening command indents the following lines and a closing command
/// ends that. A middle command, such as `\Else`, is dedented on its own
/// line only, like `\item`. Returns `true` if the command was a closing or
/// middle block command (and so does not break leading-delimiter detection).
#[allow(clippy::too_many_arguments)]
fn count_block(
    name: &str,
    args: &Args,
    braces: i16,
    brackets: i16,
    other: &mut i16,
    lowest_total: &mut i16,
    lowest_spaces: &mut i16,
    tab: i16,
    brace_step: i16,
    update_lowest: bool,
) -> bool {
    for block in &args.command_blocks {
        let last = block.len() - 1;
        if block[0] == name {
            *other += 1;
            return false;
        } else if block[last] == name {
            if *other > 0 {
                *other -= 1;
            }
            return true;
        } else if block[1..last].iter().any(|m| m == name) {
            if *other > 0 {
                *other -= 1;
                if update_lowest {
                    *lowest_total =
                        min(*lowest_total, braces + brackets + *other);
                    *lowest_spaces = min(
                        *lowest_spaces,
                        braces * brace_step + (brackets + *other) * tab,
                    );
                }
                *other += 1;
            }
            return true;
        }
    }
    false
}

/// Calculate delimiter-based indent and dedent, updating open braces,
/// open brackets/parentheses/escaped braces, open `\left`/display-math/
/// command-block delimiters, and open environments.
///
/// Closing delimiters with no open delimiter of their kind are ignored, so
/// stray delimiters such as in `1)` do not dedent the rest of the document.
/// Brackets and parentheses share a count, so `[0, 1)` is still balanced.
/// Escaped braces `\{` and `\}` follow the configuration of `(`. Display
/// math delimiters `\[` and `\]` always count regardless of `indent-delims`.
/// At `\end{name}`, delimiter counts return to those recorded at the
/// matching `\begin{name}`. Also returns whether an unmatched closing brace
/// was ignored.
#[allow(clippy::too_many_lines)]
fn get_diff_back_delim(
    code: &str,
    args: &Args,
    braces: &mut i16,
    brackets: &mut i16,
    other: &mut i16,
    envs: &mut Vec<EnvMark>,
) -> (i16, i16, i16, i16, bool) {
    let tab = i16::from(args.tabsize);
    let brace_step = i16::from(args.brace_indent.unwrap_or(args.tabsize));
    let start_total = *braces + *brackets + *other;
    let start_spaces = *braces * brace_step + (*brackets + *other) * tab;
    let mut lowest_total = start_total;
    let mut lowest_spaces = start_spaces;
    let mut unmatched_brace = false;
    let mut at_start = true;
    let count_braces = args.indent_delims.contains(&'{');
    let count_brackets = args.indent_delims.contains(&'(');

    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        match c {
            '\\' => {
                if let Some(m) = chars.next_if(|&n| n == '[' || n == ']') {
                    // Display math delimiters always indent/dedent.
                    if m == '[' {
                        *other += 1;
                        at_start = false;
                    } else if *other > 0 {
                        *other -= 1;
                    }
                } else if let Some(b) = chars.next_if(|&n| n == '{' || n == '}')
                {
                    // Escaped braces follow the configuration of `(`.
                    if b == '{' {
                        if count_brackets {
                            *brackets += 1;
                        }
                        at_start = false;
                    } else if count_brackets && *brackets > 0 {
                        *brackets -= 1;
                    }
                } else {
                    match read_command(&mut chars) {
                        Command::Left => {
                            *other += 1;
                            at_start = false;
                        }
                        Command::Right => {
                            if *other > 0 {
                                *other -= 1;
                            }
                        }
                        Command::Begin(name) => {
                            envs.push(EnvMark {
                                name,
                                brace_depth: *braces,
                                bracket_depth: *brackets,
                                other_depth: *other,
                            });
                            at_start = false;
                        }
                        Command::End(name) => {
                            if let Some(i) =
                                envs.iter().rposition(|m| m.name == name)
                            {
                                let mark = &envs[i];
                                *braces = mark.brace_depth;
                                *brackets = mark.bracket_depth;
                                *other = mark.other_depth;
                                envs.truncate(i);
                            }
                        }
                        Command::Name(name) => {
                            let is_close = count_block(
                                &name,
                                args,
                                *braces,
                                *brackets,
                                other,
                                &mut lowest_total,
                                &mut lowest_spaces,
                                tab,
                                brace_step,
                                !args.dedent_leading_delims_only || at_start,
                            );
                            if !is_close {
                                at_start = false;
                            }
                        }
                        Command::Other => at_start = false,
                    }
                }
            }
            '{' => {
                if count_braces {
                    *braces += 1;
                }
                at_start = false;
            }
            '}' => {
                if count_braces {
                    if *braces > 0 {
                        *braces -= 1;
                    } else {
                        unmatched_brace = true;
                    }
                }
            }
            '(' | '[' => {
                if count_brackets {
                    *brackets += 1;
                }
                at_start = false;
            }
            ')' | ']' => {
                if count_brackets && *brackets > 0 {
                    *brackets -= 1;
                }
            }
            _ => at_start = false,
        }
        if !args.dedent_leading_delims_only || at_start {
            lowest_total = min(lowest_total, *braces + *brackets + *other);
            lowest_spaces = min(
                lowest_spaces,
                *braces * brace_step + (*brackets + *other) * tab,
            );
        }
    }

    let end_total = *braces + *brackets + *other;
    let end_spaces = *braces * brace_step + (*brackets + *other) * tab;
    (
        end_total - start_total,
        start_total - lowest_total,
        end_spaces - start_spaces,
        start_spaces - lowest_spaces,
        unmatched_brace,
    )
}

/// Calculates the indent for `line` based on its contents.
/// This functions saves the calculated [Indent], which might be
/// negative, to the given [State], and then ensures that the returned
/// [Indent] is non-negative.
#[allow(clippy::too_many_arguments)]
pub fn calculate_indent(
    line: &str,
    state: &mut State,
    logs: &mut Vec<Log>,
    file: &Path,
    args: &Args,
    pattern: &Pattern,
    lists_begin: &[String],
    lists_end: &[String],
    no_indent_envs_begin: &[String],
    no_indent_envs_end: &[String],
) -> Indent {
    calculate_line_indent(
        &Line::new(line, pattern),
        state,
        logs,
        file,
        args,
        pattern,
        &IndentEnvironments {
            lists: EnvironmentMatcher::from_markers(lists_begin, lists_end),
            no_indent: EnvironmentMatcher::from_markers(
                no_indent_envs_begin,
                no_indent_envs_end,
            ),
        },
    )
}

#[allow(clippy::too_many_lines)]
pub(crate) fn calculate_line_indent(
    line: &Line<'_>,
    state: &mut State,
    logs: &mut Vec<Log>,
    file: &Path,
    args: &Args,
    pattern: &Pattern,
    environments: &IndentEnvironments<impl AsRef<[String]>>,
) -> Indent {
    let masked = line.masked();
    let code = &masked[..line.code_len()];
    let section_indent = if args.indent_sections {
        state.sections.update(code, pattern, state.brace_depth)
    } else {
        0
    };
    let tab = i16::from(args.tabsize);
    let brace_step = i16::from(args.brace_indent.unwrap_or(args.tabsize));
    // Soft delimiters left open do not carry past a blank line.
    let mut soft_reset: i16 = 0;
    let mut soft_reset_spaces: i16 = 0;
    if line.text.trim().is_empty() {
        if args.soft_delims.contains(&'{') {
            soft_reset += state.brace_depth;
            soft_reset_spaces += state.brace_depth * brace_step;
            state.brace_depth = 0;
            for m in &mut state.envs {
                m.brace_depth = 0;
            }
        }
        if args.soft_delims.contains(&'(') {
            soft_reset += state.bracket_depth;
            soft_reset_spaces += state.bracket_depth * tab;
            state.bracket_depth = 0;
            for m in &mut state.envs {
                m.bracket_depth = 0;
            }
        }
    }
    let previous = state.indent.actual - soft_reset;
    let previous_spaces = state.actual_spaces - soft_reset_spaces;
    let (change, dedent, space_change, space_dedent) =
        environment_indent(code, pattern, previous, args, environments);
    let (
        delimiter_change,
        delimiter_dedent,
        delimiter_space_change,
        delimiter_space_dedent,
        unmatched_brace,
    ) = get_diff_back_delim(
        code,
        args,
        &mut state.brace_depth,
        &mut state.bracket_depth,
        &mut state.other_depth,
        &mut state.envs,
    );
    if unmatched_brace {
        state.log_line(
            logs,
            Level::Warn,
            file,
            line.text,
            "Unmatched closing brace.",
        );
    }
    let actual_spaces = previous_spaces + space_change + delimiter_space_change;
    let mut visual_spaces =
        previous_spaces - (space_dedent + delimiter_space_dedent);
    let mut indent = Indent {
        actual: previous + (change + delimiter_change),
        visual: previous - (dedent + delimiter_dedent),
        chars: 0,
    };

    // Record the indent to the logs.
    if args.verbosity == LevelFilter::Trace {
        state.log_line(
            logs,
            Level::Trace,
            file,
            line.text,
            &format!(
                "Indent: actual = {}, visual = {}:",
                indent.actual, indent.visual
            ),
        );
    }

    // Save the indent to the state. Note, this indent might be negative;
    // it is saved without correction so that this is
    // not forgotten for the next iterations.
    state.indent = indent.clone();
    state.actual_spaces = actual_spaces;

    // Update the last zero-indented line for use in error messages.
    if indent.visual == 0 && state.linum_new > state.linum_last_zero_indent {
        state.linum_last_zero_indent = state.linum_new;
    }

    // However, we can't negatively indent a line.
    // So we log the negative indent and reset the values to 0.
    if (indent.visual < 0) || (indent.actual < 0) {
        state.log_line(
            logs,
            Level::Warn,
            file,
            line.text,
            "Indent is negative.",
        );
        indent.actual = indent.actual.max(0);
        indent.visual = indent.visual.max(0);
        visual_spaces = visual_spaces.max(0);

        state
            .linum_first_negative_indent
            .get_or_insert(state.linum_new);
    }

    // Sections only change the indent of this line, not the saved state.
    indent.visual = indent.visual.saturating_add(section_indent);
    visual_spaces = visual_spaces.saturating_add(section_indent * tab);
    indent.chars = if args.tabchar == TabChar::Tab {
        usize::try_from(indent.visual).unwrap_or(0) * usize::from(args.tabsize)
    } else {
        usize::try_from(visual_spaces.max(0)).unwrap_or(0)
    };

    indent
}

/// A finished line and the indentation to write before its text.
pub(crate) struct OutputLine<'a> {
    text: &'a str,
    indent_chars: usize,
}

impl<'a> OutputLine<'a> {
    pub(crate) const fn unchanged(text: &'a str) -> Self {
        Self {
            text,
            indent_chars: 0,
        }
    }

    /// Use `trimmed` from the width check to decide whether to replace the indent.
    pub(crate) fn indented(
        text: &'a str,
        trimmed: &'a str,
        indent_chars: usize,
    ) -> Self {
        if trimmed.is_empty() {
            return Self::unchanged(trimmed);
        }

        let leading = &text[..text.len() - trimmed.len()];
        if leading.chars().count() == indent_chars {
            Self::unchanged(text)
        } else {
            Self {
                text: trimmed,
                indent_chars,
            }
        }
    }

    pub(crate) fn write_to(self, output: &mut String, indent_char: char) {
        output.extend(std::iter::repeat_n(indent_char, self.indent_chars));
        output.push_str(self.text);
    }
}

/// Apply the given indentation to a line
#[must_use]
pub fn apply_indent(
    line: &str,
    indent: &Indent,
    _args: &Args,
    indent_char: &str,
) -> String {
    let line = OutputLine::indented(line, line.trim_start(), indent.chars);

    let mut new_line =
        String::with_capacity(line.text.len() + line.indent_chars);
    for idx in 0..line.indent_chars {
        new_line.insert_str(idx, indent_char);
    }
    new_line.insert_str(line.indent_chars, line.text);
    new_line
}
