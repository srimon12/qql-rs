//! Proto `CollectionInfo` → shared typed [`CollectionSchema`].
//!
//! Dual-reads the Qdrant 1.19-deprecated on-disk / always-ram fields while
//! also reporting the new `memory` placement. See `grpc_route`.

#![allow(deprecated)]

use crate::backend::{
    CollectionInfo, CollectionParamsSpec, CollectionSchema, PayloadIndexSpec, SparseVectorSpec,
    VectorSpec,
};
use crate::qdrant_grpc::qdrant;

use qql_plan::types::MemoryPlacement;
use qql_plan::{
    BinaryQuantization, HnswConfig, MaxOptimizationThreads, OptimizersConfig, ProductQuantization,
    QuantizationConfig, ScalarQuantization, TurboQuantization,
};

use super::memory::memory_to_str;

/// Map a proto `CollectionInfo` into the shared typed metadata: status,
/// counts, and the vector/index schema (no JSON round-trip).
pub(crate) fn collection_info_from_grpc(info: &qdrant::CollectionInfo) -> CollectionInfo {
    CollectionInfo {
        status: collection_status_to_str(info.status).to_string(),
        points_count: info.points_count.unwrap_or(0),
        indexed_vectors_count: info.indexed_vectors_count,
        segments_count: info.segments_count,
        schema: schema_from_grpc_collection(info),
    }
}

/// Canonical lowercase status names shared by REST, gRPC, and edge.
///
/// REST/OpenAPI emits `green` / `yellow` / `grey` / `red`; the proto carries
/// the same states as `CollectionStatus` enum numbers. Mapping here keeps
/// `SHOW COLLECTION` transport-independent instead of leaking the raw i32
/// (`status.to_string()` yielded `"1"`). Unknown/unknown-variant numbers map to
/// `unknown`, never to a numeric string.
fn collection_status_to_str(status: i32) -> &'static str {
    match qdrant::CollectionStatus::try_from(status) {
        Ok(qdrant::CollectionStatus::Green) => "green",
        Ok(qdrant::CollectionStatus::Yellow) => "yellow",
        Ok(qdrant::CollectionStatus::Grey) => "grey",
        Ok(qdrant::CollectionStatus::Red) => "red",
        Ok(qdrant::CollectionStatus::UnknownCollectionStatus) | Err(_) => "unknown",
    }
}

