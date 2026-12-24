//! Shared `--param` / `--params-file` handling: collection into one JSON value
//! and binding onto executor calls. Used by `run`, `explain`, `check`, `lint`,
//! and the REPL so every command agrees on the same shapes.

use std::collections::HashMap;
use std::path::Path;

use crate::output::UsageError;

/// Named/positional params for a command. Bound on the AST (not
/// string-spliced) so `UPSERT … VALUES :rows` can take a JSON array of point
/// objects.
pub(crate) fn collect(
    params: &[String],
    params_file: Option<&Path>,
) -> Result<Option<serde_json::Value>, Box<dyn std::error::Error>> {
    if params.is_empty() && params_file.is_none() {
        return Ok(None);
    }
    let mut map = serde_json::Map::new();
    if let Some(file_path) = params_file {
        let content = std::fs::read_to_string(file_path).map_err(|e| {
            UsageError::new(format!(
                "cannot read --params-file '{}': {e}",
                file_path.display()
            ))
        })?;
        let parsed: serde_json::Value = serde_json::from_str(&content)
            .map_err(|e| UsageError::new(format!("--params-file is not valid JSON: {e}")))?;
        match parsed {
            serde_json::Value::Object(obj) => {
                for (k, v) in obj {
                    let key = k.strip_prefix(':').unwrap_or(&k).to_string();
                    map.insert(key, v);
                }
            }
            serde_json::Value::Array(_) if params.is_empty() => return Ok(Some(parsed)),
            serde_json::Value::Array(_) => {
                return Err(UsageError::boxed(
                    "--params-file array cannot be combined with --param key=value",
                ));
            }
            _ => {
                return Err(UsageError::boxed(
                    "--params-file must contain a JSON object or array",
                ));
            }
        }
    }
    for p in params {
        let (key_raw, val_raw) = p.split_once('=').ok_or_else(|| {
            UsageError::new(format!("parameter must be in key=value format, got '{p}'"))
        })?;
        let key = key_raw.trim();
        let key = key.strip_prefix(':').unwrap_or(key).to_string();
        let val_trimmed = val_raw.trim();
        let parsed_val: serde_json::Value = serde_json::from_str(val_trimmed)
            .unwrap_or_else(|_| serde_json::Value::String(val_trimmed.to_string()));
        map.insert(key, parsed_val);
    }
    Ok(Some(serde_json::Value::Object(map)))
}

/// Params converted to executor values: named (`:name`) or positional (`?`).
pub(crate) enum Bound {
    /// No params: plain `execute`.
    None,
    /// `execute_with_params`.
    Named(HashMap<String, qql_core::ast::Value>),
    /// `execute_with_positional_params`.
    Positional(Vec<qql_core::ast::Value>),
}

impl Bound {
    /// Convert a JSON params value (object or array) to executor values.
    pub(crate) fn from_json(
        params: Option<&serde_json::Value>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(match params {
            None => Self::None,
            Some(serde_json::Value::Object(obj)) => Self::Named(
                obj.iter()
                    .map(|(k, v)| Ok((k.clone(), qql_core::ast::Value::from_json(v.clone())?)))
                    .collect::<Result<_, qql_core::error::QqlError>>()?,
            ),
            Some(serde_json::Value::Array(arr)) => Self::Positional(
                arr.iter()
                    .cloned()
                    .map(qql_core::ast::Value::from_json)
                    .collect::<Result<_, _>>()?,
            ),
            Some(_) => {
                return Err(UsageError::boxed(
                    "--params-file must contain a JSON object or array",
                ));
            }
        })
    }

    /// Execute `query` with these bindings.
    pub(crate) async fn execute(
        &self,
        executor: &qql::executor::Executor,
        query: &str,
        on_error: qql::executor::OnError,
    ) -> Result<qql::executor::ExecutionReport, qql_core::error::QqlError> {
        match self {
            Self::None => executor.execute(query, on_error).await,
            Self::Named(map) => executor.execute_with_params(query, map, on_error).await,
            Self::Positional(items) => {
                executor
                    .execute_with_positional_params(query, items, on_error)
                    .await
            }
        }
    }

    /// Run `EXPLAIN ANALYZE` on a single `query` with these bindings.
    pub(crate) async fn explain_analyze(
        &self,
        executor: &qql::executor::Executor,
        query: &str,
        on_error: qql::executor::OnError,
    ) -> Result<qql::executor::AnalyzeReport, qql_core::error::QqlError> {
        match self {
            Self::None => executor.explain_analyze(query, on_error).await,
            Self::Named(map) => {
                executor
                    .explain_analyze_with_params(query, map, on_error)
                    .await
            }
            Self::Positional(items) => {
                executor
                    .explain_analyze_with_positional_params(query, items, on_error)
                    .await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_named_params() {
        let params = vec![
            "q=laptop".to_string(),
            ":p=999.50".to_string(),
            "l=5".to_string(),
        ];
        let out = collect(&params, None).unwrap().unwrap();
        assert_eq!(out["q"], serde_json::json!("laptop"));
        assert_eq!(out["p"], serde_json::json!(999.5));
        assert_eq!(out["l"], serde_json::json!(5));
    }

    #[test]
    fn empty_params_are_none() {
        assert!(collect(&[], None).unwrap().is_none());
    }

    #[test]
    fn malformed_param_is_a_usage_error() {
        let err = collect(&["novalue".to_string()], None).unwrap_err();
        assert!(err.is::<UsageError>(), "{err}");
    }

    #[test]
    fn bound_rejects_scalar_params() {
        assert!(matches!(Bound::from_json(None).unwrap(), Bound::None));
        assert!(matches!(
            Bound::from_json(Some(&serde_json::json!({"a": 1}))).unwrap(),
            Bound::Named(_)
        ));
        assert!(matches!(
            Bound::from_json(Some(&serde_json::json!([1, 2]))).unwrap(),
            Bound::Positional(_)
        ));
        assert!(Bound::from_json(Some(&serde_json::json!(3))).is_err());
    }
}
