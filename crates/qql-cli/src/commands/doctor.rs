//! `qql doctor` — connection, embed probe, collection topology.

use super::edge::{IndexingState, collect_indexing_states};
use super::probe::{self, EmbedProbe, EmbedSettings};
use super::runtime::{Backend, executor};
use crate::output::ReportedFailure;

/// Check backend health, the embedder, and collection dimensions.
///
/// `query` is kept for compatibility (`qql doctor <query>`); it routes to
/// [`super::check::handle_check`], the real `qql check` subcommand.
pub async fn handle_doctor(
    backend: Backend<'_>,
    query: Option<&str>,
    params: Option<&serde_json::Value>,
    json: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(q) = query {
        return super::check::handle_check(backend, q, params, json, quiet).await;
    }
    let use_edge = backend.edge;
    let url = backend.url;
    let executor = executor(backend)?;
    let hosts = doctor_host_summary(executor.config(), use_edge);
    let ping = probe::ping(&executor).await;
    let qdrant_ok = ping.is_ok();

    // Embed probe: sample request against EMBED_URL, report the real dim.
    let settings = EmbedSettings::resolve();
    let EmbedSettings {
        model,
        expected_dim,
        dim_source,
        ..
    } = &settings;
    let embed = probe::probe_embedder(&settings).await;
    let embed_observed = embed.observed_dim();
    let (embed_ok, embed_code, embed_line) = match &embed {
        EmbedProbe::Unconfigured => (
            true,
            None,
            "embed: no EMBED_URL configured, literal vectors only".to_string(),
        ),
        EmbedProbe::Matches { endpoint, dim } => (
            true,
            None,
            format!(
                "embed: {endpoint} model={model} dim={dim} (matches {dim_source}={expected_dim})"
            ),
        ),
        EmbedProbe::Mismatch { endpoint, observed } => (
            false,
            Some("QQL-EMBEDDING-DIM".to_string()),
            format!(
                "[QQL-EMBEDDING-DIM] embed: {endpoint} model={model} returned dim={observed} but {dim_source}={expected_dim}; fix: set EMBED_DIM={observed}"
            ),
        ),
        EmbedProbe::Failed { endpoint, error } => (
            false,
            Some(error.code.to_string()),
            format!(
                "[{}] embed: probe of {endpoint} failed: {error}; fix: run `ollama serve`, `ollama pull {model}`, and check EMBED_URL",
                error.code
            ),
        ),
        EmbedProbe::Unsupported => (
            true,
            None,
            "embed: HTTP embedding probe needs the rest feature; rebuild with --features rest"
                .to_string(),
        ),
    };

    // Collection vector size compare against the probed dim.
    let mut dim_mismatches: Vec<String> = Vec::new();
    let mut collections_note = String::new();
    let mut edge_indexing: Vec<IndexingState> = Vec::new();
    if qdrant_ok && !use_edge {
        match executor.client().list_collections().await {
            Ok(names) => {
                for name in names.iter().take(20) {
                    let Ok(info) = executor.client().get_collection_info(name).await else {
                        continue;
                    };
                    if let Some(real) = embed_observed {
                        dim_mismatches.extend(probe::dimension_mismatches(name, &info, real));
                    }
                }
                collections_note = if names.is_empty() {
                    "collections: none yet".to_string()
                } else {
                    format!("collections: {} ({})", names.len(), names.join(", "))
                };
            }
            Err(e) => {
                collections_note = format!("collections: list failed [{}]: {e}", e.code);
            }
        }
    } else if use_edge && qdrant_ok {
        match collect_indexing_states(executor.client()).await {
            Ok(states) => {
                collections_note = if states.is_empty() {
                    "collections: edge backend (local, none yet)".to_string()
                } else {
                    format!("collections: edge backend (local, {})", states.len())
                };
                edge_indexing = states;
            }
            Err(e) => {
                collections_note = format!("collections: edge list failed [{}]: {e}", e.code);
            }
        }
    } else if use_edge {
        collections_note = "collections: edge backend (local)".to_string();
    }

    let healthy = qdrant_ok && embed_ok && dim_mismatches.is_empty();
    let target = backend.label();
    let failure_line = match &ping {
        Ok(()) => None,
        Err(failure) => Some(failure.message(url)),
    };
    let problem = match &failure_line {
        Some(line) => line.clone(),
        None => format!("{embed_line} {}", dim_mismatches.join("; ")),
    };

    if json {
        let message = if healthy {
            format!("Connected to {target}")
        } else {
            problem.clone()
        };
        println!(
            "{}",
            serde_json::json!({
                "ok": healthy,
                "healthy": healthy,
                "message": message,
                "hosts": hosts,
                "qdrant_ok": qdrant_ok,
                "qdrant_error_code": ping.as_ref().err().map(|f| f.code.clone()),
                "embed_endpoint": settings.endpoint,
                "embed_model": model,
                "embed_expected_dim": expected_dim,
                "embed_dim_source": dim_source,
                "embed_observed_dim": embed_observed,
                "embed_error_code": embed_code,
                "dim_mismatches": dim_mismatches,
                "collections_note": collections_note,
                "edge_indexing": edge_indexing,
            })
        );
    } else if !quiet {
        match &failure_line {
            None => println!("Connected to {target} (healthy)"),
            Some(line) => println!("{line}"),
        }
        println!("{embed_line}");
        for mismatch in &dim_mismatches {
            println!("{mismatch}");
        }
        if !collections_note.is_empty() {
            println!("{collections_note}");
        }
        for state in &edge_indexing {
            if let Some(nudge) = &state.nudge {
                println!("{nudge}");
            }
        }
        print_doctor_hosts(&hosts);
    }
    executor.close().await?;
    if healthy {
        return Ok(());
    }
    if quiet && !json {
        // Nothing was printed: the error carries the details.
        return Err(format!("Doctor failed for {target}: {problem}").into());
    }
    // The report (text or JSON) above already carries the details.
    Err(ReportedFailure::boxed(format!(
        "Doctor failed for {target}"
    )))
}

