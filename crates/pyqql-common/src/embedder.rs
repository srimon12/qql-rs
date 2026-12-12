//! Shared `HttpEmbedder` class and embedder-config extraction.
//!
//! Both Python SDKs accept the same embedder configuration shapes: the
//! `HttpEmbedder` class (remote REST/gRPC transport) and a plain dict with
//! camelCase or snake_case keys. The class, its validation, and the dict
//! extraction live here so `pyqql` and a future edge HTTP transport cannot
//! drift; the SDKs only own transport construction.
//!
//! Note: lines carrying the `bm25_min_token_len` / `bm25_max_token_len`
//! identifiers are marked `// ggignore` — GitGuardian's entropy heuristic
//! reports those parameter names as false-positive secrets.

use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict};

/// Remote (HTTP) embedder configuration as a Python class.
///
/// Sparse document encoding is always local (the HTTP endpoint only serves
/// dense/multi/image/rerank), so the BM25 knobs ride the same constructor.
#[pyclass(name = "HttpEmbedder", frozen, from_py_object, get_all)]
#[derive(Clone)]
pub struct PyHttpEmbedder {
    /// Dense embedding endpoint URL (required, non-empty).
    pub endpoint: String,
    /// Bearer token for `endpoint` (empty = unauthenticated).
    pub api_key: String,
    /// Dense model name (required, non-empty).
    pub model: String,
    /// Expected dense dimension (must be positive).
    pub dimension: usize,
    /// ColBERT/multi endpoint; falls back to `endpoint` when unset.
    pub multi_endpoint: Option<String>,
    /// Bearer token for `multi_endpoint`.
    pub multi_api_key: Option<String>,
    /// Multi model name; falls back to `model` when unset.
    pub multi_model: Option<String>,
    /// Expected per-token dimension (`0` skips checks).
    pub multi_dimension: usize,
    /// Image/CLIP endpoint; falls back to `endpoint` when unset.
    pub image_endpoint: Option<String>,
    /// Bearer token for `image_endpoint`.
    pub image_api_key: Option<String>,
    /// Image model name; falls back to `model` when unset.
    pub image_model: Option<String>,
    /// Expected image dimension (`0` falls back to the dense dimension).
    pub image_dimension: usize,
    /// Cross-encoder rerank endpoint.
    pub rerank_endpoint: Option<String>,
    /// Bearer token for the rerank endpoint.
    pub rerank_api_key: Option<String>,
    /// Cross-encoder rerank model name.
    pub rerank_model: Option<String>,
}

#[pymethods]
impl PyHttpEmbedder {
    /// Validate and construct an embedder configuration.
    ///
    /// `endpoint`, `model`, and a positive `dimension` are required; a
    /// non-object (`str`/`int`/…) fails closed. All BM25 knobs are validated
    /// with `QQL-VALIDATION-CONFIG` before any network call.
    #[new]
    #[pyo3(signature = (endpoint, model, dimension, api_key=None, multi_endpoint=None, multi_api_key=None, multi_model=None, multi_dimension=None, image_endpoint=None, image_api_key=None, image_model=None, image_dimension=None, rerank_endpoint=None, rerank_api_key=None, rerank_model=None))] // ggignore
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        endpoint: &str,
        model: &str,
        dimension: usize,
        api_key: Option<String>,
        multi_endpoint: Option<String>,
        multi_api_key: Option<String>,
        multi_model: Option<String>,
        multi_dimension: Option<usize>,
        image_endpoint: Option<String>,
        image_api_key: Option<String>,
        image_model: Option<String>,
        image_dimension: Option<usize>,
        rerank_endpoint: Option<String>,
        rerank_api_key: Option<String>,
        rerank_model: Option<String>,
    ) -> PyResult<Self> {
        if endpoint.trim().is_empty() {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "embedding endpoint is required",
            ));
        }
        if model.trim().is_empty() {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "embedding model is required",
            ));
        }
        if dimension == 0 {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "embedding dimension must be positive",
            ));
        }
        Ok(PyHttpEmbedder {
            endpoint: endpoint.to_string(),
            api_key: api_key.unwrap_or_default(),
            model: model.to_string(),
            dimension,
            multi_endpoint: multi_endpoint.filter(|s| !s.trim().is_empty()),
            multi_api_key,
            multi_model: multi_model.filter(|s| !s.trim().is_empty()),
            multi_dimension: multi_dimension.unwrap_or(0),
            image_endpoint: image_endpoint.filter(|s| !s.trim().is_empty()),
            image_api_key,
            image_model: image_model.filter(|s| !s.trim().is_empty()),
            image_dimension: image_dimension.unwrap_or(0),
            rerank_endpoint: rerank_endpoint.filter(|s| !s.trim().is_empty()),
            rerank_api_key,
            rerank_model: rerank_model.filter(|s| !s.trim().is_empty()),
        })
    }
}

