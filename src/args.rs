//! Main arguments

use crate::cli::get_cli_args;
use crate::config::{get_config, get_config_args, ConfigError};
use crate::logging::{record_file_log, Log};
use crate::search::find_files;
use clap::{Parser, ValueEnum};
use clap_complete::Shell;
use colored::Colorize;
use log::Level;
use log::LevelFilter;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

const DISPLAY_HEADER_WIDTH: usize = 24;

/// Default line length for wrapping
const DEFAULT_WRAPLEN: usize = 80;

/// Default number of characters to use as tab size
const DEFAULT_TABSIZE: u8 = 2;

/// Arguments passed to tex-fmt
///
/// The `--args` output lists the fields in this order, except for those
/// marked `serde(skip)`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
#[allow(clippy::struct_excessive_bools)]
pub struct Args {
    /// Check formatting, do not modify files
    pub check: bool,
    /// Show diff of changes, do not modify files
    pub diff: bool,
    /// Print to stdout, do not modify files
    pub print: bool,
    /// Return non-0 exit code when modifying files
    pub fail_on_change: bool,
    /// Wrap long lines
    pub wrap: bool,
    /// Maximum allowed line length
    pub wraplen: usize,
    /// Wrap lines longer than this
    pub wrapmin: usize,
    /// Number of characters to use as tab size
    pub tabsize: u8,
    /// Characters to use for indentation
    pub tabchar: TabChar,
    /// Read from stdin and output to stdout
    pub stdin: bool,
    /// Path to config file
    #[serde(serialize_with = "serialize_config")]
    pub config: Option<PathBuf>,
    /// Verbosity level for log messages
    #[serde(serialize_with = "serialize_verbosity")]
    pub verbosity: LevelFilter,
    /// Extra list environments
    pub lists: Vec<String>,
    /// Extra verbatim environments
    pub verbatims: Vec<String>,
    /// Environments which are not indented
    pub no_indent_envs: Vec<String>,
    /// Extra table environments
    pub tables: Vec<String>,
    /// Extra math environments to align
    pub math: Vec<String>,
    /// Characters after which lines can be wrapped
    pub wrap_chars: Vec<char>,
    /// Opening delimiters whose pairs affect indentation
    pub indent_delims: Vec<char>,
    /// Delimiters whose indentation resets at a blank line
    pub soft_delims: Vec<char>,
    /// Command blocks which indent their contents: opening command,
    /// middle commands, closing command
    #[serde(serialize_with = "serialize_command_blocks")]
    pub command_blocks: Vec<Vec<String>>,
    /// Enable table formatting
    pub format_tables: bool,
    /// Style for formatted table environments
    pub table_style: TableStyle,
    /// Enable mathematics formatting
    pub format_math: bool,
    /// Indent the contents of sectioning commands
    pub indent_sections: bool,
    /// Put the text after `\begin{env}` and its arguments on a new line
    pub split_after_begin: bool,
    /// Double-indent list environments and dedent `\item` lines
    pub indent_items: bool,
    /// Space width per open `{` delimiter (defaults to `tabsize`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brace_indent: Option<u8>,
    /// Dedent closing delimiters only when they lead the line
    pub dedent_leading_delims_only: bool,
    /// Per-environment indentation widths in spaces
    #[serde(serialize_with = "serialize_env_indents")]
    pub env_indents: BTreeMap<String, u8>,
    /// Allow line wrapping inside inline `$...$` math spans
    pub wrap_inline_math: bool,
    /// Environments whose body lines are not wrapped
    pub no_wrap_envs: Vec<String>,
    /// List of files to be formatted
    pub files: Vec<PathBuf>,
    /// Recursive search for files
    pub recursive: bool,
    /// Print arguments and exit
    #[serde(skip)]
    pub arguments: bool,
}

/// Display the config path in `--args` output
// serde requires a reference to the field.
#[allow(clippy::ref_option)]
fn serialize_config<S: Serializer>(
    config: &Option<PathBuf>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match config {
        None => serializer.serialize_str("None"),
        Some(c) => serializer.serialize_str(&c.display().to_string()),
    }
}