/// Snapshot of embedding / rerank hosts for doctor UX (no model download).
fn doctor_host_summary(
    config: Option<&qql::config::QqlConfig>,
    use_edge: bool,
) -> serde_json::Value {
    let Some(cfg) = config else {
        return serde_json::json!({
            "backend": if use_edge { "edge" } else { "remote" },
            "dense": false,
            "multi": false,
            "image": false,
            "cross_rerank": false,
            "hints": ["no QqlConfig on executor — embedding hosts unknown"],
        });
    };
    let dense = cfg.embedding_model.as_ref().is_some_and(|m| !m.is_empty())
        || cfg
            .embedding_endpoint
            .as_ref()
            .is_some_and(|e| !e.trim().is_empty())
        || use_edge;
    let multi = cfg
        .multi_embedding_model
        .as_ref()
        .is_some_and(|m| !m.is_empty())
        || cfg
            .multi_embedding_endpoint
            .as_ref()
            .is_some_and(|e| !e.trim().is_empty());
    let image = cfg
        .image_embedding_model
        .as_ref()
        .is_some_and(|m| !m.is_empty())
        || cfg
            .image_embedding_endpoint
            .as_ref()
            .is_some_and(|e| !e.trim().is_empty());
    let cross = cfg.rerank_model.as_ref().is_some_and(|m| !m.is_empty())
        || cfg
            .rerank_endpoint
            .as_ref()
            .is_some_and(|e| !e.trim().is_empty());

    let mut hints = Vec::new();
    if !multi {
        hints.push(
            "ColBERT / AS MULTI / multivector RERANK needs multi_model or multi_embedding_* config",
        );
    }
    if !image {
        hints.push("IMAGE / CLIP vision needs image_model or image_embedding_* config");
    }
    if !cross {
        hints.push("CROSS RERANK needs reranker_model or rerank_endpoint / rerank_model");
    }
    if use_edge {
        hints.push("edge has no SHARD routing or shard-key DDL; ALTER COLLECTION covers global HNSW/optimizers and per-vector HNSW only");
    }

    serde_json::json!({
        "backend": if use_edge { "edge" } else { "remote" },
        "dense": dense,
        "dense_model": cfg.embedding_model,
        "multi": multi,
        "multi_model": cfg.multi_embedding_model,
        "image": image,
        "image_model": cfg.image_embedding_model,
        "cross_rerank": cross,
        "rerank_model": cfg.rerank_model,
        "hints": hints,
    })
}

fn print_doctor_hosts(hosts: &serde_json::Value) {
    println!(
        "Hosts: dense={} multi={} image={} cross_rerank={}",
        hosts
            .get("dense")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        hosts
            .get("multi")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        hosts
            .get("image")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        hosts
            .get("cross_rerank")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    );
    if let Some(m) = hosts.get("dense_model").and_then(|v| v.as_str()) {
        println!("  dense_model: {m}");
    }
    if let Some(m) = hosts.get("multi_model").and_then(|v| v.as_str()) {
        println!("  multi_model: {m}");
    }
    if let Some(m) = hosts.get("image_model").and_then(|v| v.as_str()) {
        println!("  image_model: {m}");
    }
    if let Some(m) = hosts.get("rerank_model").and_then(|v| v.as_str()) {
        println!("  rerank_model: {m}");
    }
    if let Some(hints) = hosts.get("hints").and_then(|v| v.as_array()) {
        for h in hints {
            if let Some(s) = h.as_str() {
                println!("  hint: {s}");
            }
        }
    }
}