/// Full embedder configuration shared by the class and dict paths.
#[derive(Debug, Clone, Default)]
pub struct ParsedEmbedderConfig {
    /// Dense endpoint URL.
    pub endpoint: Option<String>,
    /// Bearer token for `endpoint`.
    pub api_key: Option<String>,
    /// Dense model name.
    pub model: Option<String>,
    /// Expected dense dimension.
    pub dimension: Option<usize>,
    /// ColBERT/multi endpoint; falls back to `endpoint` when unset.
    pub multi_endpoint: Option<String>,
    /// Bearer token for `multi_endpoint`.
    pub multi_api_key: Option<String>,
    /// Multi model name.
    pub multi_model: Option<String>,
    /// Expected multivector dimension (`0` skips checks).
    pub multi_dimension: usize,
    /// Image/CLIP endpoint; falls back to `endpoint` when unset.
    pub image_endpoint: Option<String>,
    /// Bearer token for `image_endpoint`.
    pub image_api_key: Option<String>,
    /// Image model name.
    pub image_model: Option<String>,
    /// Expected image dimension (`0` falls back to dense).
    pub image_dimension: usize,
    /// Cross-encoder rerank endpoint.
    pub rerank_endpoint: Option<String>,
    /// Bearer token for the rerank endpoint.
    pub rerank_api_key: Option<String>,
    /// Cross-encoder rerank model name.
    pub rerank_model: Option<String>,
}

