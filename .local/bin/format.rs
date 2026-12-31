#!/usr/bin/env rscript.sh
// Copyright (c) 2026 Witalis Domitrz <witekdomitrz@gmail.com>
// AGPL License

//# dependencies:
//# serde_json = { version = "1", features = ["preserve_order"] }

//! Format files or stdin according to the ordered table in
//! `~/.config/local/format/config.json` and `~/.config/format/config.json`.
//!
//! The table is a JSON list of entries and the first matching entry wins:
//!
//! ```json
//! [
//!   {
//!     "names": ["sh", "bash", "shellscript"],
//!     "format_command": ["shfmt", "--indent=2", "-"],
//!     "covered_files": {"suffixes": [".sh"], "files": [".xsessionrc"]}
//!   }
//! ]
//! ```
//!
//! `names` is the set of `--filetype` names the entry answers to. A file
//! matches an entry when its basename ends with one of `suffixes` or equals
//! one of `files`. A file that matches no entry is left alone, and a
//! `--filetype` that matches no entry passes its input through unchanged.

use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const USAGE: &str = "\
usage: format.rs [OPTIONS] [PATH]...

Formats each PATH in place; a directory is searched recursively. With no PATH,
or with a single PATH of `-`, reads stdin and writes the result to stdout.

Options:
      --filetype <TYPE>   format stdin as this type name from the config
      --filename <NAME>   format stdin as the file NAME would be formatted
  -h, --help              show this help

Exit status: 0 on success, 1 when a formatter failed, 127 when a formatter
could not be started, 2 for usage errors.";

/// The formatter ran and failed (non-zero exit).
const EXIT_FORMAT_FAILED: i32 = 1;
/// The formatter could not be started (missing binary, spawn error).
const EXIT_FORMATTER_UNAVAILABLE: i32 = 127;

pub(crate) mod config {
    use serde_json::Value;
    use std::fs;
    use std::io::ErrorKind;
    use std::path::Path;

    /// One row of the table: the names it answers to and the files it covers.
    pub(crate) struct Entry {
        names: Vec<String>,
        pub(crate) command: Vec<String>,
        suffixes: Vec<String>,
        files: Vec<String>,
    }

    impl Entry {
        fn matches_file(&self, basename: &str) -> bool {
            self.files.iter().any(|file| basename == file)
                || self
                    .suffixes
                    .iter()
                    .any(|suffix| basename.ends_with(suffix))
        }

        fn matches_type(&self, type_name: &str) -> bool {
            self.names.iter().any(|name| name == type_name)
        }
    }

    /// The ordered table. Lookup is a linear scan, so order is precedence.
    pub(crate) struct Config {
        entries: Vec<Entry>,
    }

    fn string_list(value: &Value, what: &str) -> Result<Vec<String>, String> {
        let array = value
            .as_array()
            .ok_or_else(|| format!("{what}: expected an array of strings"))?;
        array
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("{what}: expected an array of strings"))
            })
            .collect()
    }

    fn string_list_field(
        object: &serde_json::Map<String, Value>,
        key: &str,
        what: &str,
    ) -> Result<Vec<String>, String> {
        match object.get(key) {
            Some(value) => string_list(value, &format!("{what}.{key}")),
            None => Ok(Vec::new()),
        }
    }

    fn check_keys(
        object: &serde_json::Map<String, Value>,
        allowed: &[&str],
        what: &str,
    ) -> Result<(), String> {
        for key in object.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(format!("{what}: unknown key {key}"));
            }
        }
        Ok(())
    }

    impl Config {
        pub(crate) fn load(home: &Path) -> Result<Self, String> {
            let mut entries = Vec::new();
            for relative_path in [
                ".config/local/format/config.json",
                ".config/format/config.json",
            ] {
                let path = home.join(relative_path);
                let text = match fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(error) => return Err(format!("{}: {error}", path.display())),
                };
                let config =
                    Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))?;
                entries.extend(config.entries);
            }
            Ok(Self { entries })
        }

        pub(crate) fn parse(text: &str) -> Result<Self, String> {
            let value: Value =
                serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
            let rows = value
                .as_array()
                .ok_or_else(|| "expected a JSON list of entries".to_string())?;
            let mut entries = Vec::with_capacity(rows.len());
            for (index, row) in rows.iter().enumerate() {
                let what = format!("entry {index}");
                let object = row
                    .as_object()
                    .ok_or_else(|| format!("{what}: expected an object"))?;
                check_keys(object, &["names", "format_command", "covered_files"], &what)?;
                let names = object
                    .get("names")
                    .ok_or_else(|| format!("{what}: missing names"))
                    .and_then(|value| string_list(value, &format!("{what}.names")))?;
                if names.is_empty() {
                    return Err(format!("{what}: names must not be empty"));
                }
                let command = object
                    .get("format_command")
                    .ok_or_else(|| format!("{what}: missing format_command"))
                    .and_then(|value| string_list(value, &format!("{what}.format_command")))?;
                if command.is_empty() {
                    return Err(format!("{what}: format_command must not be empty"));
                }
                let covered_what = format!("{what}.covered_files");
                let (suffixes, files) = match object.get("covered_files") {
                    Some(value) => {
                        let covered = value
                            .as_object()
                            .ok_or_else(|| format!("{covered_what}: expected an object"))?;
                        check_keys(covered, &["suffixes", "files"], &covered_what)?;
                        (
                            string_list_field(covered, "suffixes", &covered_what)?,
                            string_list_field(covered, "files", &covered_what)?,
                        )
                    }
                    None => (Vec::new(), Vec::new()),
                };
                entries.push(Entry {
                    names,
                    command,
                    suffixes,
                    files,
                });
            }
            Ok(Self { entries })
        }

        /// The first entry covering the file's basename, if any.
        pub(crate) fn entry_for_file(&self, path: &Path) -> Option<&Entry> {
            let basename = path.file_name()?.to_str()?;
            self.entries
                .iter()
                .find(|entry| entry.matches_file(basename))
        }

        /// The first entry answering to this `--filetype` name, if any.
        pub(crate) fn entry_for_type(&self, type_name: &str) -> Option<&Entry> {
            self.entries
                .iter()
                .find(|entry| entry.matches_type(type_name))
        }
    }
}