/// Map gRPC collection info into the shared typed schema (no JSON round-trip).
pub(crate) fn schema_from_grpc_collection(info: &qdrant::CollectionInfo) -> CollectionSchema {
    let mut schema = CollectionSchema::default();

    if let Some(config) = &info.config {
        if let Some(params) = &config.params {
            if let Some(vc) = &params.vectors_config {
                match &vc.config {
                    Some(qdrant::vectors_config::Config::Params(p)) => {
                        schema.vectors.push(vector_params_to_spec(None, p));
                        schema.dense_vectors.clear();
                    }
                    Some(qdrant::vectors_config::Config::ParamsMap(map)) => {
                        let mut names: Vec<String> = map.map.keys().cloned().collect();
                        names.sort();
                        schema.dense_vectors = names.clone();
                        for name in &names {
                            if let Some(p) = map.map.get(name) {
                                schema
                                    .vectors
                                    .push(vector_params_to_spec(Some(name.clone()), p));
                            }
                        }
                    }
                    None => {}
                }
            }
            if let Some(sparse) = &params.sparse_vectors_config {
                let mut specs = Vec::new();
                for (name, p) in &sparse.map {
                    let modifier = p
                        .modifier
                        .and_then(|m| qdrant::Modifier::try_from(m).ok())
                        .map(|m| match m {
                            qdrant::Modifier::Idf => "idf".to_string(),
                            qdrant::Modifier::None => "none".to_string(),
                        });
                    let index = p.index.as_ref().map(|i| {
                        let mut map = serde_json::Map::new();
                        if let Some(v) = i.full_scan_threshold {
                            map.insert("full_scan_threshold".into(), serde_json::json!(v));
                        }
                        if let Some(v) = i.on_disk {
                            map.insert("on_disk".into(), serde_json::Value::Bool(v));
                        }
                        if let Some(v) = i.datatype
                            && let Ok(dt) = qdrant::Datatype::try_from(v)
                        {
                            // Normalize protobuf enum names to QQL/OpenAPI forms.
                            let name = match dt {
                                qdrant::Datatype::Float32 => "float32",
                                qdrant::Datatype::Uint8 => "uint8",
                                qdrant::Datatype::Float16 => "float16",
                                qdrant::Datatype::Turbo4 => "turbo4",
                                qdrant::Datatype::Turbo8 => "turbo8",
                                qdrant::Datatype::Turbo16 => "turbo16",
                                qdrant::Datatype::Default => "default",
                            };
                            map.insert("datatype".into(), serde_json::Value::String(name.into()));
                        }
                        if let Some(name) = i.memory.and_then(memory_to_str) {
                            map.insert("memory".into(), serde_json::Value::String(name.into()));
                        }
                        map
                    });
                    specs.push(SparseVectorSpec {
                        name: name.clone(),
                        index,
                        modifier,
                    });
                }
                specs.sort_by(|a, b| a.name.cmp(&b.name));
                schema.sparse_vectors = specs;
            }
            let sharding_method = params.sharding_method.and_then(|m| {
                qdrant::ShardingMethod::try_from(m).ok().map(|sm| match sm {
                    qdrant::ShardingMethod::Auto => "auto".to_string(),
                    qdrant::ShardingMethod::Custom => "custom".to_string(),
                })
            });
            schema.params = CollectionParamsSpec {
                shard_number: Some(params.shard_number as u64),
                sharding_method,
                on_disk_payload: Some(params.on_disk_payload),
                payload_memory: params
                    .payload
                    .as_ref()
                    .and_then(|p| p.memory)
                    .and_then(memory_to_str)
                    .map(str::to_string),
                replication_factor: params.replication_factor.map(|n| n as u64),
                rescoring_strategy: config
                    .rescoring_strategy
                    .and_then(|value| qdrant::RescoringStrategy::try_from(value).ok())
                    .map(|strategy| match strategy {
                        qdrant::RescoringStrategy::RescoringAuto => "auto",
                        qdrant::RescoringStrategy::RescoringBySegment => "by_segment",
                        qdrant::RescoringStrategy::RescoringByShard => "by_shard",
                    })
                    .map(str::to_string),
            };
        }
        if let Some(hnsw) = &config.hnsw_config {
            schema.hnsw = Some(hnsw_diff_to_spec(hnsw));
        }
        if let Some(opt) = &config.optimizer_config {
            schema.optimizers = Some(optimizer_config_diff_to_spec(opt));
        }
        if let Some(quant) = &config.quantization_config {
            schema.quantization = quantization_config_to_spec(quant);
        }
    }

    for (field, meta) in &info.payload_schema {
        let data_type = qdrant::PayloadSchemaType::try_from(meta.data_type)
            .ok()
            .map(|t| t.as_str_name().to_ascii_lowercase())
            .unwrap_or_else(|| "keyword".into());
        let data_type = match data_type.as_str() {
            "unknowntype" => "keyword".to_string(),
            other => other.to_string(),
        };

        let (params_map, is_tenant) = payload_index_params_from_proto(meta.params.as_ref());
        schema.payload_indexes.push(PayloadIndexSpec {
            field: field.clone(),
            data_type,
            params: params_map,
            is_tenant,
        });
    }
    schema.payload_indexes.sort_by(|a, b| a.field.cmp(&b.field));

    schema
}

fn vector_params_to_spec(name: Option<String>, p: &qdrant::VectorParams) -> VectorSpec {
    let distance = qdrant::Distance::try_from(p.distance)
        .ok()
        .map(|d| d.as_str_name().to_string())
        .unwrap_or_else(|| "Cosine".into());
    let hnsw = p.hnsw_config.as_ref().map(hnsw_diff_to_map);
    let quantization = p
        .quantization_config
        .as_ref()
        .and_then(quantization_config_to_json);
    let multivector = p.multivector_config.as_ref().map(|m| {
        let mut map = serde_json::Map::new();
        if let Ok(c) = qdrant::MultiVectorComparator::try_from(m.comparator) {
            let name = match c {
                qdrant::MultiVectorComparator::MaxSim => "max_sim",
            };
            map.insert("comparator".into(), serde_json::Value::String(name.into()));
        }
        map
    });
    let datatype = p
        .datatype
        .and_then(|v| qdrant::Datatype::try_from(v).ok())
        .map(|dt| {
            match dt {
                qdrant::Datatype::Float32 => "float32",
                qdrant::Datatype::Uint8 => "uint8",
                qdrant::Datatype::Float16 => "float16",
                qdrant::Datatype::Turbo4 => "turbo4",
                qdrant::Datatype::Turbo8 => "turbo8",
                qdrant::Datatype::Turbo16 => "turbo16",
                qdrant::Datatype::Default => "default",
            }
            .to_string()
        });
    let memory = p.memory.and_then(memory_to_str).map(str::to_string);
    VectorSpec {
        name,
        size: p.size,
        distance,
        hnsw,
        quantization,
        multivector,
        on_disk: p.on_disk,
        datatype,
        memory,
    }
}