/// Display the verbosity in lowercase in `--args` output
// serde requires a reference to the field.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn serialize_verbosity<S: Serializer>(
    verbosity: &LevelFilter,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&verbosity.to_string().to_lowercase())
}

/// Display each command block on one line in `--args` output
fn serialize_command_blocks<S: Serializer>(
    blocks: &[Vec<String>],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let lines: Vec<String> = blocks.iter().map(|b| b.join(" ")).collect();
    lines.serialize(serializer)
}

/// Display per-environment indent widths as `env=width` entries in `--args`
fn serialize_env_indents<S: Serializer>(
    env_indents: &BTreeMap<String, u8>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let entries: Vec<String> = env_indents
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    entries.serialize(serializer)
}

/// Arguments using Options to track CLI/config file/default values
///
/// Both the CLI and config files are read directly into this struct.
/// Fields marked `arg(skip)` cannot be set from the CLI, and fields marked
/// `serde(skip)` cannot be set from a config file. Unknown config keys are
/// ignored. The order of the fields sets the order of the CLI options.
///
/// CLI flags use `num_args = 0` with `default_missing_value` rather than
/// `ArgAction::SetTrue`, so that an absent flag is `None` rather than
/// `Some(false)` and does not override the config file.
#[derive(Clone, Debug, Default, Deserialize, Parser)]
#[serde(rename_all = "kebab-case")]
#[command(
    name = "tex-fmt",
    author = "William George Underwood, wg.underwood13@gmail.com",
    about = clap::crate_description!(),
    long_about = None,
    version = clap::crate_version!(),
    before_help = concat!("tex-fmt ", clap::crate_version!()),
)]
#[allow(clippy::missing_docs_in_private_items)]
pub struct OptionArgs {
    #[arg(
        short,
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Check formatting, do not modify files"
    )]
    pub check: Option<bool>,
    #[arg(
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Show diff of changes, do not modify files"
    )]
    pub diff: Option<bool>,
    #[arg(
        short,
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Print to stdout, do not modify files"
    )]
    pub print: Option<bool>,
    #[arg(
        short,
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Format files and return non-zero exit code if files are modified"
    )]
    pub fail_on_change: Option<bool>,
    #[arg(
        id = "nowrap",
        short = 'n',
        long = "nowrap",
        num_args = 0,
        default_missing_value = "false",
        help = "Do not wrap long lines"
    )]
    pub wrap: Option<bool>,
    #[arg(
        short = 'l',
        long,
        value_name = "N",
        help = format!("Line length for wrapping [default: {DEFAULT_WRAPLEN}]")
    )]
    pub wraplen: Option<usize>,
    #[arg(skip)]
    pub wrapmin: Option<usize>,
    #[arg(
        short,
        long,
        value_name = "N",
        help = format!(
            "Number of characters to use as tab size [default: {DEFAULT_TABSIZE}]"
        )
    )]
    pub tabsize: Option<u8>,
    #[arg(
        id = "usetabs",
        long = "usetabs",
        num_args = 0,
        default_missing_value = "tab",
        value_enum,
        help = "Use tabs instead of spaces for indentation"
    )]
    pub tabchar: Option<TabChar>,
    #[arg(
        short,
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Process stdin as a single file, output to stdout"
    )]
    pub stdin: Option<bool>,
    #[serde(skip)]
    #[arg(long, value_name = "PATH", help = "Path to config file")]
    pub config: Option<PathBuf>,
    #[serde(skip)]
    #[arg(
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Do not read any config file"
    )]
    pub noconfig: Option<bool>,
    #[serde(default)]
    #[arg(skip)]
    pub lists: Vec<String>,
    #[serde(default)]
    #[arg(skip)]
    pub verbatims: Vec<String>,
    #[serde(default)]
    #[arg(skip)]
    pub no_indent_envs: Vec<String>,
    #[serde(default)]
    #[arg(skip)]
    pub tables: Vec<String>,
    #[serde(default)]
    #[arg(skip)]
    pub math: Vec<String>,
    #[serde(default)]
    #[arg(skip)]
    pub wrap_chars: Vec<char>,
    #[arg(skip)]
    pub indent_delims: Option<Vec<char>>,
    #[arg(skip)]
    pub soft_delims: Option<Vec<char>>,
    #[serde(default, deserialize_with = "deserialize_command_blocks")]
    #[arg(skip)]
    pub command_blocks: Option<Vec<Vec<String>>>,
    #[serde(skip)]
    #[arg(
        short,
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Show info messages"
    )]
    pub verbose: Option<bool>,
    #[serde(skip)]
    #[arg(
        short,
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Hide warning messages"
    )]
    pub quiet: Option<bool>,
    #[serde(skip)]
    #[arg(
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Show trace messages"
    )]
    pub trace: Option<bool>,
    #[serde(skip)]
    #[arg(
        long,
        value_name = "SHELL",
        help = "Generate shell completion script"
    )]
    pub completion: Option<Shell>,
    #[serde(skip)]
    #[arg(
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Generate man page"
    )]
    pub man: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_verbosity")]
    #[arg(skip)]
    pub verbosity: Option<LevelFilter>,
    #[serde(skip)]
    #[arg(
        id = "args",
        long = "args",
        num_args = 0,
        default_missing_value = "true",
        help = "Print arguments passed to tex-fmt and exit"
    )]
    pub arguments: Option<bool>,
    #[serde(skip)]
    #[arg(value_name = "files", help = "List of files to be formatted")]
    pub files: Vec<PathBuf>,
    #[serde(skip)]
    #[arg(
        short,
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Recursively search for files to format"
    )]
    pub recursive: Option<bool>,
    #[arg(
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Format tables"
    )]
    pub format_tables: Option<bool>,
    #[arg(skip)]
    pub table_style: Option<TableStyle>,
    #[arg(
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Format mathematics"
    )]
    pub format_math: Option<bool>,
    #[arg(
        long,
        num_args = 0,
        default_missing_value = "true",
        help = "Indent the contents of sections"
    )]
    pub indent_sections: Option<bool>,
    #[arg(skip)]
    pub split_after_begin: Option<bool>,
    #[arg(skip)]
    pub indent_items: Option<bool>,
    #[arg(skip)]
    pub brace_indent: Option<u8>,
    #[arg(skip)]
    pub dedent_leading_delims_only: Option<bool>,
    #[arg(skip)]
    pub env_indents: Option<BTreeMap<String, u8>>,
    #[arg(skip)]
    pub wrap_inline_math: Option<bool>,
    #[serde(default)]
    #[arg(skip)]
    pub no_wrap_envs: Vec<String>,
}