/// What one formatter run produced.
pub(crate) struct Outcome {
    status: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Outcome {
    pub(crate) fn success(&self) -> bool {
        self.status == 0
    }
}

/// Runs the formatter command on `input`; `Err` is a failure to start it.
fn run_formatter(command: &[String], input: &[u8]) -> Result<Outcome, String> {
    let program = command
        .first()
        .ok_or_else(|| "format_command must not be empty".to_string())?;
    let mut child = Command::new(program)
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let owned = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&owned);
    });
    let output = child
        .wait_with_output()
        .map_err(|error| format!("{program}: {error}"))?;
    let _ = writer.join();
    Ok(Outcome {
        status: output.status.code().unwrap_or(-1),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

/// Formats `input` for a resolved entry, echoing it back on failure.
fn format_with_entry(entry: &config::Entry, input: &[u8], out: &mut dyn Write) -> io::Result<i32> {
    let outcome = match run_formatter(&entry.command, input) {
        Ok(outcome) => outcome,
        Err(message) => {
            eprintln!("format.rs: {message}");
            out.write_all(input)?;
            return Ok(EXIT_FORMATTER_UNAVAILABLE);
        }
    };
    if outcome.success() {
        out.write_all(&outcome.stdout)?;
        return Ok(0);
    }
    let _ = io::stderr().write_all(&outcome.stderr);
    out.write_all(input)?;
    Ok(outcome.status)
}

/// Reads all of `path`, formats it in memory and writes the result back.
/// Returns the exit status to record for this file.
fn format_file(entry: &config::Entry, path: &Path) -> io::Result<i32> {
    let input = fs::read(path)?;
    let outcome = match run_formatter(&entry.command, &input) {
        Ok(outcome) => outcome,
        Err(message) => {
            eprintln!("format.rs: {message}");
            return Ok(EXIT_FORMATTER_UNAVAILABLE);
        }
    };
    if !outcome.success() {
        let _ = io::stderr().write_all(&outcome.stderr);
        eprintln!(
            "format.rs: {}: formatter exited with status {}",
            path.display(),
            outcome.status
        );
        return Ok(EXIT_FORMAT_FAILED);
    }
    fs::write(path, outcome.stdout)?;
    Ok(0)
}

/// Appends every file under `path` to `files`, descending into real
/// directories only: like `find` without `-L`, a symlink (even to a
/// directory) is an entry, not something to walk into.
fn collect_files(path: &Path, files: &mut Vec<PathBuf>) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return; // Dangling or vanished
    };
    if metadata.file_type().is_dir() {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        children.sort();
        for child in &children {
            collect_files(child, files);
        }
    } else {
        files.push(path.to_path_buf());
    }
}

struct Args {
    filetype: Option<String>,
    filename: Option<String>,
    paths: Vec<PathBuf>,
}