/// Widen an `f32` through its shortest decimal form so JSON keeps `0.99`
/// instead of the exact binary expansion `0.9899999499320984`.
///
/// Qdrant REST reports `f64`; the proto reports `f32`, and the dump
/// re-serializes the value, so the shortest form keeps dumps readable and
/// identical to the REST path.
fn f32_to_f64(value: f32) -> f64 {
    value.to_string().parse().unwrap_or(f64::from(value))
}

/// Proto `HnswConfigDiff` → typed plan HNSW config (all proto fields).
fn hnsw_diff_to_spec(diff: &qdrant::HnswConfigDiff) -> HnswConfig {
    HnswConfig {
        m: diff.m,
        ef_construct: diff.ef_construct,
        full_scan_threshold: diff.full_scan_threshold,
        max_indexing_threads: diff.max_indexing_threads,
        on_disk: diff.on_disk,
        payload_m: diff.payload_m,
        inline_storage: diff.inline_storage,
        memory: diff
            .memory
            .and_then(memory_to_str)
            .and_then(MemoryPlacement::parse),
        indexing_algorithm: diff
            .indexing_algorithm
            .and_then(indexing_algorithm_to_str)
            .and_then(qql_plan::types::IndexingAlgorithm::parse),
        indexing_effort: diff
            .indexing_effort
            .and_then(indexing_effort_to_str)
            .and_then(qql_plan::types::IndexingEffort::parse),
    }
}

/// Proto `IndexingAlgorithm` → OpenAPI lowercase keyword.
fn indexing_algorithm_to_str(value: i32) -> Option<&'static str> {
    match qdrant::IndexingAlgorithm::try_from(value).ok()? {
        qdrant::IndexingAlgorithm::Auto => Some("auto"),
        qdrant::IndexingAlgorithm::Hnsw => Some("hnsw"),
        qdrant::IndexingAlgorithm::Unknown => None,
    }
}

/// Proto `IndexingEffort` → OpenAPI lowercase keyword.
fn indexing_effort_to_str(value: i32) -> Option<&'static str> {
    match qdrant::IndexingEffort::try_from(value).ok()? {
        qdrant::IndexingEffort::Low => Some("low"),
        qdrant::IndexingEffort::Medium => Some("medium"),
        qdrant::IndexingEffort::High => Some("high"),
        qdrant::IndexingEffort::XHigh => Some("xhigh"),
        qdrant::IndexingEffort::Unknown => None,
    }
}

/// Proto `OptimizersConfigDiff` → typed plan optimizer config (all proto fields).
fn optimizer_config_diff_to_spec(diff: &qdrant::OptimizersConfigDiff) -> OptimizersConfig {
    OptimizersConfig {
        deleted_threshold: diff.deleted_threshold,
        vacuum_min_vector_number: diff.vacuum_min_vector_number,
        default_segment_number: diff.default_segment_number,
        max_segment_size: diff.max_segment_size,
        memmap_threshold: diff.memmap_threshold,
        indexing_threshold: diff.indexing_threshold,
        flush_interval_sec: diff.flush_interval_sec,
        max_optimization_threads: diff.max_optimization_threads.as_ref().and_then(|mot| {
            mot.variant.as_ref().map(|variant| match variant {
                qdrant::max_optimization_threads::Variant::Value(val) => {
                    MaxOptimizationThreads::Threads(*val)
                }
                qdrant::max_optimization_threads::Variant::Setting(_) => {
                    MaxOptimizationThreads::Auto
                }
            })
        }),
        prevent_unoptimized: diff.prevent_unoptimized,
    }
}

