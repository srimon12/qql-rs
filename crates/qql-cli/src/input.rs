//! Shared CLI input resolution: a positional argument that may be an inline
//! QQL statement, a path to a `.qql` file, or `-` for stdin.
//!
//! `run`, `explain`, `check`, and `lint` all accept the same shapes, so the
//! file-vs-query heuristic lives here once.

use std::io::Read;
use std::path::Path;

use crate::output::UsageError;

/// Where a positional QQL argument comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QuerySource<'a> {
    /// The argument is the statement text itself.
    Inline(&'a str),
    /// The argument names an existing (or path-shaped) file.
    File(&'a Path),
    /// `-`: read the statement text from stdin.
    Stdin,
}

/// Whether `arg` is shaped like a path rather than a statement: it ends in
/// `.qql`, or contains a path separator and no whitespace or newline.
pub(crate) fn looks_like_path(arg: &str) -> bool {
    !arg.contains('\n')
        && (arg.ends_with(".qql")
            || ((arg.contains('/') || arg.contains('\\')) && !arg.contains(char::is_whitespace)))
}

/// Classify a positional argument. Existing files always win; a path-shaped
/// argument that does not exist still resolves to `File` so the read fails
/// with "no such file" instead of misparsing a typo as QQL.
pub(crate) fn classify(arg: &str) -> QuerySource<'_> {
    if arg == "-" {
        return QuerySource::Stdin;
    }
    let path = Path::new(arg);
    if (!arg.contains('\n') && path.is_file()) || looks_like_path(arg) {
        QuerySource::File(path)
    } else {
        QuerySource::Inline(arg)
    }
}

/// Resolve `arg` to statement text plus a display label (`<inline>`,
/// `<stdin>`, or the path).
pub(crate) fn read_query(arg: &str) -> Result<(String, String), Box<dyn std::error::Error>> {
    match classify(arg) {
        QuerySource::Inline(text) => Ok((text.to_string(), "<inline>".to_string())),
        QuerySource::File(path) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| UsageError::new(format!("cannot read '{}': {e}", path.display())))?;
            Ok((text, path.display().to_string()))
        }
        QuerySource::Stdin => Ok((read_stdin()?, "<stdin>".to_string())),
    }
}

/// Read all of stdin as UTF-8.
pub(crate) fn read_stdin() -> Result<String, Box<dyn std::error::Error>> {
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| format!("cannot read stdin: {e}"))?;
    Ok(buf)
}

/// Write `contents` to `path` atomically: a sibling temp file is written,
/// flushed, and renamed over the target, so a crash never leaves a truncated
/// file behind.
pub(crate) fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "qql".to_string());
    let tmp = dir.join(format!(".{name}.qql-tmp-{}", std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        // Keep the original file's permissions when replacing it.
        if let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&tmp, meta.permissions())?;
        }
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_inline_file_and_stdin() {
        assert_eq!(classify("-"), QuerySource::Stdin);
        assert_eq!(
            classify("QUERY [0.1] FROM docs LIMIT 1"),
            QuerySource::Inline("QUERY [0.1] FROM docs LIMIT 1")
        );
        assert_eq!(
            classify("missing/dir/q.qql"),
            QuerySource::File(Path::new("missing/dir/q.qql"))
        );
        assert_eq!(classify("q.qql"), QuerySource::File(Path::new("q.qql")));
        // A statement containing '/' and whitespace stays inline.
        assert!(matches!(
            classify("QUERY 'a/b' FROM docs"),
            QuerySource::Inline(_)
        ));
        // Multi-line input is never a path.
        assert!(matches!(
            classify("SHOW\nCOLLECTIONS;/x"),
            QuerySource::Inline(_)
        ));
    }

    #[test]
    fn missing_path_shaped_arg_is_a_usage_error() {
        let err = read_query("./definitely-missing-qql-input.qql").unwrap_err();
        assert!(err.is::<UsageError>(), "{err}");
    }

    #[test]
    fn write_atomic_replaces_contents_without_leftovers() {
        let dir = std::env::temp_dir().join(format!("qql-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.qql");
        std::fs::write(&path, "old").unwrap();
        write_atomic(&path, "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains("qql-tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
