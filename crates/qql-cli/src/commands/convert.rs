//! `qql convert` and `qql fmt`.

use crate::output::UsageError;

/// Maximum curl `@file` body size read by the CLI (64 MiB).
const MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;

/// Read a curl `@file` body, rejecting directories, pipes, devices, and
/// oversized files. Paths resolve against the process working directory.
fn read_body(body_path: &str) -> Result<String, String> {
    let meta = std::fs::metadata(body_path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".to_string());
    }
    if meta.len() > MAX_BODY_BYTES {
        return Err(format!(
            "file is too large ({} bytes, limit {MAX_BODY_BYTES})",
            meta.len()
        ));
    }
    std::fs::read_to_string(body_path).map_err(|e| e.to_string())
}

/// Parse repeatable `--var KEY=VALUE` flags. A later value for the same key
/// replaces an earlier one.
pub(crate) fn parse_convert_vars(
    raw: &[String],
) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let mut vars: Vec<(String, String)> = Vec::new();
    for item in raw {
        let Some((key, value)) = item.split_once('=') else {
            return Err(UsageError::boxed(format!(
                "--var expects KEY=VALUE, got `{item}`"
            )));
        };
        if key.is_empty() {
            return Err(UsageError::boxed(format!(
                "--var expects a non-empty key, got `{item}`"
            )));
        }
        match vars.iter_mut().find(|(name, _)| name == key) {
            Some((_, slot)) => *slot = value.to_string(),
            None => vars.push((key.to_string(), value.to_string())),
        }
    }
    Ok(vars)
}

/// Options for [`handle_convert`].
#[derive(Debug, Default)]
pub struct ConvertArgs<'a> {
    /// Input file; stdin when `None` or `-`.
    pub path: Option<&'a str>,
    /// Collection for bare bodies.
    pub collection: Option<&'a str>,
    /// `--var KEY=VALUE` substitutions.
    pub vars: &'a [(String, String)],
    /// `--out`: write the QQL here (atomically) instead of stdout.
    pub out: Option<&'a std::path::Path>,
    /// `--check`: convert without writing. With `--out`, fail when the
    /// existing file differs from the fresh conversion (CI drift check).
    pub check: bool,
}

pub fn handle_convert(args: ConvertArgs<'_>) -> Result<(), Box<dyn std::error::Error>> {
    let input = match args.path {
        Some(p) if p != "-" => std::fs::read_to_string(p)
            .map_err(|e| UsageError::new(format!("cannot read file '{p}': {e}")))?,
        _ => crate::input::read_stdin()?,
    };

    let input = input.trim();
    if input.is_empty() {
        return Err(UsageError::boxed("no input provided"));
    }

    let read_file = read_body;
    let options = qql_convert::ConvertOptions::new()
        .with_vars(args.vars)
        .with_read_file(&read_file);
    let statements = qql_convert::convert_with(input, args.collection, &options)?;

    // `format_stmt` renders no terminator; the CLI prints canonical QQL, so
    // each statement gets its `;` back (and `qql fmt --check` passes).
    let rendered: String = statements.iter().map(|s| format!("{s};\n")).collect();

    match (args.out, args.check) {
        (None, false) => print!("{rendered}"),
        (None, true) => {
            eprintln!("convert: {} statement(s) convert cleanly", statements.len());
        }
        (Some(out), false) => crate::input::write_atomic(out, &rendered)
            .map_err(|e| format!("cannot write '{}': {e}", out.display()))?,
        (Some(out), true) => {
            let existing = std::fs::read_to_string(out).unwrap_or_default();
            if existing != rendered {
                return Err(format!(
                    "{} is out of date with its conversion (run `qql convert --out {}` to refresh)",
                    out.display(),
                    out.display()
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Whether `source` is already canonical.
///
/// `format()` always terminates with a newline; a file without one is still
/// canonical, so only trailing whitespace is ignored on both sides.
pub(crate) fn source_is_canonical(source: &str, formatted: &str) -> bool {
    source.trim_end() == formatted.trim_end()
}

/// Format QQL source into canonical form.
///
/// Reads from `path` (or stdin when `None` / `-`). In `check` mode the
/// formatted output is compared against the input and a non-zero exit
/// indicates the source is not formatted. With `write` the formatted output
/// replaces the file atomically (temp file + rename); `--write` with stdin is
/// a usage error. Otherwise the output is printed to stdout.
pub fn handle_fmt(
    path: Option<&str>,
    check: bool,
    write: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let path = path.filter(|p| *p != "-");
    if write && path.is_none() {
        return Err(UsageError::boxed(
            "--write needs a file path; stdin input is printed to stdout (drop --write)",
        ));
    }
    let input = match path {
        Some(p) => std::fs::read_to_string(p)
            .map_err(|e| UsageError::new(format!("cannot read file '{p}': {e}")))?,
        None => crate::input::read_stdin()?,
    };

    let formatted = qql_core::fmt::format(&input)?;

    if check {
        if !source_is_canonical(&input, &formatted) {
            let target = path.unwrap_or("<stdin>");
            return Err(format!("{} is not formatted (run `qql fmt` to fix)", target).into());
        }
        return Ok(());
    }

    if write && let Some(p) = path {
        if input != formatted {
            crate::input::write_atomic(std::path::Path::new(p), &formatted)
                .map_err(|e| format!("cannot write '{p}': {e}"))?;
        }
        return Ok(());
    }

    print!("{}", formatted);
    Ok(())
}