/// Proto quantization config → typed plan config.
///
/// Scalar's OpenAPI `type` is always `int8`; every family maps `memory` like
/// the REST/edge producers do.
fn quantization_config_to_spec(q: &qdrant::QuantizationConfig) -> Option<QuantizationConfig> {
    use qdrant::quantization_config::Quantization;
    let memory = |m: Option<i32>| m.and_then(memory_to_str).and_then(MemoryPlacement::parse);
    match &q.quantization {
        Some(Quantization::Scalar(sq)) => Some(QuantizationConfig::Scalar {
            scalar: ScalarQuantization {
                qtype: "int8".into(),
                quantile: sq.quantile.map(f32_to_f64),
                always_ram: sq.always_ram,
                memory: memory(sq.memory),
            },
        }),
        Some(Quantization::Product(pq)) => {
            let compression = qdrant::CompressionRatio::try_from(pq.compression)
                .ok()?
                .as_str_name()
                .to_string();
            Some(QuantizationConfig::Product {
                product: ProductQuantization {
                    compression,
                    always_ram: pq.always_ram,
                    memory: memory(pq.memory),
                },
            })
        }
        Some(Quantization::Binary(bq)) => {
            let encoding = bq
                .encoding
                .and_then(|enc| qdrant::BinaryQuantizationEncoding::try_from(enc).ok())
                .map(|encoding| {
                    match encoding {
                        qdrant::BinaryQuantizationEncoding::OneBit => "one_bit",
                        qdrant::BinaryQuantizationEncoding::TwoBits => "two_bits",
                        qdrant::BinaryQuantizationEncoding::OneAndHalfBits => "one_and_half_bits",
                    }
                    .to_string()
                });
            let query_encoding = bq
                .query_encoding
                .as_ref()
                .and_then(|qe| match qe.variant {
                    Some(qdrant::binary_quantization_query_encoding::Variant::Setting(s)) => {
                        qdrant::binary_quantization_query_encoding::Setting::try_from(s).ok()
                    }
                    None => None,
                })
                .map(|setting| {
                    match setting {
                        qdrant::binary_quantization_query_encoding::Setting::Binary => "binary",
                        qdrant::binary_quantization_query_encoding::Setting::Scalar4Bits => {
                            "scalar4bits"
                        }
                        qdrant::binary_quantization_query_encoding::Setting::Scalar8Bits => {
                            "scalar8bits"
                        }
                        qdrant::binary_quantization_query_encoding::Setting::Default => "default",
                    }
                    .to_string()
                });
            Some(QuantizationConfig::Binary {
                binary: BinaryQuantization {
                    always_ram: bq.always_ram,
                    encoding,
                    query_encoding,
                    memory: memory(bq.memory),
                },
            })
        }
        Some(Quantization::Turboquant(tq)) => {
            let bits = tq
                .bits
                .and_then(|bits| qdrant::TurboQuantBitSize::try_from(bits).ok())
                .map(|bits| {
                    match bits {
                        qdrant::TurboQuantBitSize::Bits1 => "bits1",
                        qdrant::TurboQuantBitSize::Bits15 => "bits1_5",
                        qdrant::TurboQuantBitSize::Bits2 => "bits2",
                        qdrant::TurboQuantBitSize::Bits4 => "bits4",
                        qdrant::TurboQuantBitSize::Bits8 => "bits8",
                    }
                    .to_string()
                });
            Some(QuantizationConfig::Turbo {
                turbo: TurboQuantization {
                    bits,
                    always_ram: tq.always_ram,
                    memory: memory(tq.memory),
                },
            })
        }
        None => None,
    }
}

/// Proto `HnswConfigDiff` → per-vector HNSW override map.
///
/// Sanctioned JSON exception (not response-IR): [`VectorSpec::hnsw`] is
/// deliberately `serde_json::Map` (see `crate::backend` "Deliberate JSON") —
/// per-vector config fragments Qdrant owns and dump re-emits verbatim — so
/// the gRPC projection fills that JSON-typed field directly. Typed request
/// configs still lower via `hnsw_diff_to_spec`; this map only feeds schema
/// metadata, never a query/response envelope.
fn hnsw_diff_to_map(diff: &qdrant::HnswConfigDiff) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    if let Some(v) = diff.m {
        map.insert("m".into(), serde_json::Value::from(v));
    }
    if let Some(v) = diff.ef_construct {
        map.insert("ef_construct".into(), serde_json::Value::from(v));
    }
    if let Some(v) = diff.full_scan_threshold {
        map.insert("full_scan_threshold".into(), serde_json::Value::from(v));
    }
    if let Some(v) = diff.max_indexing_threads {
        map.insert("max_indexing_threads".into(), serde_json::Value::from(v));
    }
    if let Some(v) = diff.on_disk {
        map.insert("on_disk".into(), serde_json::Value::Bool(v));
    }
    if let Some(v) = diff.payload_m {
        map.insert("payload_m".into(), serde_json::Value::from(v));
    }
    if let Some(v) = diff.inline_storage {
        map.insert("inline_storage".into(), serde_json::Value::Bool(v));
    }
    if let Some(name) = diff.memory.and_then(memory_to_str) {
        map.insert("memory".into(), serde_json::Value::String(name.into()));
    }
    if let Some(name) = diff.indexing_algorithm.and_then(indexing_algorithm_to_str) {
        map.insert(
            "indexing_algorithm".into(),
            serde_json::Value::String(name.into()),
        );
    }
    if let Some(name) = diff.indexing_effort.and_then(indexing_effort_to_str) {
        map.insert(
            "indexing_effort".into(),
            serde_json::Value::String(name.into()),
        );
    }
    map
}

