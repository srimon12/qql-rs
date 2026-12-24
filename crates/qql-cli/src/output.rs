//! Typed CLI output: JSON response shapes, the `--json` error envelope, exit
//! codes, and colored status lines.

use std::fmt;

/// Process exit codes. Clap already exits with `USAGE` for argument errors.
pub mod exit {
    /// Runtime failure: backend, I/O, a failed statement or check.
    pub const RUNTIME: u8 = 1;
    /// Usage / validation failure: bad flags, params, or input shape.
    pub const USAGE: u8 = 2;
}

/// A usage or validation error (exit code 2, `"kind": "usage"` in JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(String);

impl UsageError {
    /// Build a usage error from a message.
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    /// Boxed, for `Result<_, Box<dyn Error>>` returns.
    pub fn boxed(message: impl Into<String>) -> Box<dyn std::error::Error> {
        Box::new(Self::new(message))
    }
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

/// A runtime failure whose full report was already printed (stdout carries
/// the JSON report with `"ok": false`). With `--json` no second envelope is
/// printed, so stdout stays exactly one JSON document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedFailure(String);

impl ReportedFailure {
    /// Boxed, for `Result<_, Box<dyn Error>>` returns.
    pub fn boxed(message: impl Into<String>) -> Box<dyn std::error::Error> {
        Box::new(Self(message.into()))
    }
}

impl fmt::Display for ReportedFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReportedFailure {}

/// `--json` failure envelope: `{"ok": false, "error": {...}}` on stdout.
#[derive(Debug, serde::Serialize)]
pub struct ErrorEnvelope<'a> {
    pub ok: bool,
    pub error: ErrorBody<'a>,
}

/// Body of [`ErrorEnvelope`].
#[derive(Debug, serde::Serialize)]
pub struct ErrorBody<'a> {
    /// `"usage"` (exit 2) or `"runtime"` (exit 1).
    pub kind: &'static str,
    /// Stable `QQL-*` code when the error carries one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: &'a str,
    pub exit_code: u8,
}

/// Exit code for an error returned by a command handler.
pub fn exit_code(error: &(dyn std::error::Error + 'static)) -> u8 {
    if error.is::<UsageError>() {
        exit::USAGE
    } else {
        exit::RUNTIME
    }
}

/// Report a failed command and return its exit code.
///
/// Text mode prints `Error: …` to stderr. `--json` mode prints the
/// [`ErrorEnvelope`] to stdout unless the command already printed its own
/// JSON report ([`ReportedFailure`]).
pub fn report_error(error: &(dyn std::error::Error + 'static), json: bool) -> u8 {
    let code = exit_code(error);
    if json && !error.is::<ReportedFailure>() {
        let message = error.to_string();
        let envelope = ErrorEnvelope {
            ok: false,
            error: ErrorBody {
                kind: if code == exit::USAGE {
                    "usage"
                } else {
                    "runtime"
                },
                code: error
                    .downcast_ref::<qql_core::error::QqlError>()
                    .map(|e| e.code.to_string()),
                message: &message,
                exit_code: code,
            },
        };
        match serde_json::to_string(&envelope) {
            Ok(line) => println!("{line}"),
            Err(_) => eprintln!("Error: {message}"),
        }
    } else {
        // Display, not Debug: CLI failures are user-facing messages
        // (`Error: line 2: unsupported endpoint: …`), never struct dumps.
        eprintln!("Error: {error}");
    }
    code
}

#[derive(serde::Serialize)]
pub struct ExplainResponse {
    pub ok: bool,
    pub query: String,
    pub plan: String,
}

/// One stage of `qql check`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CheckStage {
    pub stage: &'static str,
    /// `ok`, `fail`, `warn`, or `skip`.
    pub status: &'static str,
    pub code: Option<String>,
    pub message: String,
}

/// `qql check --json`.
#[derive(Debug, serde::Serialize)]
pub struct CheckResponse<'a> {
    pub ok: bool,
    pub operation: &'static str,
    pub query: &'a str,
    pub stages: &'a [CheckStage],
}

/// `qql dump --json`.
#[derive(Debug, serde::Serialize)]
pub struct DumpResponse<'a> {
    pub ok: bool,
    pub operation: &'static str,
    pub collection: &'a str,
    pub output: &'a str,
    pub written: usize,
    pub skipped: usize,
    pub batches: usize,
    pub message: &'a str,
}

#[derive(serde::Serialize)]
pub struct ScriptResponse {
    pub ok: bool,
    pub command: String,
    pub path: String,
    pub succeeded: usize,
    pub failed: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VersionResponse {
    pub ok: bool,
    pub command: String,
    pub version: String,
    /// Edition of this binary: `"standard"` (lean remote Qdrant driver),
    /// `"full"` (includes local ONNX FastEmbed models and in-process edge),
    /// or `"custom"` (compiled with custom/partial feature flags).
    pub edition: String,
    /// Cargo features enabled in this binary (e.g. `["grpc", "rest"]`;
    /// full builds add `"edge"` and `"fastembed"`).
    pub features: Vec<String>,
    pub message: String,
}

pub fn print_success(msg: &str) {
    if color_stdout() {
        println!("\x1b[32m\u{2713}\x1b[0m {}", msg);
    } else {
        println!("\u{2713} {}", msg);
    }
}

pub fn print_error(msg: &str) {
    if color_stderr() {
        eprintln!("\x1b[31m\u{2717}\x1b[0m {}", msg);
    } else {
        eprintln!("\u{2717} {}", msg);
    }
}

/// Whether ANSI color is appropriate on stdout: a terminal and no `NO_COLOR`.
pub(crate) fn color_stdout() -> bool {
    use std::io::IsTerminal;
    std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal()
}

/// Whether ANSI color is appropriate on stderr: a terminal and no `NO_COLOR`.
pub(crate) fn color_stderr() -> bool {
    use std::io::IsTerminal;
    std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal()
}

pub fn print_banner() {
    println!(
        "\n\x1b[36m\u{2554}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2557}\x1b[0m\n\x1b[36m\u{2551}\x1b[0m  \x1b[1;36mQQL \u{2014} Qdrant Query Language\x1b[0m           \x1b[36m\u{2551}\x1b[0m\n\x1b[36m\u{255a}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{2550}\u{255d}\x1b[0m\n",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_errors_exit_2_and_others_exit_1() {
        let usage: Box<dyn std::error::Error> = UsageError::boxed("bad flag");
        assert_eq!(exit_code(usage.as_ref()), exit::USAGE);
        let runtime: Box<dyn std::error::Error> = "boom".into();
        assert_eq!(exit_code(runtime.as_ref()), exit::RUNTIME);
        let reported = ReportedFailure::boxed("see report");
        assert_eq!(exit_code(reported.as_ref()), exit::RUNTIME);
    }

    #[test]
    fn error_envelope_is_valid_json() {
        let envelope = ErrorEnvelope {
            ok: false,
            error: ErrorBody {
                kind: "usage",
                code: None,
                message: "bad \"flag\"",
                exit_code: exit::USAGE,
            },
        };
        let value: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&envelope).unwrap()).unwrap();
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["kind"], "usage");
        assert_eq!(value["error"]["exit_code"], 2);
        assert!(value["error"].get("code").is_none());
    }
}
