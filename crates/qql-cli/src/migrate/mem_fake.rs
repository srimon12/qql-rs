//! Test-only in-memory Qdrant for end-to-end migrate runs.
//!
//! Keeps points per collection ordered by numeric id, implements Qdrant's
//! inclusive scroll offset, exact COUNT, upsert (recording how often each id
//! was written), collection/index DDL, and alias changes. Filters are ignored.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use async_trait::async_trait;
use qql::client::{AliasAction, CollectionInfo, QdrantOps};
use qql::executor::{BackendResponse, ExecData, SearchHit};
use qql_core::error::QqlError;
use qql_plan::semantic::{PlanPointId, PlanVectorStruct};
use qql_plan::types::ReadConsistencyParam;
use qql_plan::{
    CreateCollectionRequest, CreateIndexRequest, PlannedOperation, QueryBatchRequest,
    UpdateBatchRequest, UpdateCollectionRequest,
};
use serde_json::Value;

#[derive(Default)]
pub(crate) struct MemCollection {
    pub(crate) info: CollectionInfo,
    pub(crate) points: BTreeMap<u64, Value>,
    pub(crate) upserts: HashMap<u64, usize>,
}

#[derive(Default)]
pub(crate) struct MemState {
    pub(crate) collections: HashMap<String, MemCollection>,
    /// Ingest fails with a transport-free error once this many upsert calls ran.
    pub(crate) fail_upsert_after: Option<usize>,
    pub(crate) upsert_calls: usize,
    /// Every scroll limit requested, in call order.
    pub(crate) scroll_limits: Vec<u64>,
    /// QQL-visible DDL in call order ("create", "drop", "index:<field>").
    pub(crate) ddl: Vec<String>,
}

/// Shared handle so the test can inspect state after the executor owns the ops.
#[derive(Clone, Default)]
pub(crate) struct MemOps(pub(crate) std::sync::Arc<Mutex<MemState>>);

impl MemOps {
    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, MemState> {
        self.0.lock().expect("mem state lock")
    }

    pub(crate) fn seed(&self, name: &str, info: CollectionInfo, points: Vec<Value>) {
        let mut coll = MemCollection {
            info,
            ..MemCollection::default()
        };
        for p in points {
            let id = p["id"].as_u64().expect("numeric fake id");
            coll.points.insert(id, p);
        }
        self.state().collections.insert(name.to_string(), coll);
    }

    pub(crate) fn executor(&self) -> qql::executor::Executor {
        qql::executor::Executor::new(Box::new(self.clone()), None)
    }
}

fn missing(name: &str) -> QqlError {
    QqlError::backend(
        "QQL-BACKEND-COLLECTION-NOT-FOUND",
        format!("Collection `{name}` doesn't exist!"),
        None,
    )
    .with_status(404)
}

fn ok(data: ExecData) -> BackendResponse {
    BackendResponse {
        data,
        telemetry: None,
        batch_error: None,
    }
}

fn hit(point: &Value) -> SearchHit {
    SearchHit {
        id: PlanPointId::Number(point["id"].as_u64().expect("numeric id")),
        score: 0.0,
        payload: point
            .get("payload")
            .and_then(Value::as_object)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        collection: None,
        vector: point
            .get("vector")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value::<PlanVectorStruct>(v.clone()).expect("vector")),
        prefetch: None,
    }
}

#[async_trait]
impl QdrantOps for MemOps {
    async fn list_collections(&self) -> Result<Vec<String>, QqlError> {
        Ok(self.state().collections.keys().cloned().collect())
    }

    async fn collection_exists(&self, name: &str) -> Result<bool, QqlError> {
        Ok(self.state().collections.contains_key(name))
    }

    async fn get_collection_info(&self, name: &str) -> Result<CollectionInfo, QqlError> {
        let state = self.state();
        let coll = state.collections.get(name).ok_or_else(|| missing(name))?;
        let mut info = coll.info.clone();
        info.points_count = coll.points.len() as u64;
        Ok(info)
    }

    async fn create_collection(
        &self,
        name: &str,
        _req: &CreateCollectionRequest,
    ) -> Result<(), QqlError> {
        let mut state = self.state();
        state.ddl.push("create".into());
        state
            .collections
            .insert(name.to_string(), MemCollection::default());
        Ok(())
    }

    async fn update_collection(
        &self,
        _name: &str,
        _req: &UpdateCollectionRequest,
    ) -> Result<(), QqlError> {
        Ok(())
    }

    async fn delete_collection(&self, name: &str) -> Result<(), QqlError> {
        let mut state = self.state();
        state.ddl.push("drop".into());
        state.collections.remove(name);
        Ok(())
    }