impl Args {
    fn parse(argv: &[String]) -> Result<Self, String> {
        let mut parsed = Self {
            filetype: None,
            filename: None,
            paths: Vec::new(),
        };
        let mut rest = argv.iter();
        while let Some(current) = rest.next() {
            match current.as_str() {
                "-h" | "--help" => return Err(USAGE.to_string()),
                "--filetype" => parsed.filetype = Some(take_value(&mut rest, "--filetype")?),
                "--filename" => parsed.filename = Some(take_value(&mut rest, "--filename")?),
                other if other.starts_with('-') && other != "-" => {
                    return Err(format!("unknown option: {other}"));
                }
                path => parsed.paths.push(PathBuf::from(path)),
            }
        }
        parsed.validate()?;
        Ok(parsed)
    }

    fn validate(&self) -> Result<(), String> {
        if self.filetype.is_some() && self.filename.is_some() {
            return Err("--filetype and --filename are mutually exclusive".to_string());
        }
        let stdin = self.is_stdin();
        if stdin {
            if self.filetype.is_none() && self.filename.is_none() {
                return Err("stdin requires --filetype or --filename".to_string());
            }
        } else if self.filetype.is_some() || self.filename.is_some() {
            return Err("--filetype and --filename apply to stdin only".to_string());
        }
        if !stdin && self.paths.iter().any(|path| path == Path::new("-")) {
            return Err("stdin (`-`) cannot be combined with other paths".to_string());
        }
        Ok(())
    }

    fn is_stdin(&self) -> bool {
        self.paths.is_empty() || (self.paths.len() == 1 && self.paths[0] == Path::new("-"))
    }
}

fn take_value(rest: &mut std::slice::Iter<'_, String>, flag: &str) -> Result<String, String> {
    rest.next()
        .cloned()
        .ok_or_else(|| format!("{flag}: expected one argument"))
}

fn load_config() -> Result<config::Config, String> {
    let home = env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    config::Config::load(Path::new(&home))
}

fn run_stdin(args: &Args, config: &config::Config) -> io::Result<i32> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    let entry = match (&args.filetype, &args.filename) {
        (Some(filetype), None) => config.entry_for_type(filetype),
        (None, Some(filename)) => config.entry_for_file(Path::new(filename)),
        _ => None,
    };
    let mut out = io::stdout().lock();
    let Some(entry) = entry else {
        out.write_all(&input)?;
        return Ok(0);
    };
    format_with_entry(entry, &input, &mut out)
}

fn run_files(paths: &[PathBuf], config: &config::Config) -> i32 {
    let mut files = Vec::new();
    for path in paths {
        collect_files(path, &mut files);
    }
    let mut status = 0;
    for path in &files {
        // Like `format.sh`: skip dangling links and directories, but follow a
        // symlink to a file (the type comes from the given name, the bytes
        // are read and written through the link).
        let Ok(metadata) = fs::metadata(path) else {
            continue; // Dangling symlink (or vanished): nothing to do
        };
        if !metadata.is_file() || metadata.permissions().readonly() {
            continue;
        }
        let Some(entry) = config.entry_for_file(path) else {
            continue;
        };
        match format_file(entry, path) {
            Ok(code) => status = status.max(code),
            Err(error) => {
                eprintln!("format.rs: {error}");
                status = status.max(EXIT_FORMAT_FAILED);
            }
        }
    }
    status
}