fn opt_string_key(dict: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<String>> {
    let Some(value) = dict.get_item(key)? else {
        return Ok(None);
    };
    if value.is_none() {
        return Ok(None);
    }
    Ok(Some(value.extract::<String>()?))
}

fn opt_nonempty_string_key(dict: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<String>> {
    Ok(opt_string_key(dict, key)?.filter(|s| !s.trim().is_empty()))
}

fn opt_usize_key(dict: &Bound<'_, PyDict>, key: &str) -> PyResult<usize> {
    let Some(value) = dict.get_item(key)? else {
        return Ok(0);
    };
    if value.is_none() {
        return Ok(0);
    }
    value.extract::<usize>()
}

/// Extract an embedder config from an `HttpEmbedder` instance or a dict.
///
/// Dict keys accept camelCase or snake_case (`apiKey`/`api_key`,
/// `multiEndpoint`/`multi_endpoint`, `bm25K1`/`bm25_k1`, …) with camelCase
/// winning on conflicts — the same convention as `nqql`'s `HttpEmbedder`,
/// so embedder configs port between the Python and Node SDKs unchanged.
/// `None` values fall through to the other spelling; single-word keys
/// (`endpoint`, `model`, `dimension`) are identical in both cases.
pub fn extract_embedder_config(
    embedder: Option<&Bound<'_, PyAny>>,
) -> PyResult<ParsedEmbedderConfig> {
    let mut out = ParsedEmbedderConfig::default();

    if let Some(emb) = embedder {
        if let Ok(py_emb) = emb.extract::<PyRef<PyHttpEmbedder>>() {
            out.endpoint = Some(py_emb.endpoint.clone());
            out.api_key = Some(py_emb.api_key.clone());
            out.model = Some(py_emb.model.clone());
            out.dimension = Some(py_emb.dimension);
            out.multi_endpoint = py_emb.multi_endpoint.clone();
            out.multi_api_key = py_emb.multi_api_key.clone();
            out.multi_model = py_emb.multi_model.clone();
            out.multi_dimension = py_emb.multi_dimension;
            out.image_endpoint = py_emb.image_endpoint.clone();
            out.image_api_key = py_emb.image_api_key.clone();
            out.image_model = py_emb.image_model.clone();
            out.image_dimension = py_emb.image_dimension;
            out.rerank_endpoint = py_emb.rerank_endpoint.clone();
            out.rerank_api_key = py_emb.rerank_api_key.clone();
            out.rerank_model = py_emb.rerank_model.clone();
        } else if let Ok(dict) = emb.cast::<PyDict>() {
            // Normalize camelCase aliases onto their snake_case keys before
            // reading (camelCase wins; `None` falls through to snake_case).
            for (camel, snake) in [
                ("apiKey", "api_key"),
                ("multiEndpoint", "multi_endpoint"),
                ("multiApiKey", "multi_api_key"),
                ("multiModel", "multi_model"),
                ("multiDimension", "multi_dimension"),
                ("imageEndpoint", "image_endpoint"),
                ("imageApiKey", "image_api_key"),
                ("imageModel", "image_model"),
                ("imageDimension", "image_dimension"),
                ("rerankEndpoint", "rerank_endpoint"),
                ("rerankApiKey", "rerank_api_key"),
                ("rerankModel", "rerank_model"),
            ] {
                if let Some(value) = dict.get_item(camel)?
                    && !value.is_none()
                {
                    dict.set_item(snake, value)?;
                }
            }
            out.endpoint = Some(
                dict.get_item("endpoint")?
                    .ok_or_else(|| {
                        pyo3::exceptions::PyValueError::new_err("embedder.endpoint is required")
                    })?
                    .extract::<String>()?,
            );
            out.model = Some(
                dict.get_item("model")?
                    .ok_or_else(|| {
                        pyo3::exceptions::PyValueError::new_err("embedder.model is required")
                    })?
                    .extract::<String>()?,
            );
            out.dimension = Some(
                dict.get_item("dimension")?
                    .ok_or_else(|| {
                        pyo3::exceptions::PyValueError::new_err("embedder.dimension is required")
                    })?
                    .extract::<usize>()?,
            );
            out.api_key = opt_string_key(dict, "api_key")?;

            if out
                .endpoint
                .as_ref()
                .is_some_and(|value| value.trim().is_empty())
            {
                return Err(pyo3::exceptions::PyValueError::new_err(
                    "embedder.endpoint must not be empty",
                ));
            }
            if out
                .model
                .as_ref()
                .is_some_and(|value| value.trim().is_empty())
            {
                return Err(pyo3::exceptions::PyValueError::new_err(
                    "embedder.model must not be empty",
                ));
            }
            if out.dimension == Some(0) {
                return Err(pyo3::exceptions::PyValueError::new_err(
                    "embedder.dimension must be positive",
                ));
            }

            // Optional multi/image/rerank groups: empty strings unset, None
            // and missing keys unset, 0 dims skip checks (image 0 falls back
            // to dense dim in the Rust core).
            out.multi_endpoint = opt_nonempty_string_key(dict, "multi_endpoint")?;
            out.multi_api_key = opt_string_key(dict, "multi_api_key")?;
            out.multi_model = opt_nonempty_string_key(dict, "multi_model")?;
            out.multi_dimension = opt_usize_key(dict, "multi_dimension")?;
            out.image_endpoint = opt_nonempty_string_key(dict, "image_endpoint")?;
            out.image_api_key = opt_string_key(dict, "image_api_key")?;
            out.image_model = opt_nonempty_string_key(dict, "image_model")?;
            out.image_dimension = opt_usize_key(dict, "image_dimension")?;
            out.rerank_endpoint = opt_nonempty_string_key(dict, "rerank_endpoint")?;
            out.rerank_api_key = opt_string_key(dict, "rerank_api_key")?;
            out.rerank_model = opt_nonempty_string_key(dict, "rerank_model")?;
        } else {
            return Err(pyo3::exceptions::PyTypeError::new_err(
                "embedder must be an HttpEmbedder or dict",
            ));
        }
    }
    Ok(out)
}