/// Read `command-blocks` from a config file: an array of blocks, each an
/// array of command names (opening, middle and closing), with or without a
/// backslash
fn deserialize_command_blocks<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<Vec<String>>>, D::Error> {
    let raw: Vec<Vec<String>> = Vec::deserialize(deserializer)?;
    let blocks = raw
        .into_iter()
        .map(|block| {
            let names = block
                .into_iter()
                .map(|s| {
                    let s = s.strip_prefix('\\').unwrap_or(&s);
                    if s.is_empty()
                        || !s.chars().all(|c| c.is_ascii_alphabetic())
                    {
                        return Err(serde::de::Error::custom(format!(
                            "{s:?} is not a command name"
                        )));
                    }
                    Ok(s.to_owned())
                })
                .collect::<Result<Vec<String>, D::Error>>()?;
            if names.len() < 2 {
                return Err(serde::de::Error::custom(
                    "each block needs an opening and a closing command",
                ));
            }
            Ok(names)
        })
        .collect::<Result<Vec<Vec<String>>, D::Error>>()?;
    check_block_roles(&blocks).map_err(serde::de::Error::custom)?;
    Ok(Some(blocks))
}

/// Each command must have one role (opening, middle or closing) in all
/// blocks; a closing command may end several blocks, as `\EndFor` ends
/// both `\For` and `\ForAll`
fn check_block_roles(blocks: &[Vec<String>]) -> Result<(), String> {
    let mut roles: Vec<(&str, &str)> = vec![];
    for block in blocks {
        let last = block.len() - 1;
        for (i, name) in block.iter().enumerate() {
            let role = match i {
                0 => "an opening",
                i if i == last => "a closing",
                _ => "a middle",
            };
            if block[..i].contains(name) {
                return Err(format!("\\{name} appears twice in one block"));
            }
            match roles.iter().find(|(n, _)| n == name) {
                Some((_, r)) if *r != role => {
                    return Err(format!(
                        "\\{name} is both {r} and {role} command"
                    ));
                }
                Some(_) => {}
                None => roles.push((name, role)),
            }
        }
    }
    Ok(())
}

