//! Tests for reading arguments from the CLI and config files.

use crate::args::{Args, OptionArgs, TabChar, TableStyle};
use crate::cli::{get_cli_args, get_cli_command};
use crate::config::get_config_args;
use clap_complete::{generate, Shell};
use clap_mangen::Man;
use log::LevelFilter;
use std::fs;
use std::path::PathBuf;

fn cli(argv: &[&str]) -> OptionArgs {
    let argv = std::iter::once("tex-fmt").chain(argv.iter().copied());
    get_cli_args(Some(get_cli_command().try_get_matches_from(argv).unwrap()))
}

fn config(text: &str) -> OptionArgs {
    let path = PathBuf::from("tex-fmt.toml");
    get_config_args(Some((path, text.to_string())))
        .unwrap()
        .unwrap()
}

fn merged(argv: &[&str], text: &str) -> Args {
    let mut option_args = cli(argv);
    option_args.merge(config(text));
    option_args.merge(OptionArgs::defaults());
    Args::from(option_args)
}

#[test]
fn merging() {
    // Absent flags do not override the config file
    let args = merged(&[], "check = true\nwrap = false\ntabchar = \"tab\"");
    assert!(args.check);
    assert!(!args.wrap);
    assert_eq!(args.tabchar, TabChar::Tab);

    // The CLI overrides the config file
    let args = merged(
        &["-l", "100", "-n", "--usetabs"],
        "wraplen = 60\nwrap = true\ntabchar = \"space\"",
    );
    assert_eq!(args.wraplen, 100);
    assert!(!args.wrap);
    assert_eq!(args.tabchar, TabChar::Tab);

    // Defaults fill anything not set
    let args = merged(&[], "");
    assert!(args.wrap);
    assert_eq!(args.wraplen, 80);
    assert_eq!(args.wrapmin, 70);
    assert_eq!(args.tabsize, 2);
    assert_eq!(args.tabchar, TabChar::Space);
    assert_eq!(args.verbosity, LevelFilter::Warn);
    assert_eq!(args.wrap_chars, vec![' ']);

    // Config lists add to the defaults, except wrap-chars which replaces them
    let args = merged(&[], "lists = [\"mylist\"]\nwrap-chars = [\"。\"]");
    assert_eq!(args.lists[0], "mylist");
    assert!(args.lists.contains(&"itemize".to_string()));
    assert_eq!(args.wrap_chars, vec!['。']);

    // Diff implies check, from the CLI or a config file
    for mut args in [merged(&["--diff"], ""), merged(&[], "diff = true")] {
        args.resolve(&mut Vec::new());
        assert!(args.diff && args.check);
    }
}

#[test]
fn parsing() {
    // Verbosity flags and config aliases
    let verbosity = |argv: &[&str]| cli(argv).verbosity;
    assert_eq!(verbosity(&[]), None);
    assert_eq!(verbosity(&["-q"]), Some(LevelFilter::Error));
    assert_eq!(verbosity(&["-v", "-q"]), Some(LevelFilter::Info));
    assert_eq!(verbosity(&["-v", "--trace"]), Some(LevelFilter::Trace));
    let verbosity = |text: &str| config(text).verbosity;
    assert_eq!(verbosity("verbosity = \"quiet\""), Some(LevelFilter::Error));
    assert_eq!(
        verbosity("verbosity = \"verbose\""),
        Some(LevelFilter::Info)
    );

    // Config-only and CLI-only keys, and the config path
    let args = config("recursive = true\nfiles = [\"a.tex\"]\nwrapmin = 50");
    assert_eq!(args.recursive, None);
    assert_eq!(args.files, Vec::<PathBuf>::new());
    assert_eq!(args.wrapmin, Some(50));
    assert_eq!(args.config, Some(PathBuf::from("tex-fmt.toml")));
    assert!(get_cli_command()
        .try_get_matches_from(["tex-fmt", "--wrapmin", "50"])
        .is_err());

    // Malformed config values are errors
    for text in [
        "lists = \"myitemize\"",
        "lists = [1, \"myitemize\"]",
        "verbosity = \"loud\"",
        "tabchar = \"x\"",
        "wrap-chars = [\"ab\"]",
        "wraplen = -1",
        "check = \"yes\"",
        "check = ",
    ] {
        let result = std::panic::catch_unwind(|| config(text));
        assert!(result.is_err(), "{text} should be an error");
    }
}

