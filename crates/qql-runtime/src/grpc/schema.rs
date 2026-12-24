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

use qql_plan::types::{MemoryPlacement, VectorDatatype};
use qql_plan::{
    BinaryQuantization, HnswConfig, MaxOptimizationThreads, OptimizersConfig, ProductQuantization,
    QuantizationConfig, ScalarQuantization, SparseIndexParams, StrictModeConfig,
    StrictModeMultivector, StrictModeMultivectorConfig, StrictModeSparse, StrictModeSparseConfig,
    TurboQuantization, WalConfig,
};

use super::memory::memory_to_str;
use crate::grpc_route::values::qdrant_value_to_json;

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
                    let index = p.index.as_ref().map(|i| SparseIndexParams {
                        full_scan_threshold: i.full_scan_threshold,
                        on_disk: i.on_disk,
                        memory: i
                            .memory
                            .and_then(memory_to_str)
                            .and_then(MemoryPlacement::parse),
                        datatype: i
                            .datatype
                            .and_then(|v| qdrant::Datatype::try_from(v).ok())
                            .and_then(|dt| VectorDatatype::parse(datatype_to_str(dt))),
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
                id_tracker_memory: params
                    .id_tracker
                    .as_ref()
                    .and_then(|p| p.memory)
                    .and_then(memory_to_str)
                    .map(str::to_string),
                replication_factor: params.replication_factor.map(u64::from),
                write_consistency_factor: params.write_consistency_factor.map(u64::from),
                read_fan_out_factor: params.read_fan_out_factor.map(u64::from),
                read_fan_out_delay_ms: params.read_fan_out_delay_ms,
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
        schema.wal = config.wal_config.as_ref().map(wal_config_to_spec);
        schema.strict_mode = config
            .strict_mode_config
            .as_ref()
            .map(strict_mode_config_to_spec);
        if !config.metadata.is_empty() {
            let mut metadata: Vec<(&String, &qdrant::Value)> = config.metadata.iter().collect();
            metadata.sort_by(|a, b| a.0.cmp(b.0));
            schema.metadata = Some(
                metadata
                    .into_iter()
                    .map(|(k, v)| (k.clone(), qdrant_value_to_json(v)))
                    .collect(),
            );
        }
    }

    for (field, meta) in &info.payload_schema {
        // Unknown proto types stay visible (`unknowntype` / `unknown(<n>)`) so
        // DDL emission fails loudly instead of rebuilding the field as keyword.
        let data_type = qdrant::PayloadSchemaType::try_from(meta.data_type)
            .map(|t| t.as_str_name().to_ascii_lowercase())
            .unwrap_or_else(|_| format!("unknown({})", meta.data_type));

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
    // `UnknownDistance` / out-of-range values stay visible so DDL emission
    // rejects them instead of assuming Cosine.
    let distance = qdrant::Distance::try_from(p.distance)
        .map(|d| d.as_str_name().to_string())
        .unwrap_or_else(|_| format!("unknown({})", p.distance));
    let hnsw = p.hnsw_config.as_ref().map(hnsw_diff_to_spec);
    let quantization = p
        .quantization_config
        .as_ref()
        .and_then(quantization_config_to_spec);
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
        .map(|dt| datatype_to_str(dt).to_string());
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

/// Proto `Datatype` → OpenAPI lowercase name.
fn datatype_to_str(dt: qdrant::Datatype) -> &'static str {
    match dt {
        qdrant::Datatype::Float32 => "float32",
        qdrant::Datatype::Uint8 => "uint8",
        qdrant::Datatype::Float16 => "float16",
        qdrant::Datatype::Turbo4 => "turbo4",
        qdrant::Datatype::Turbo8 => "turbo8",
        qdrant::Datatype::Turbo16 => "turbo16",
        qdrant::Datatype::Default => "default",
    }
}

/// Proto `WalConfigDiff` → typed plan WAL config.
fn wal_config_to_spec(wal: &qdrant::WalConfigDiff) -> WalConfig {
    WalConfig {
        capacity_mb: wal.wal_capacity_mb,
        segments_ahead: wal.wal_segments_ahead,
        retain_closed: wal.wal_retain_closed,
    }
}

/// Proto `StrictModeConfig` → typed plan strict-mode config (all proto fields).
fn strict_mode_config_to_spec(sm: &qdrant::StrictModeConfig) -> StrictModeConfig {
    StrictModeConfig {
        enabled: sm.enabled,
        max_query_limit: sm.max_query_limit.map(u64::from),
        max_timeout: sm.max_timeout.map(u64::from),
        unindexed_filtering_retrieve: sm.unindexed_filtering_retrieve,
        unindexed_filtering_update: sm.unindexed_filtering_update,
        require_tenant_filter: sm.require_tenant_filter,
        search_max_hnsw_ef: sm.search_max_hnsw_ef.map(u64::from),
        search_allow_exact: sm.search_allow_exact,
        search_max_oversampling: sm.search_max_oversampling.map(f32_to_f64),
        upsert_max_batchsize: sm.upsert_max_batchsize,
        search_max_batchsize: sm.search_max_batchsize,
        max_collection_vector_size_bytes: sm.max_collection_vector_size_bytes,
        read_rate_limit: sm.read_rate_limit.map(u64::from),
        write_rate_limit: sm.write_rate_limit.map(u64::from),
        max_collection_payload_size_bytes: sm.max_collection_payload_size_bytes,
        max_points_count: sm.max_points_count,
        filter_max_conditions: sm.filter_max_conditions,
        condition_max_size: sm.condition_max_size,
        multivector_config: sm
            .multivector_config
            .as_ref()
            .map(|mv| StrictModeMultivectorConfig {
                vectors: mv
                    .multivector_config
                    .iter()
                    .map(|(name, cap)| {
                        (
                            name.clone(),
                            StrictModeMultivector {
                                max_vectors: cap.max_vectors,
                            },
                        )
                    })
                    .collect(),
            }),
        sparse_config: sm.sparse_config.as_ref().map(|sp| StrictModeSparseConfig {
            vectors: sp
                .sparse_config
                .iter()
                .map(|(name, cap)| {
                    (
                        name.clone(),
                        StrictModeSparse {
                            max_length: cap.max_length,
                        },
                    )
                })
                .collect(),
        }),
        max_payload_index_count: sm.max_payload_index_count,
        max_resident_memory_percent: sm.max_resident_memory_percent.map(u64::from),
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
/// Protobuf payload index params → the OpenAPI `PayloadSchemaParams` map the
/// REST reader produces (every proto field, so dump/migrate re-emit them).
fn payload_index_params_from_proto(
    params: Option<&qdrant::PayloadIndexParams>,
) -> (serde_json::Map<String, serde_json::Value>, Option<bool>) {
    use qdrant::payload_index_params::IndexParams;
    let mut map = IndexParamMap::default();
    let mut is_tenant = None;
    let Some(index_params) = params.and_then(|p| p.index_params.as_ref()) else {
        return (map.0, is_tenant);
    };
    match index_params {
        IndexParams::KeywordIndexParams(p) => {
            is_tenant = p.is_tenant;
            // REST carries `is_tenant` inside an index's params too; keep both
            // readers byte-identical.
            map.bool("is_tenant", p.is_tenant);
            map.bool("on_disk", p.on_disk);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.bool("prefix", p.prefix.is_some().then_some(true));
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
        }
        IndexParams::UuidIndexParams(p) => {
            is_tenant = p.is_tenant;
            map.bool("is_tenant", p.is_tenant);
            map.bool("on_disk", p.on_disk);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
        }
        IndexParams::TextIndexParams(p) => {
            if let Ok(tok) = qdrant::TokenizerType::try_from(p.tokenizer) {
                let name = tok.as_str_name().to_ascii_lowercase();
                if name != "unknowntokenizer" {
                    map.string("tokenizer", Some(&name));
                }
            }
            map.bool("lowercase", p.lowercase);
            map.u64("min_token_len", p.min_token_len);
            map.u64("max_token_len", p.max_token_len);
            map.bool("on_disk", p.on_disk);
            map.bool("phrase_matching", p.phrase_matching);
            map.bool("ascii_folding", p.ascii_folding);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
            if let Some(stopwords) = &p.stopwords {
                let mut set = serde_json::Map::new();
                if !stopwords.languages.is_empty() {
                    set.insert("languages".into(), stopwords.languages.clone().into());
                }
                if !stopwords.custom.is_empty() {
                    set.insert("custom".into(), stopwords.custom.clone().into());
                }
                map.0
                    .insert("stopwords".into(), serde_json::Value::Object(set));
            }
            if let Some(stemmer) = p.stemmer.as_ref().and_then(|s| s.stemming_params.as_ref()) {
                use qdrant::stemming_algorithm::StemmingParams;
                let value = match stemmer {
                    StemmingParams::Snowball(snowball) => {
                        serde_json::json!({"type": "snowball", "language": snowball.language})
                    }
                    StemmingParams::Disabled(_) => serde_json::json!({"type": "none"}),
                };
                map.0.insert("stemmer".into(), value);
            }
            if let Some(scoring) = &p.scoring {
                let kind = qdrant::TextScoringType::try_from(scoring.r#type)
                    .map(|t| t.as_str_name().to_ascii_lowercase())
                    .unwrap_or_else(|_| format!("unknown({})", scoring.r#type));
                map.0
                    .insert("scoring".into(), serde_json::json!({ "type": kind }));
            }
        }
        IndexParams::IntegerIndexParams(p) => {
            map.bool("lookup", p.lookup);
            map.bool("range", p.range);
            map.bool("is_principal", p.is_principal);
            map.bool("on_disk", p.on_disk);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
        }
        IndexParams::FloatIndexParams(p) => {
            map.bool("is_principal", p.is_principal);
            map.bool("on_disk", p.on_disk);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
        }
        IndexParams::DatetimeIndexParams(p) => {
            map.bool("is_principal", p.is_principal);
            map.bool("on_disk", p.on_disk);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
        }
        IndexParams::GeoIndexParams(p) => {
            map.bool("on_disk", p.on_disk);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
        }
        IndexParams::BoolIndexParams(p) => {
            map.bool("on_disk", p.on_disk);
            map.bool("enable_hnsw", p.enable_hnsw);
            map.memory(p.memory);
            map.string("nested", p.nested.as_deref());
        }
    }
    (map.0, is_tenant)
}

/// Builder for one payload index's OpenAPI params map (unset keys omitted).
#[derive(Default)]
struct IndexParamMap(serde_json::Map<String, serde_json::Value>);

impl IndexParamMap {
    fn bool(&mut self, key: &str, value: Option<bool>) {
        if let Some(value) = value {
            self.0.insert(key.into(), serde_json::Value::Bool(value));
        }
    }

    fn u64(&mut self, key: &str, value: Option<u64>) {
        if let Some(value) = value {
            self.0.insert(key.into(), serde_json::Value::from(value));
        }
    }

    fn string(&mut self, key: &str, value: Option<&str>) {
        if let Some(value) = value {
            self.0
                .insert(key.into(), serde_json::Value::String(value.into()));
        }
    }

    fn memory(&mut self, value: Option<i32>) {
        self.string("memory", value.and_then(memory_to_str));
    }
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

    /// Qdrant 1.20.3 collection fields (params, WAL, strict mode, metadata,
    /// full text-index params) read identically over gRPC and REST.
    #[test]
    fn grpc_and_rest_agree_on_1_20_3_collection_fields() {
        use std::collections::HashMap;

        let rest = serde_json::json!({
            "config": {
                "params": {
                    "vectors": {"size": 4, "distance": "Dot"},
                    "shard_number": 1,
                    "on_disk_payload": false,
                    "write_consistency_factor": 2,
                    "read_fan_out_factor": 3,
                    "read_fan_out_delay_ms": 25,
                    "id_tracker": {"memory": "pinned"},
                },
                "wal_config": {"wal_capacity_mb": 64, "wal_segments_ahead": 1, "wal_retain_closed": 2},
                "strict_mode_config": {
                    "enabled": true,
                    "require_tenant_filter": true,
                    "max_query_limit": 50,
                    "search_max_oversampling": 1.5,
                    "multivector_config": {"colbert": {"max_vectors": 32}},
                },
                "metadata": {"team": "search", "v": 2},
            },
            "payload_schema": {
                "body": {"data_type": "text", "params": {
                    "type": "text",
                    "tokenizer": "word",
                    "lowercase": true,
                    "stopwords": {"languages": ["english"], "custom": ["foo"]},
                    "stemmer": {"type": "snowball", "language": "english"},
                    "scoring": {"type": "bm25"},
                    "phrase_matching": true,
                    "nested": "offers",
                }},
                "n": {"data_type": "integer", "params": {
                    "type": "integer", "lookup": true, "range": false, "enable_hnsw": false,
                }},
            },
        });
        let text = qdrant::TextIndexParams {
            tokenizer: qdrant::TokenizerType::Word as i32,
            lowercase: Some(true),
            stopwords: Some(qdrant::StopwordsSet {
                languages: vec!["english".into()],
                custom: vec!["foo".into()],
            }),
            stemmer: Some(qdrant::StemmingAlgorithm {
                stemming_params: Some(qdrant::stemming_algorithm::StemmingParams::Snowball(
                    qdrant::SnowballParams {
                        language: "english".into(),
                    },
                )),
            }),
            scoring: Some(qdrant::TextScoringParams {
                r#type: qdrant::TextScoringType::Bm25 as i32,
            }),
            phrase_matching: Some(true),
            nested: Some("offers".into()),
            ..Default::default()
        };
        let integer = qdrant::IntegerIndexParams {
            lookup: Some(true),
            range: Some(false),
            enable_hnsw: Some(false),
            ..Default::default()
        };
        let index = |data_type: qdrant::PayloadSchemaType, params| qdrant::PayloadSchemaInfo {
            data_type: data_type as i32,
            params: Some(qdrant::PayloadIndexParams {
                index_params: Some(params),
            }),
            ..Default::default()
        };
        use qdrant::payload_index_params::IndexParams;
        let value = |kind| qdrant::Value { kind: Some(kind) };
        let proto = qdrant::CollectionInfo {
            config: Some(qdrant::CollectionConfig {
                params: Some(qdrant::CollectionParams {
                    vectors_config: Some(qdrant::VectorsConfig {
                        config: Some(qdrant::vectors_config::Config::Params(
                            qdrant::VectorParams {
                                size: 4,
                                distance: qdrant::Distance::Dot as i32,
                                ..Default::default()
                            },
                        )),
                    }),
                    shard_number: 1,
                    write_consistency_factor: Some(2),
                    read_fan_out_factor: Some(3),
                    read_fan_out_delay_ms: Some(25),
                    id_tracker: Some(qdrant::IdTrackerParams {
                        memory: Some(qdrant::Memory::Pinned as i32),
                    }),
                    ..Default::default()
                }),
                wal_config: Some(qdrant::WalConfigDiff {
                    wal_capacity_mb: Some(64),
                    wal_segments_ahead: Some(1),
                    wal_retain_closed: Some(2),
                }),
                strict_mode_config: Some(qdrant::StrictModeConfig {
                    enabled: Some(true),
                    require_tenant_filter: Some(true),
                    max_query_limit: Some(50),
                    search_max_oversampling: Some(1.5),
                    multivector_config: Some(qdrant::StrictModeMultivectorConfig {
                        multivector_config: HashMap::from([(
                            "colbert".to_string(),
                            qdrant::StrictModeMultivector {
                                max_vectors: Some(32),
                            },
                        )]),
                    }),
                    ..Default::default()
                }),
                metadata: HashMap::from([
                    (
                        "team".to_string(),
                        value(qdrant::value::Kind::StringValue("search".into())),
                    ),
                    ("v".to_string(), value(qdrant::value::Kind::IntegerValue(2))),
                ]),
                ..Default::default()
            }),
            payload_schema: HashMap::from([
                (
                    "body".to_string(),
                    index(
                        qdrant::PayloadSchemaType::Text,
                        IndexParams::TextIndexParams(text),
                    ),
                ),
                (
                    "n".to_string(),
                    index(
                        qdrant::PayloadSchemaType::Integer,
                        IndexParams::IntegerIndexParams(integer),
                    ),
                ),
            ]),
            ..Default::default()
        };

        let from_rest = crate::backend::schema_from_rest_result(&rest);
        let from_grpc = schema_from_grpc_collection(&proto);
        assert_eq!(from_grpc, from_rest);
        assert_eq!(
            from_rest.params.id_tracker_memory.as_deref(),
            Some("pinned")
        );
        assert_eq!(
            from_rest
                .strict_mode
                .as_ref()
                .and_then(|s| s.require_tenant_filter),
            Some(true)
        );
        assert_eq!(from_rest.wal.as_ref().and_then(|w| w.capacity_mb), Some(64));
    }

    /// Unknown proto distance / payload types stay visible instead of being
    /// rewritten to Cosine / keyword.
    #[test]
    fn grpc_unknown_types_are_not_defaulted() {
        use std::collections::HashMap;

        let spec = vector_params_to_spec(
            None,
            &qdrant::VectorParams {
                size: 4,
                distance: 99,
                ..Default::default()
            },
        );
        assert_eq!(spec.distance, "unknown(99)");
        let proto = qdrant::CollectionInfo {
            payload_schema: HashMap::from([(
                "x".to_string(),
                qdrant::PayloadSchemaInfo {
                    data_type: 99,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let schema = schema_from_grpc_collection(&proto);
        assert_eq!(schema.payload_indexes[0].data_type, "unknown(99)");
    }
}
