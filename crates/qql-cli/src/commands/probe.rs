//! Probes shared by `qql doctor` and `qql check`: embedder dimension probe,
//! backend ping, and collection dimension comparison. Each command renders
//! its own report from these outcomes; the probing itself lives here once.

use super::runtime::{classify_backend_failure, dense_vector_sizes, resolve_embed_settings};

/// Resolved dense-embedder settings (env `EMBED_*` over persisted config).
#[derive(Debug, Clone)]
pub(crate) struct EmbedSettings {
    pub endpoint: Option<String>,
    pub model: String,
    pub expected_dim: usize,
    /// Where `expected_dim` came from (`EMBED_DIM`, config, default).
    pub dim_source: String,
}

impl EmbedSettings {
    pub(crate) fn resolve() -> Self {
        let (endpoint, model, expected_dim, dim_source) = resolve_embed_settings();
        Self {
            endpoint,
            model,
            expected_dim,
            dim_source,
        }
    }
}

/// Outcome of probing the configured HTTP embedder. Which variants a build
/// constructs depends on the `rest` feature.
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum EmbedProbe {
    /// No `EMBED_URL` configured.
    Unconfigured,
    /// The probe returned the expected dimension.
    Matches { endpoint: String, dim: usize },
    /// The probe returned a different dimension than configured.
    Mismatch { endpoint: String, observed: usize },
    /// The probe request failed.
    Failed {
        endpoint: String,
        error: qql_core::error::QqlError,
    },
    /// This build cannot probe HTTP embedders (no `rest` feature).
    Unsupported,
}

impl EmbedProbe {
    /// Dimension the embedder actually returned, if probed.
    pub(crate) fn observed_dim(&self) -> Option<usize> {
        match self {
            Self::Matches { dim, .. } => Some(*dim),
            Self::Mismatch { observed, .. } => Some(*observed),
            _ => None,
        }
    }
}

/// Probe the configured embedder with one sample request.
pub(crate) async fn probe_embedder(settings: &EmbedSettings) -> EmbedProbe {
    let Some(endpoint) = settings.endpoint.clone() else {
        return EmbedProbe::Unconfigured;
    };
    #[cfg(feature = "rest")]
    {
        match super::runtime::probe_embed_dim(&endpoint, &settings.model, settings.expected_dim)
            .await
        {
            Ok(real) if real == settings.expected_dim => EmbedProbe::Matches {
                endpoint,
                dim: real,
            },
            Ok(observed) => EmbedProbe::Mismatch { endpoint, observed },
            Err(error) => EmbedProbe::Failed { endpoint, error },
        }
    }
    #[cfg(not(feature = "rest"))]
    {
        let _ = endpoint;
        EmbedProbe::Unsupported
    }
}

/// Why the backend did not answer `SHOW COLLECTIONS`.
#[derive(Debug, Clone)]
pub(crate) struct BackendFailure {
    pub code: String,
    /// `unreachable`, `auth`, or `other`.
    pub class: &'static str,
    pub detail: String,
}

impl BackendFailure {
    /// One actionable line, shared by `doctor` and `check`.
    pub(crate) fn message(&self, url: &str) -> String {
        match self.class {
            "unreachable" => format!(
                "[{}] backend unreachable at {url}: {}; fix: start Qdrant (docker run -p 6333:6333 qdrant/qdrant) or set QDRANT_URL",
                self.code, self.detail
            ),
            "auth" => format!(
                "[QQL-BACKEND-AUTH] backend auth failed at {url}: {}; fix: set QDRANT_API_KEY (or pass --api-key) to a valid key",
                self.detail
            ),
            _ => format!("[{}] backend check failed: {}", self.code, self.detail),
        }
    }
}

/// Ping the backend with `SHOW COLLECTIONS`.
pub(crate) async fn ping(executor: &qql::executor::Executor) -> Result<(), BackendFailure> {
    match executor
        .execute("SHOW COLLECTIONS", qql::executor::OnError::Stop)
        .await
    {
        Ok(_) => Ok(()),
        Err(e) => Err(BackendFailure {
            code: e.code.to_string(),
            class: classify_backend_failure(&e.code, &e.message),
            detail: e.to_string(),
        }),
    }
}

/// Dense vectors of `collection` whose size differs from the observed
/// embedder dimension, as ready-to-print `QQL-BACKEND-DIMENSION-MISMATCH` lines.
pub(crate) fn dimension_mismatches(
    collection: &str,
    info: &qql::client::CollectionInfo,
    observed: usize,
) -> Vec<String> {
    dense_vector_sizes(info)
        .into_iter()
        .filter(|(_, size)| *size as usize != observed)
        .map(|(name, size)| {
            let label = if name.is_empty() {
                "<default>"
            } else {
                name.as_str()
            };
            format!(
                "[QQL-BACKEND-DIMENSION-MISMATCH] collection '{collection}' vector '{label}' size={size} != embed dim={observed}; fix: set EMBED_DIM={observed} or recreate with VECTOR({observed}, ...)"
            )
        })
        .collect()
}