/// Read a verbosity level from a config file, allowing aliases
fn deserialize_verbosity<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<LevelFilter>, D::Error> {
    let level = String::deserialize(deserializer)?;
    match level.as_str() {
        "error" | "quiet" => Ok(Some(LevelFilter::Error)),
        "warn" => Ok(Some(LevelFilter::Warn)),
        "info" | "verbose" => Ok(Some(LevelFilter::Info)),
        "trace" => Ok(Some(LevelFilter::Trace)),
        _ => Err(serde::de::Error::unknown_variant(
            &level,
            &["error", "quiet", "warn", "info", "verbose", "trace"],
        )),
    }
}

/// Character to use for indentation
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum TabChar {
    Tab,
    Space,
}

/// Formatting style for table environments
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TableStyle {
    /// Align ampersands into columns
    Align,
    /// Place each cell (`&`), row break (`\\`) and rule on its own line
    Vertical,
}

impl OptionArgs {
    /// Fill in arguments not yet set from `other`, which has lower priority.
    /// Every field must be listed, so that new fields cannot be forgotten.
    pub fn merge(&mut self, other: Self) {
        macro_rules! merge_fields {
            (
                $this:ident, $other:ident,
                fill: [$($fill:ident),* $(,)?],
                append: [$($append:ident),* $(,)?],
                replace_if_empty: [$($replace:ident),* $(,)?],
                skip: [$($skip:ident),* $(,)?] $(,)?
            ) => {
                // A compile error here means a field is missing from the
                // lists in the `merge_fields!` call below.
                let Self {
                    $($fill,)* $($append,)* $($replace,)* $($skip: _,)*
                } = $other;
                $($this.$fill = $this.$fill.take().or($fill);)*
                $($this.$append.extend($append);)*
                $(if $this.$replace.is_empty() {
                    $this.$replace = $replace;
                })*
            };
        }
        merge_fields!(self, other,
            fill: [check, diff, print, fail_on_change, wrap, wraplen, wrapmin,
                   tabsize, tabchar, stdin, config, noconfig, indent_delims,
                   soft_delims, command_blocks, verbosity, arguments,
                   recursive, format_tables, table_style, format_math,
                   indent_sections, split_after_begin, indent_items,
                   brace_indent, dedent_leading_delims_only, env_indents,
                   wrap_inline_math],
            append: [lists, verbatims, no_indent_envs, tables, math,
                     no_wrap_envs, files],
            replace_if_empty: [wrap_chars],
            skip: [verbose, quiet, trace, completion, man],
        );
    }

    /// Construct the default arguments, which are used for any argument not
    /// set from the CLI or a config file. Every argument which is unwrapped
    /// in [`Args::from`] must have a default here.
    #[must_use]
    pub fn defaults() -> Self {
        Self {
            check: Some(false),
            diff: Some(false),
            print: Some(false),
            fail_on_change: Some(false),
            wrap: Some(true),
            wraplen: Some(DEFAULT_WRAPLEN),
            tabsize: Some(DEFAULT_TABSIZE),
            tabchar: Some(TabChar::Space),
            stdin: Some(false),
            lists: [
                "itemize",
                "enumerate",
                "description",
                "inlineroman",
                "inventory",
            ]
            .map(String::from)
            .into(),
            verbatims: [
                "verbatim",
                "Verbatim",
                "lstlisting",
                "minted",
                "comment",
                "filecontents",
                "filecontents*",
            ]
            .map(String::from)
            .into(),
            no_indent_envs: vec!["document".to_string()],
            tables: ["tabular", "tabularx", "longtable", "xltabular"]
                .map(String::from)
                .into(),
            math: [
                "align",
                "align*",
                "aligned",
                "alignat",
                "alignat*",
                "alignedat",
                "flalign",
                "flalign*",
                "split",
                "eqnarray",
                "eqnarray*",
                "array",
                "cases",
                "matrix",
                "pmatrix",
                "bmatrix",
                "Bmatrix",
                "vmatrix",
                "Vmatrix",
                "smallmatrix",
            ]
            .map(String::from)
            .into(),
            wrap_chars: vec![' '],
            indent_delims: Some(vec!['{', '(', '[']),
            soft_delims: Some(vec![]),
            command_blocks: Some(vec![]),
            verbosity: Some(LevelFilter::Warn),
            arguments: Some(false),
            recursive: Some(false),
            format_tables: Some(false),
            table_style: Some(TableStyle::Align),
            format_math: Some(false),
            indent_sections: Some(false),
            split_after_begin: Some(false),
            indent_items: Some(true),
            brace_indent: None,
            dedent_leading_delims_only: Some(false),
            env_indents: Some(BTreeMap::new()),
            wrap_inline_math: Some(true),
            no_wrap_envs: vec![],
            ..Self::default()
        }
    }
}