/// Convert protobuf quantization into the OpenAPI REST fragment
/// (`{ "scalar": { "type": "int8", … } }`, `{ "turbo": { "bits": "bits1_5", … } }`, …)
/// so gRPC, REST, and edge share one dump shape.
///
/// Sanctioned JSON exception (not response-IR): [`VectorSpec::quantization`]
/// is deliberately `serde_json::Value` (see `crate::backend` "Deliberate
/// JSON") so REST, gRPC, and edge share one dump shape. Typed DDL configs
/// still lower via `quantization_config_to_spec`; this JSON only feeds schema
/// metadata, never a query/response envelope.
fn quantization_config_to_json(q: &qdrant::QuantizationConfig) -> Option<serde_json::Value> {
    use qdrant::quantization_config::Quantization;

    let memory = |map: &mut serde_json::Map<String, serde_json::Value>, value: Option<i32>| {
        if let Some(name) = value.and_then(memory_to_str) {
            map.insert("memory".into(), serde_json::Value::String(name.into()));
        }
    };
    match &q.quantization {
        Some(Quantization::Scalar(sq)) => {
            let mut map = serde_json::Map::new();
            // OpenAPI `ScalarQuantizationConfig` requires `type`, always `int8`.
            map.insert("type".into(), serde_json::json!("int8"));
            if let Some(v) = sq.quantile {
                map.insert("quantile".into(), serde_json::json!(v));
            }
            if let Some(v) = sq.always_ram {
                map.insert("always_ram".into(), serde_json::Value::Bool(v));
            }
            memory(&mut map, sq.memory);
            Some(serde_json::json!({ "scalar": map }))
        }
        Some(Quantization::Product(pq)) => {
            let mut map = serde_json::Map::new();
            if let Ok(c) = qdrant::CompressionRatio::try_from(pq.compression) {
                map.insert(
                    "compression".into(),
                    serde_json::Value::String(c.as_str_name().to_string()),
                );
            }
            if let Some(v) = pq.always_ram {
                map.insert("always_ram".into(), serde_json::Value::Bool(v));
            }
            memory(&mut map, pq.memory);
            Some(serde_json::json!({ "product": map }))
        }
        Some(Quantization::Binary(bq)) => {
            let mut map = serde_json::Map::new();
            if let Some(v) = bq.always_ram {
                map.insert("always_ram".into(), serde_json::Value::Bool(v));
            }
            if let Some(enc) = bq.encoding
                && let Ok(e) = qdrant::BinaryQuantizationEncoding::try_from(enc)
            {
                let qql_enc = match e {
                    qdrant::BinaryQuantizationEncoding::OneBit => "one_bit",
                    qdrant::BinaryQuantizationEncoding::TwoBits => "two_bits",
                    qdrant::BinaryQuantizationEncoding::OneAndHalfBits => "one_and_half_bits",
                };
                map.insert("encoding".into(), serde_json::Value::String(qql_enc.into()));
            }
            if let Some(ref qe) = bq.query_encoding
                && let Some(qdrant::binary_quantization_query_encoding::Variant::Setting(s)) =
                    qe.variant
                && let Ok(setting) =
                    qdrant::binary_quantization_query_encoding::Setting::try_from(s)
            {
                let name = match setting {
                    qdrant::binary_quantization_query_encoding::Setting::Binary => "binary",
                    qdrant::binary_quantization_query_encoding::Setting::Scalar4Bits => {
                        "scalar4bits"
                    }
                    qdrant::binary_quantization_query_encoding::Setting::Scalar8Bits => {
                        "scalar8bits"
                    }
                    qdrant::binary_quantization_query_encoding::Setting::Default => "default",
                };
                map.insert(
                    "query_encoding".into(),
                    serde_json::Value::String(name.into()),
                );
            }
            memory(&mut map, bq.memory);
            Some(serde_json::json!({ "binary": map }))
        }
        Some(Quantization::Turboquant(tq)) => {
            let mut map = serde_json::Map::new();
            if let Some(v) = tq.always_ram {
                map.insert("always_ram".into(), serde_json::Value::Bool(v));
            }
            if let Some(bits) = tq.bits
                && let Ok(b) = qdrant::TurboQuantBitSize::try_from(bits)
            {
                // OpenAPI `TurboQuantBitSize` is the string enum, not a number.
                let label = match b {
                    qdrant::TurboQuantBitSize::Bits1 => "bits1",
                    qdrant::TurboQuantBitSize::Bits15 => "bits1_5",
                    qdrant::TurboQuantBitSize::Bits2 => "bits2",
                    qdrant::TurboQuantBitSize::Bits4 => "bits4",
                    qdrant::TurboQuantBitSize::Bits8 => "bits8",
                };
                map.insert("bits".into(), serde_json::Value::String(label.into()));
            }
            memory(&mut map, tq.memory);
            Some(serde_json::json!({ "turbo": map }))
        }
        None => None,
    }
}