#[test]
fn generated_output() {
    // The --args output lists options
    colored::control::set_override(false);
    let output = merged(&["-p", "a.tex"], "").to_string();
    assert!(output.contains("print:                   true"));
    assert!(output.contains("fail-on-change:          false"));
    assert!(output.contains("config:                  tex-fmt.toml"));
    assert!(output.contains("verbosity:               warn"));
    assert!(output.contains("recursive:               false"));
    assert!(output.contains("files:                   a.tex"));
    assert!(!output.contains("arguments"));

    // Completions and man page are up to date
    let shells = [
        (Shell::Bash, "completion/tex-fmt.bash"),
        (Shell::Zsh, "completion/_tex-fmt"),
        (Shell::Fish, "completion/tex-fmt.fish"),
        (Shell::Elvish, "completion/tex-fmt.elv"),
        (Shell::PowerShell, "completion/_tex-fmt.ps1"),
    ];
    for (shell, path) in shells {
        let mut actual = Vec::new();
        generate(shell, &mut get_cli_command(), "tex-fmt", &mut actual);
        let expected = fs::read(path).unwrap();
        assert!(
            actual == expected,
            "{path} is out of date; run just generate"
        );
    }
    let mut actual = Vec::new();
    Man::new(get_cli_command()).render(&mut actual).unwrap();
    let expected = fs::read("man/tex-fmt.1").unwrap();
    assert!(
        actual == expected,
        "man/tex-fmt.1 is out of date; run just generate"
    );
}

#[test]
fn command_blocks_reject_bad_blocks() {
    for (toml, expected) in [
        ("command-blocks = \"If\"\n", "invalid type"),
        ("command-blocks = [[\"If\"]]\n", "opening and a closing"),
        ("command-blocks = [[\"If\", \"End If\"]]\n", "not a command name"),
        ("command-blocks = [[\"If\", \"If\"]]\n", "twice in one block"),
        (
            "command-blocks = [[\"If\", \"Else\", \"EndIf\"], [\"Else\", \"X\"]]\n",
            "both a middle and an opening",
        ),
    ] {
        let (_, message) =
            get_config_args(Some((PathBuf::from("tex-fmt.toml"), toml.into())))
                .unwrap_err();
        assert!(message.contains(expected), "{toml}: {message}");
    }
}

#[test]
fn command_blocks_accept_a_shared_closer() {
    let args = config(
        "command-blocks = [[\"\\\\For\", \"EndFor\"], [\"ForAll\", \"EndFor\"]]\n",
    );
    assert_eq!(
        args.command_blocks,
        Some(vec![
            vec!["For".to_string(), "EndFor".to_string()],
            vec!["ForAll".to_string(), "EndFor".to_string()],
        ])
    );
}

#[test]
fn delim_options_validation() {
    // Invalid delimiter character in indent-delims or soft-delims
    for toml in ["indent-delims = [\"<\"]\n", "soft-delims = [\"}\"]\n"] {
        let mut args = merged(&["a.tex"], toml);
        let mut logs = Vec::new();
        assert_eq!(args.resolve(&mut logs), 1, "{toml}");
        assert!(logs.iter().any(|l| l.message.contains("Invalid delimiter")));
    }

    // "(" and "[" must be specified together or neither
    for toml in [
        "indent-delims = [\"{\", \"(\"]\n",
        "soft-delims = [\"[\"]\n",
    ] {
        let mut args = merged(&["a.tex"], toml);
        let mut logs = Vec::new();
        assert_eq!(args.resolve(&mut logs), 1, "{toml}");
        assert!(logs
            .iter()
            .any(|l| l.message.contains("both \"(\" and \"[\"")));
    }
}

#[test]
fn auctex_style_options() {
    let toml = "\
        table-style = \"vertical\"\n\
        indent-items = false\n\
        brace-indent = 3\n\
        dedent-leading-delims-only = true\n\
        env-indents = { array = 2, cases = 2 }\n\
        wrap-inline-math = false\n\
        no-wrap-envs = [\"resulttable\"]\n";
    let args = merged(&["a.tex"], toml);
    assert_eq!(args.table_style, TableStyle::Vertical);
    assert!(!args.indent_items);
    assert_eq!(args.brace_indent, Some(3));
    assert!(args.dedent_leading_delims_only);
    assert_eq!(args.env_indents.get("array"), Some(&2));
    assert_eq!(args.env_indents.get("cases"), Some(&2));
    assert!(!args.wrap_inline_math);
    assert_eq!(args.no_wrap_envs, vec!["resulttable"]);

    // Defaults preserve upstream behaviour
    let defaults = merged(&["a.tex"], "");
    assert_eq!(defaults.table_style, TableStyle::Align);
    assert!(defaults.indent_items);
    assert_eq!(defaults.brace_indent, None);
    assert!(!defaults.dedent_leading_delims_only);
    assert!(defaults.env_indents.is_empty());
    assert!(defaults.wrap_inline_math);
    assert_eq!(defaults.no_wrap_envs, [] as [String; 0]);

    // --args displays the configured values
    colored::control::set_override(false);
    let output = args.to_string();
    assert!(
        output.contains("table-style:             vertical"),
        "{output}"
    );
    assert!(
        output.contains("indent-items:            false"),
        "{output}"
    );
    assert!(output.contains("brace-indent:            3"), "{output}");
    assert!(
        output.contains("dedent-leading-delims-only: true"),
        "{output}"
    );
    assert!(output.contains("array=2"), "{output}");
    assert!(output.contains("cases=2"), "{output}");
    assert!(
        output.contains("wrap-inline-math:        false"),
        "{output}"
    );
    assert!(
        output.contains("no-wrap-envs:            resulttable"),
        "{output}"
    );
}