/// Get all arguments from CLI, config file, and defaults, and merge them
///
/// # Errors
///
/// This function returns an error if the config file cannot be read or
/// parsed.
pub fn get_args() -> Result<Args, ConfigError> {
    // get args from CLI
    let mut args: OptionArgs = get_cli_args(None);

    // merge config_args into args
    if let Some(c) = get_config_args(get_config(&args)?)? {
        args.merge(c);
    }

    // merge default args into args
    args.merge(OptionArgs::defaults());
    Ok(Args::from(args))
}

impl Args {
    /// Construct concrete arguments from optional arguments
    ///
    /// # Panics
    ///
    /// This function panics when called on `OptionArgs` with `None` fields.
    /// However this should never happen as merging in `OptionArgs::defaults()`
    /// should overwrite any `None` fields except for `wrapmin`.
    #[must_use]
    pub fn from(args: OptionArgs) -> Self {
        // Set wrapmin
        let wraplen = args.wraplen.unwrap();
        let wrapmin = if let Some(w) = args.wrapmin {
            w.min(wraplen)
        } else if wraplen >= 50 {
            wraplen - 10
        } else {
            wraplen
        };

        Self {
            check: args.check.unwrap(),
            diff: args.diff.unwrap(),
            print: args.print.unwrap(),
            fail_on_change: args.fail_on_change.unwrap(),
            wrap: args.wrap.unwrap(),
            wraplen,
            wrapmin,
            tabsize: args.tabsize.unwrap(),
            tabchar: args.tabchar.unwrap(),
            stdin: args.stdin.unwrap(),
            config: args.config,
            lists: args.lists,
            verbatims: args.verbatims,
            no_indent_envs: args.no_indent_envs,
            tables: args.tables,
            math: args.math,
            wrap_chars: args.wrap_chars,
            indent_delims: args.indent_delims.unwrap(),
            soft_delims: args.soft_delims.unwrap(),
            command_blocks: args.command_blocks.unwrap(),
            verbosity: args.verbosity.unwrap(),
            arguments: args.arguments.unwrap(),
            files: args.files,
            recursive: args.recursive.unwrap(),
            format_tables: args.format_tables.unwrap(),
            table_style: args.table_style.unwrap(),
            format_math: args.format_math.unwrap(),
            indent_sections: args.indent_sections.unwrap(),
            split_after_begin: args.split_after_begin.unwrap(),
            indent_items: args.indent_items.unwrap(),
            brace_indent: args.brace_indent,
            dedent_leading_delims_only: args
                .dedent_leading_delims_only
                .unwrap(),
            env_indents: args.env_indents.unwrap(),
            wrap_inline_math: args.wrap_inline_math.unwrap(),
            no_wrap_envs: args.no_wrap_envs,
        }
    }