/// Extract dump-relevant index options from protobuf params (best-effort).
fn payload_index_params_from_proto(
    params: Option<&qdrant::PayloadIndexParams>,
) -> (serde_json::Map<String, serde_json::Value>, Option<bool>) {
    let mut map = serde_json::Map::new();
    let mut is_tenant = None;
    let Some(params) = params else {
        return (map, is_tenant);
    };
    use qdrant::payload_index_params::IndexParams;
    match &params.index_params {
        Some(IndexParams::KeywordIndexParams(p)) => {
            is_tenant = p.is_tenant;
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if p.prefix.is_some() {
                map.insert("prefix".into(), serde_json::Value::Bool(true));
            }
            // REST carries `is_tenant` inside an index's params too; keep both
            // readers byte-identical.
            if let Some(v) = p.is_tenant {
                map.insert("is_tenant".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.memory.and_then(memory_to_str) {
                map.insert("memory".into(), serde_json::Value::String(v.into()));
            }
        }
        Some(IndexParams::UuidIndexParams(p)) => {
            is_tenant = p.is_tenant;
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.is_tenant {
                map.insert("is_tenant".into(), serde_json::Value::Bool(v));
            }
        }
        Some(IndexParams::TextIndexParams(p)) => {
            if let Some(v) = p.lowercase {
                map.insert("lowercase".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if let Ok(tok) = qdrant::TokenizerType::try_from(p.tokenizer) {
                let name = tok.as_str_name().to_ascii_lowercase();
                if name != "unknowntokenizer" {
                    map.insert("tokenizer".into(), serde_json::Value::String(name));
                }
            }
            if let Some(v) = p.min_token_len {
                map.insert("min_token_len".into(), serde_json::Value::from(v));
            }
            if let Some(v) = p.max_token_len {
                map.insert("max_token_len".into(), serde_json::Value::from(v));
            }
        }
        Some(IndexParams::IntegerIndexParams(p)) => {
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.is_principal {
                map.insert("is_principal".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.memory.and_then(memory_to_str) {
                map.insert("memory".into(), serde_json::Value::String(v.into()));
            }
        }
        Some(IndexParams::FloatIndexParams(p)) => {
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.memory.and_then(memory_to_str) {
                map.insert("memory".into(), serde_json::Value::String(v.into()));
            }
        }
        Some(IndexParams::DatetimeIndexParams(p)) => {
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.memory.and_then(memory_to_str) {
                map.insert("memory".into(), serde_json::Value::String(v.into()));
            }
        }
        Some(IndexParams::GeoIndexParams(p)) => {
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.memory.and_then(memory_to_str) {
                map.insert("memory".into(), serde_json::Value::String(v.into()));
            }
        }
        Some(IndexParams::BoolIndexParams(p)) => {
            if let Some(v) = p.on_disk {
                map.insert("on_disk".into(), serde_json::Value::Bool(v));
            }
            if let Some(v) = p.memory.and_then(memory_to_str) {
                map.insert("memory".into(), serde_json::Value::String(v.into()));
            }
        }
        None => {}
    }
    (map, is_tenant)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_status_maps_to_canonical_names() {
        // Same lowercase names the REST parser reads and edge hardcodes.
        assert_eq!(collection_status_to_str(1), "green");
        assert_eq!(collection_status_to_str(2), "yellow");
        assert_eq!(collection_status_to_str(3), "red");
        assert_eq!(collection_status_to_str(4), "grey");
        // Proto default and out-of-range numbers never leak as digits.
        assert_eq!(collection_status_to_str(0), "unknown");
        assert_eq!(collection_status_to_str(99), "unknown");
    }

    #[test]
    fn grpc_collection_info_reports_canonical_status() {
        let info = qdrant::CollectionInfo {
            status: qdrant::CollectionStatus::Yellow as i32,
            ..Default::default()
        };
        assert_eq!(collection_info_from_grpc(&info).status, "yellow");
    }

    /// Proto configs lower into the same typed plan types REST/edge fill.
    #[test]
    fn grpc_configs_lower_to_typed_plan_types() {
        let hnsw = hnsw_diff_to_spec(&qdrant::HnswConfigDiff {
            m: Some(16),
            memory: Some(qdrant::Memory::Pinned as i32),
            ..Default::default()
        });
        assert_eq!(hnsw.m, Some(16));
        assert_eq!(hnsw.memory, Some(MemoryPlacement::Pinned));

        let scalar = qdrant::QuantizationConfig {
            quantization: Some(qdrant::quantization_config::Quantization::Scalar(
                qdrant::ScalarQuantization {
                    quantile: Some(0.99),
                    always_ram: Some(true),
                    ..Default::default()
                },
            )),
        };
        match quantization_config_to_spec(&scalar).expect("typed scalar") {
            QuantizationConfig::Scalar { scalar } => {
                assert_eq!(scalar.qtype, "int8");
                assert_eq!(
                    scalar.quantile,
                    Some(0.99),
                    "f32 quantile widens through its shortest decimal form"
                );
            }
            other => panic!("expected scalar quantization, got {other:?}"),
        }

        let quant = qdrant::QuantizationConfig {
            quantization: Some(qdrant::quantization_config::Quantization::Turboquant(
                qdrant::TurboQuantization {
                    always_ram: Some(true),
                    bits: Some(qdrant::TurboQuantBitSize::Bits15 as i32),
                    memory: None,
                },
            )),
        };
        match quantization_config_to_spec(&quant).expect("typed turbo") {
            QuantizationConfig::Turbo { turbo } => {
                assert_eq!(turbo.bits.as_deref(), Some("bits1_5"));
                assert_eq!(turbo.always_ram, Some(true));
            }
            other => panic!("expected turbo quantization, got {other:?}"),
        }
    }

    /// Cross-transport lockstep (REST ↔ gRPC), in the spirit of the
    /// runtime↔wasm schema fixture: one collection described as OpenAPI JSON
    /// and as proto `CollectionInfo` must lower to byte-identical
    /// `CollectionSchema` JSON, including the fields gRPC used to drop
    /// (`inline_storage`, `memmap_threshold`, `prevent_unoptimized`,
    /// quantization `memory`) and the OpenAPI turbo bits / inner `type` tags.
    #[test]
    fn grpc_schema_matches_rest_schema_fixture() {
        use std::collections::HashMap;

        let rest = serde_json::json!({
            "config": {
                "params": {
                    "vectors": {
                        "body": {
                            "size": 8,
                            "distance": "Cosine",
                            "on_disk": true,
                            "datatype": "float32",
                            "memory": "cold",
                            "hnsw_config": {"m": 16, "inline_storage": true, "memory": "pinned"},
                            "quantization_config": {
                                "turbo": {"bits": "bits1_5", "always_ram": true, "memory": "cached"}
                            },
                            "multivector_config": {"comparator": "max_sim"},
                        },
                    },
                    "sparse_vectors": {"text": {"modifier": "idf", "index": {"on_disk": true}}},
                    "shard_number": 3,
                    "sharding_method": "custom",
                    "on_disk_payload": true,
                    "replication_factor": 2,
                    "payload": {"memory": "cold"},
                },
                "hnsw_config": {"m": 16, "inline_storage": true, "memory": "pinned"},
                "optimizer_config": {
                    "memmap_threshold": 100000,
                    "prevent_unoptimized": true,
                    "max_optimization_threads": "auto",
                },
                "quantization_config": {
                    "turbo": {"bits": "bits1_5", "always_ram": true, "memory": "cached"}
                },
                "rescoring_strategy": "by_shard",
            },
            "payload_schema": {
                "tenant_id": {"data_type": "keyword", "params": {"is_tenant": true}},
            },
        });

        let quantization = qdrant::QuantizationConfig {
            quantization: Some(qdrant::quantization_config::Quantization::Turboquant(
                qdrant::TurboQuantization {
                    always_ram: Some(true),
                    bits: Some(qdrant::TurboQuantBitSize::Bits15 as i32),
                    memory: Some(qdrant::Memory::Cached as i32),
                },
            )),
        };
        let vector_hnsw = qdrant::HnswConfigDiff {
            m: Some(16),
            inline_storage: Some(true),
            memory: Some(qdrant::Memory::Pinned as i32),
            ..Default::default()
        };
        let proto = qdrant::CollectionInfo {
            config: Some(qdrant::CollectionConfig {
                params: Some(qdrant::CollectionParams {
                    vectors_config: Some(qdrant::VectorsConfig {
                        config: Some(qdrant::vectors_config::Config::ParamsMap(
                            qdrant::VectorParamsMap {
                                map: HashMap::from([(
                                    "body".to_string(),
                                    qdrant::VectorParams {
                                        size: 8,
                                        distance: qdrant::Distance::Cosine as i32,
                                        hnsw_config: Some(vector_hnsw),
                                        quantization_config: Some(quantization),
                                        on_disk: Some(true),
                                        datatype: Some(qdrant::Datatype::Float32 as i32),
                                        memory: Some(qdrant::Memory::Cold as i32),
                                        multivector_config: Some(qdrant::MultiVectorConfig {
                                            comparator: qdrant::MultiVectorComparator::MaxSim
                                                as i32,
                                        }),
                                    },
                                )]),
                            },
                        )),
                    }),
                    sparse_vectors_config: Some(qdrant::SparseVectorConfig {
                        map: HashMap::from([(
                            "text".to_string(),
                            qdrant::SparseVectorParams {
                                modifier: Some(qdrant::Modifier::Idf as i32),
                                index: Some(qdrant::SparseIndexConfig {
                                    on_disk: Some(true),
                                    ..Default::default()
                                }),
                            },
                        )]),
                    }),
                    shard_number: 3,
                    on_disk_payload: true,
                    replication_factor: Some(2),
                    sharding_method: Some(qdrant::ShardingMethod::Custom as i32),
                    payload: Some(qdrant::PayloadStorageParams {
                        memory: Some(qdrant::Memory::Cold as i32),
                    }),
                    ..Default::default()
                }),
                hnsw_config: Some(qdrant::HnswConfigDiff {
                    m: Some(16),
                    inline_storage: Some(true),
                    memory: Some(qdrant::Memory::Pinned as i32),
                    ..Default::default()
                }),
                optimizer_config: Some(qdrant::OptimizersConfigDiff {
                    memmap_threshold: Some(100000),
                    prevent_unoptimized: Some(true),
                    max_optimization_threads: Some(qdrant::MaxOptimizationThreads {
                        variant: Some(qdrant::max_optimization_threads::Variant::Setting(0)),
                    }),
                    ..Default::default()
                }),
                quantization_config: Some(quantization),
                rescoring_strategy: Some(qdrant::RescoringStrategy::RescoringByShard as i32),
                ..Default::default()
            }),
            payload_schema: HashMap::from([(
                "tenant_id".to_string(),
                qdrant::PayloadSchemaInfo {
                    data_type: qdrant::PayloadSchemaType::Keyword as i32,
                    params: Some(qdrant::PayloadIndexParams {
                        index_params: Some(
                            qdrant::payload_index_params::IndexParams::KeywordIndexParams(
                                qdrant::KeywordIndexParams {
                                    is_tenant: Some(true),
                                    ..Default::default()
                                },
                            ),
                        ),
                    }),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };

        let from_rest = serde_json::to_value(crate::backend::schema_from_rest_result(&rest))
            .expect("REST schema serializes");
        let from_grpc = serde_json::to_value(schema_from_grpc_collection(&proto))
            .expect("gRPC schema serializes");
        assert_eq!(
            from_grpc, from_rest,
            "gRPC and REST must report one SHOW COLLECTION shape"
        );

        // Spot-check the converged fields the gRPC reader used to drop or
        // reshape: string turbo bits, no non-OpenAPI inner `type` tags, and
        // the metadata keys.
        assert_eq!(from_rest["quantization"]["turbo"]["bits"], "bits1_5");
        assert_eq!(
            from_rest["vectors"][0]["quantization"]["turbo"]["bits"],
            "bits1_5"
        );
        assert_eq!(from_rest["hnsw"]["inline_storage"], true);
        assert_eq!(from_rest["optimizers"]["memmap_threshold"], 100000);
        assert_eq!(from_rest["optimizers"]["prevent_unoptimized"], true);
        assert_eq!(from_rest["quantization"]["turbo"]["memory"], "cached",);
        assert_eq!(from_rest["params"]["rescoring_strategy"], "by_shard");
    }
}