fn main() -> ExitCode {
    let argv: Vec<String> = env::args().skip(1).collect();
    let parsed = match Args::parse(&argv) {
        Ok(parsed) => parsed,
        Err(message) if message.starts_with("usage:") => {
            println!("{message}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("format.rs: {message}");
            return ExitCode::from(2);
        }
    };
    let config = match load_config() {
        Ok(config) => config,
        Err(message) => {
            eprintln!("format.rs: {message}");
            return ExitCode::FAILURE;
        }
    };
    let result = if parsed.is_stdin() {
        run_stdin(&parsed, &config)
    } else {
        Ok(run_files(&parsed.paths, &config))
    };
    match result {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("format.rs: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::config::Config;
    use super::{run_formatter, Args};
    use std::path::{Path, PathBuf};

    const TEST_CONFIG: &str = r#"[
        {"names": ["sorted_json"], "format_command": ["cat"],
         "covered_files": {"suffixes": [".sorted.json"]}},
        {"names": ["json", "jsonc"], "format_command": ["cat"],
         "covered_files": {"suffixes": [".json"]}},
        {"names": ["sh", "bash", "shellscript"], "format_command": ["tr", "a-z", "A-Z"],
         "covered_files": {"suffixes": [".sh"], "files": [".xsessionrc"]}}
    ]"#;

    #[test]
    fn parses_config_and_matches_in_list_order() {
        let config = Config::parse(TEST_CONFIG).expect("parses");
        let entry = config
            .entry_for_file(Path::new("settings.sorted.json"))
            .expect("matches sorted first");
        assert_eq!(entry.command, ["cat"]);
        let entry = config
            .entry_for_file(Path::new("settings.json"))
            .expect("matches json");
        assert_eq!(entry.command, ["cat"]);
        let entry = config
            .entry_for_file(Path::new(".xsessionrc"))
            .expect("matches by name");
        assert_eq!(entry.command, ["tr", "a-z", "A-Z"]);
        let entry = config
            .entry_for_file(Path::new("script.sh"))
            .expect("matches by suffix");
        assert_eq!(entry.command, ["tr", "a-z", "A-Z"]);
        assert!(config.entry_for_file(Path::new("README.md")).is_none());
        // Names are equal; any of them resolves to the same entry.
        for name in ["sh", "bash", "shellscript"] {
            assert_eq!(
                config.entry_for_type(name).expect("matches").command[0],
                "tr"
            );
        }
        assert!(config.entry_for_type("rust").is_none());
    }

    #[test]
    fn rejects_malformed_configs() {
        for bad in [
            "{}",
            r#"[{"names": [], "format_command": ["cat"]}]"#,
            r#"[{"names": ["sh"]}]"#,
            r#"[{"names": ["sh"], "format_command": []}]"#,
            r#"[{"names": ["sh"], "format_command": ["cat"], "bogus": 1}]"#,
            r#"[{"names": ["sh"], "format_command": ["cat"], "covered_files": {"nope": []}}]"#,
            r#"[{"names": ["sh"], "format_command": "cat"}]"#,
        ] {
            assert!(Config::parse(bad).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn parses_arguments() {
        let parse = |argv: &[&str]| {
            let argv: Vec<String> = argv.iter().map(|arg| (*arg).to_string()).collect();
            Args::parse(&argv)
        };
        assert!(parse(&[]).is_err());
        let args = parse(&["--filetype", "sh"]).expect("parses");
        assert_eq!(args.filetype.as_deref(), Some("sh"));
        assert!(args.is_stdin());
        let args = parse(&["--filename", "a.sh"]).expect("parses");
        assert_eq!(args.filename.as_deref(), Some("a.sh"));
        assert!(args.is_stdin());
        let args = parse(&["--filetype", "sh", "-"]).expect("parses");
        assert!(args.is_stdin());
        let args = parse(&["a", "b"]).expect("parses");
        assert_eq!(args.paths, [PathBuf::from("a"), PathBuf::from("b")]);
        assert!(!args.is_stdin());

        assert!(parse(&["--filetype", "sh", "a"]).is_err());
        assert!(parse(&["--filetype", "sh", "--filename", "a"]).is_err());
        assert!(parse(&["--filetype"]).is_err());
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["-", "a"]).is_err());
    }

    #[test]
    fn collect_files_descends_real_dirs_but_not_symlinked_ones() {
        let dir = std::env::temp_dir().join(format!("format-rs-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).expect("mkdir");
        std::fs::write(dir.join("a/b/file.txt"), "x").expect("write");
        std::fs::write(dir.join("top.txt"), "x").expect("write");
        std::os::unix::fs::symlink("a", dir.join("link-to-dir")).expect("symlink");
        let mut files = Vec::new();
        super::collect_files(&dir, &mut files);
        let names: Vec<String> = files
            .iter()
            .map(|path| {
                path.strip_prefix(&dir)
                    .expect("under dir")
                    .display()
                    .to_string()
            })
            .collect();
        assert_eq!(
            names,
            ["a/b/file.txt", "link-to-dir", "top.txt"],
            "a real dir is descended, a symlinked dir is an entry, not a walk"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn runs_a_formatter_on_stdin() {
        let command: Vec<String> = ["tr", "a-z", "A-Z"]
            .iter()
            .map(|part| (*part).to_string())
            .collect();
        let outcome = run_formatter(&command, b"hi\n").expect("runs");
        assert_eq!(outcome.status, 0);
        assert_eq!(String::from_utf8(outcome.stdout).expect("utf8"), "HI\n");

        let failing: Vec<String> = ["sh", "-c", "exit 3"]
            .iter()
            .map(|part| (*part).to_string())
            .collect();
        let outcome = run_formatter(&failing, b"").expect("runs");
        assert_eq!(outcome.status, 3);

        let missing: Vec<String> = ["definitely-missing-binary-xyz"]
            .iter()
            .map(|part| (*part).to_string())
            .collect();
        assert!(run_formatter(&missing, b"").is_err());
    }
}