    async fn create_field_index(
        &self,
        name: &str,
        req: &CreateIndexRequest,
    ) -> Result<(), QqlError> {
        let mut state = self.state();
        state.ddl.push(format!("index:{}", req.field_name));
        let coll = state
            .collections
            .get_mut(name)
            .ok_or_else(|| missing(name))?;
        let tenant = serde_json::to_value(&req.options)
            .ok()
            .and_then(|o| o.get("is_tenant").and_then(Value::as_bool));
        coll.info
            .schema
            .payload_indexes
            .retain(|idx| idx.field != req.field_name);
        coll.info
            .schema
            .payload_indexes
            .push(qql::backend::PayloadIndexSpec {
                field: req.field_name.clone(),
                data_type: "keyword".into(),
                params: serde_json::Map::new(),
                is_tenant: tenant,
            });
        Ok(())
    }

    async fn delete_field_index(&self, _name: &str, _field: &str) -> Result<(), QqlError> {
        Ok(())
    }

    async fn execute_planned(&self, op: &PlannedOperation) -> Result<BackendResponse, QqlError> {
        match op {
            PlannedOperation::Scroll {
                collection,
                request,
            } => {
                let mut state = self.state();
                let limit = request.limit.unwrap_or(10);
                state.scroll_limits.push(limit);
                let coll = state
                    .collections
                    .get(collection)
                    .ok_or_else(|| missing(collection))?;
                let start = match &request.offset {
                    None => 0,
                    Some(PlanPointId::Number(n)) => *n,
                    Some(other) => panic!("fake only supports numeric offsets: {other:?}"),
                };
                let hits = coll
                    .points
                    .range(start..)
                    .take(limit as usize)
                    .map(|(_, p)| hit(p))
                    .collect();
                Ok(ok(ExecData::Hits(hits)))
            }
            PlannedOperation::Count { collection, .. } => {
                let state = self.state();
                let coll = state
                    .collections
                    .get(collection)
                    .ok_or_else(|| missing(collection))?;
                Ok(ok(ExecData::Count(coll.points.len() as u64)))
            }
            PlannedOperation::Upsert {
                collection,
                request,
                ..
            } => {
                let mut state = self.state();
                state.upsert_calls += 1;
                if state
                    .fail_upsert_after
                    .is_some_and(|limit| state.upsert_calls > limit)
                {
                    return Err(
                        QqlError::backend("QQL-BACKEND-HTTP", "injected crash", None)
                            .with_status(400),
                    );
                }
                let coll = state
                    .collections
                    .get_mut(collection)
                    .ok_or_else(|| missing(collection))?;
                for point in &request.points {
                    let PlanPointId::Number(id) = point.id else {
                        panic!("fake only supports numeric ids");
                    };
                    let json = serde_json::to_value(point).expect("serialize point");
                    coll.points.insert(id, json);
                    *coll.upserts.entry(id).or_default() += 1;
                }
                Ok(ok(ExecData::Mutation {
                    affected: Some(request.points.len() as u64),
                }))
            }
            PlannedOperation::ListShardKeys { .. } => Ok(ok(ExecData::ShardKeys(Vec::new()))),
            PlannedOperation::CreateCollection {
                collection,
                request,
            } => {
                self.create_collection(collection, request).await?;
                Ok(ok(ExecData::Mutation { affected: None }))
            }
            PlannedOperation::DropCollection { collection } => {
                self.delete_collection(collection).await?;
                Ok(ok(ExecData::Mutation { affected: None }))
            }
            PlannedOperation::CreateIndex {
                collection,
                request,
                ..
            } => {
                self.create_field_index(collection, request).await?;
                Ok(ok(ExecData::Mutation { affected: None }))
            }
            PlannedOperation::UpdateCollection { .. } => {
                Ok(ok(ExecData::Mutation { affected: None }))
            }
            other => unimplemented!("MemOps does not implement {other:?}"),
        }
    }

    async fn execute_query_batch(
        &self,
        _collection: &str,
        _batch: &QueryBatchRequest,
        _timeout: Option<u64>,
        _consistency: Option<ReadConsistencyParam>,
    ) -> Result<Vec<BackendResponse>, QqlError> {
        unimplemented!("MemOps does not batch queries")
    }

    async fn execute_update_batch(
        &self,
        _collection: &str,
        _batch: &UpdateBatchRequest,
        _wait: bool,
    ) -> Result<Vec<BackendResponse>, QqlError> {
        unimplemented!("MemOps does not batch updates")
    }

    async fn change_aliases(&self, _actions: &[AliasAction]) -> Result<(), QqlError> {
        Ok(())
    }
}