    /// Resolve conflicting arguments
    pub fn resolve(&mut self, logs: &mut Vec<Log>) -> u8 {
        let mut exit_code = 0;
        let empty_path = PathBuf::from("");

        // stdin implies print
        self.print |= self.stdin;

        // diff implies check
        self.check |= self.diff;

        // Add .tex to any pathless non-dir file
        for file in &mut self.files {
            if !file.is_dir() && file.extension().is_none() {
                file.set_extension("tex");
            }
        }

        // Recursive file search
        if self.recursive {
            let files_tmp = if self.files.is_empty() {
                vec![PathBuf::from("./")]
            } else {
                self.files.clone()
            };

            for file in &files_tmp {
                if file.is_dir() {
                    find_files(file, &mut self.files);
                }
            }

            self.files.retain(|e| e.is_file());
        }

        // Check if directory is passed without --recursive
        if !self.recursive && self.files.iter().any(|e| e.is_dir()) {
            record_file_log(
                logs,
                Level::Error,
                &empty_path,
                "A directory was passed without --recursive.",
            );
            exit_code = 1;
        }

        // Check files are passed if no --stdin or --recursive
        if !self.stdin && self.files.is_empty() {
            record_file_log(
                logs,
                Level::Error,
                &empty_path,
                "No files specified. Provide filenames, or pass --recursive or --stdin.",
            );
            exit_code = 1;
        }

        // Check no files are passed if --stdin
        if self.stdin && !self.files.is_empty() {
            record_file_log(
                logs,
                Level::Error,
                &empty_path,
                "Do not provide file name(s) when using --stdin.",
            );
            exit_code = 1;
        }

        // Only braces, parentheses and brackets can be indentation delimiters
        for c in self.indent_delims.iter().chain(&self.soft_delims) {
            if !['{', '(', '['].contains(c) {
                record_file_log(
                    logs,
                    Level::Error,
                    &empty_path,
                    &format!(
                        "Invalid delimiter {c:?} in indent-delims or soft-delims; use \"{{\", \"(\" or \"[\"."
                    ),
                );
                exit_code = 1;
            }
        }

        // Half-open intervals such as (a,b] pair a parenthesis with a
        // bracket, so these two are counted together or not at all
        for (name, delims) in [
            ("indent-delims", &self.indent_delims),
            ("soft-delims", &self.soft_delims),
        ] {
            if delims.contains(&'(') != delims.contains(&'[') {
                record_file_log(
                    logs,
                    Level::Error,
                    &empty_path,
                    &format!(
                        "{name} must contain both \"(\" and \"[\" or neither, since half-open intervals such as (a,b] mix them."
                    ),
                );
                exit_code = 1;
            }
        }

        // Remove duplicate environments and files
        self.lists.dedup();
        self.verbatims.dedup();
        self.no_indent_envs.dedup();
        self.tables.dedup();
        self.math.dedup();
        self.no_wrap_envs.dedup();
        self.wrap_chars.dedup();
        self.files.dedup();
        exit_code
    }
}

impl Default for Args {
    fn default() -> Self {
        Self::from(OptionArgs::defaults())
    }
}

/// Print a field from `Args`
fn display_arg_line(
    f: &mut fmt::Formatter,
    name: &str,
    value: &str,
) -> fmt::Result {
    let width = DISPLAY_HEADER_WIDTH;
    let name_fmt = format!("{}{}", name.bold(), ":");
    write!(f, "\n  {name_fmt:<width$} {value}")?;
    Ok(())
}

/// Display an argument field which is a list of strings
fn display_args_list(
    v: &[String],
    name: &str,
    f: &mut fmt::Formatter,
) -> fmt::Result {
    if !v.is_empty() {
        display_arg_line(f, name, &v[0])?;
        for x in &v[1..] {
            write!(
                f,
                "\n  {:<width$} {}",
                // Match the padding of the bold names in `display_arg_line`.
                "".bold().to_string(),
                x,
                width = DISPLAY_HEADER_WIDTH
            )?;
        }
    }
    Ok(())
}

/// Text of a value in `--args` output
fn display_value(value: &toml::Value) -> String {
    match value {
        toml::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

impl fmt::Display for Args {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let toml::Value::Table(table) =
            toml::Value::try_from(self).map_err(|_| fmt::Error)?
        else {
            return Err(fmt::Error);
        };
        write!(f, "{}", "tex-fmt".magenta().bold())?;
        for (name, value) in &table {
            if let toml::Value::Array(values) = value {
                let values: Vec<String> =
                    values.iter().map(display_value).collect();
                display_args_list(&values, name, f)?;
            } else {
                display_arg_line(f, name, &display_value(value))?;
            }
        }
        Ok(())
    }
}
