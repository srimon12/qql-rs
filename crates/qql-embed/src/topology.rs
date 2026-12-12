//! Resolve `USING` vector kinds from collection topology before embedding.
//!
//! Language rule: parse leaves untyped targets as `kind: None`. Execution prep
//! fills kinds from the collection schema (dense vs sparse name lists). Call
//! [`resolve_query_vector_kinds`] before [`crate::resolve_embeddings`].
//!
//! Multivector (ColBERT) names are still **dense** for kind purposes; they set
//! [`qql_core::ast::VectorTarget::multi`] so embedding produces `MultiDense`.

use qql_core::ast::{
    Prefetch, PrefetchSource, QueryExpr, QueryInput, QueryStmt, VectorKind, VectorTarget,
    VectorValue,
};
use qql_core::error::QqlError;

/// Maximum `CTE` / `PREFETCH` nesting the synchronous query AST walks
/// descend. Deeper hand-built trees fail closed with `QQL-VALIDATION-NESTING`
/// instead of overflowing the stack: the embedding apply pass is boxed, but
/// the job collect and topology configure passes are plain recursion.
pub(crate) const MAX_NESTING_DEPTH: usize = 64;

/// Depth-guard error shared by the embedding collect and topology configure
/// walks.
pub(crate) fn nesting_depth_error() -> QqlError {
    QqlError::validation(
        "QQL-VALIDATION-NESTING",
        format!(
            "query nesting exceeds the supported depth of {MAX_NESTING_DEPTH} levels; \
             flatten the CTE / PREFETCH chain"
        ),
        None,
    )
}

/// Whether any query target still needs schema-backed kind / name resolution.
///
/// Iterative (explicit work stack): the predicate also runs over hand-built
/// ASTs, where `PREFETCH` / `CTE` nesting depth is unbounded.
pub fn query_needs_kind_resolution(query: &QueryStmt) -> bool {
    let mut stack = vec![query];
    while let Some(query) = stack.pop() {
        if expression_needs_kind(&query.expression, &mut stack) {
            return true;
        }
        stack.extend(query.ctes.iter().map(|cte| &*cte.query));
    }
    false
}

/// Whether this expression's own targets need resolution; nested inline
/// prefetch sub-queries are pushed onto `stack` for the caller's loop.
fn expression_needs_kind<'a>(expression: &'a QueryExpr, stack: &mut Vec<&'a QueryStmt>) -> bool {
    match expression {
        QueryExpr::Nearest {
            using, prefetch, ..
        }
        | QueryExpr::Recommend {
            using, prefetch, ..
        }
        | QueryExpr::Context {
            using, prefetch, ..
        }
        | QueryExpr::Discover {
            using, prefetch, ..
        }
        | QueryExpr::RelevanceFeedback {
            using, prefetch, ..
        }
        | QueryExpr::Rerank {
            using, prefetch, ..
        } => {
            stack.extend(prefetch_queries(prefetch));
            target_needs_kind(using)
        }
        // Cross-encoder has no USING vector; only nested prefetches need topology.
        QueryExpr::CrossRerank { prefetch, .. }
        | QueryExpr::Fusion { prefetch, .. }
        | QueryExpr::Formula { prefetch, .. } => {
            stack.extend(prefetch_queries(prefetch));
            false
        }
        QueryExpr::Hybrid {
            dense_vector,
            sparse_vector,
            ..
        } => dense_vector.is_none() || sparse_vector.is_none(),
        QueryExpr::Points { .. } | QueryExpr::OrderBy { .. } | QueryExpr::SampleRandom => false,
    }
}

/// Inline prefetch sub-queries of one expression, in order. CTE references
/// carry no nodes of their own — their bodies live on the root statement.
fn prefetch_queries(prefetch: &[Prefetch]) -> impl Iterator<Item = &QueryStmt> {
    prefetch
        .iter()
        .filter_map(|prefetch| match &prefetch.source {
            PrefetchSource::Cte(_) => None,
            PrefetchSource::Query(query) => Some(query.as_ref()),
        })
}

/// Dense / sparse / multivector name lists for a collection.
#[derive(Debug, Clone, Default)]
pub struct TopologyNames {
    /// Named dense vectors; empty for a single unnamed default vector.
    pub dense: Vec<String>,
    /// Named sparse vectors.
    pub sparse: Vec<String>,
    /// Subset of dense names that have multivector config (ColBERT-style).
    pub multivector: Vec<String>,
}

/// Fill `USING` kinds (and omitted targets) from collection topology.
///
/// An empty dense list with an empty sparse list is treated as Qdrant's
/// unnamed default dense vector.
pub fn resolve_query_vector_kinds(
    collection: &str,
    query: &mut QueryStmt,
    topology: &TopologyNames,
) -> Result<(), QqlError> {
    let topo = QueryTopology::from_names(topology);
    configure_query(collection, query, &topo)
}

/// Convenience when only dense/sparse lists are known (no multivector flags).
pub fn resolve_query_vector_kinds_simple(
    collection: &str,
    query: &mut QueryStmt,
    dense: &[String],
    sparse: &[String],
) -> Result<(), QqlError> {
    resolve_query_vector_kinds(
        collection,
        query,
        &TopologyNames {
            dense: dense.to_vec(),
            sparse: sparse.to_vec(),
            multivector: Vec::new(),
        },
    )
}

#[derive(Debug)]
struct QueryTopology {
    dense: Vec<String>,
    sparse: Vec<String>,
    multivector: Vec<String>,
}

impl QueryTopology {
    fn from_names(names: &TopologyNames) -> Self {
        let mut dense = names.dense.clone();
        let sparse = names.sparse.clone();
        let multivector = names.multivector.clone();
        if dense.is_empty() && sparse.is_empty() {
            dense.push(String::new());
        }
        Self {
            dense,
            sparse,
            multivector,
        }
    }

    fn all(&self) -> impl Iterator<Item = &str> {
        self.dense.iter().chain(&self.sparse).map(String::as_str)
    }

    fn is_multi(&self, name: &str) -> bool {
        self.multivector.iter().any(|n| n == name)
    }

    fn select(&self, kind: Option<VectorKind>) -> Option<(&str, VectorKind)> {
        let (candidates, kind) = match kind {
            Some(kind @ VectorKind::Dense) => (&self.dense, kind),
            Some(kind @ VectorKind::Sparse) => (&self.sparse, kind),
            // A text field is never inferred from the vector topology.
            Some(VectorKind::Text) => return None,
            None => {
                if self.dense.len() + self.sparse.len() == 1 {
                    return self
                        .dense
                        .first()
                        .map(|name| (name.as_str(), VectorKind::Dense))
                        .or_else(|| {
                            self.sparse
                                .first()
                                .map(|name| (name.as_str(), VectorKind::Sparse))
                        });
                }
                return None;
            }
        };
        // `kind` is bound by value in the match above, so no `expect` is
        // needed across the closure boundary.
        (candidates.len() == 1).then(|| (candidates[0].as_str(), kind))
    }

    fn kind_of(&self, name: &str) -> Option<VectorKind> {
        if self.dense.iter().any(|candidate| candidate == name) {
            Some(VectorKind::Dense)
        } else if self.sparse.iter().any(|candidate| candidate == name) {
            Some(VectorKind::Sparse)
        } else {
            None
        }
    }
}

fn target_needs_kind(target: &Option<VectorTarget>) -> bool {
    needs_kind_resolution(target) || needs_multi_upgrade(target)
}

/// Pure check: the target still lacks a schema-resolved kind (`USING` omitted
/// or `AS` kind not yet filled from topology). No schema access.
fn needs_kind_resolution(target: &Option<VectorTarget>) -> bool {
    match target {
        None => true,
        Some(t) => t.kind.is_none(),
    }
}

/// Schema-dependent check: a dense target whose multivector flag is unset may
/// still need a topology re-walk that upgrades it to multi. This is why
/// `query_needs_kind_resolution` stays true for fully kind-resolved dense
/// queries — the re-walk itself is cheap (no embedding I/O).
fn needs_multi_upgrade(target: &Option<VectorTarget>) -> bool {
    matches!(
        target,
        Some(t) if t.kind == Some(VectorKind::Dense) && !t.multi
    )
}

fn configure_query(
    collection: &str,
    query: &mut QueryStmt,
    topology: &QueryTopology,
) -> Result<(), QqlError> {
    configure_query_at(collection, query, topology, 0)
}

fn configure_query_at(
    collection: &str,
    query: &mut QueryStmt,
    topology: &QueryTopology,
    depth: usize,
) -> Result<(), QqlError> {
    if depth > MAX_NESTING_DEPTH {
        return Err(nesting_depth_error());
    }
    for cte in &mut query.ctes {
        configure_query_at(collection, &mut cte.query, topology, depth + 1)?;
    }
    configure_expr(collection, &mut query.expression, topology, depth)
}

fn configure_expr(
    collection: &str,
    expression: &mut QueryExpr,
    topology: &QueryTopology,
    depth: usize,
) -> Result<(), QqlError> {
    match expression {
        QueryExpr::Nearest {
            input,
            using,
            prefetch,
            ..
        } => {
            resolve_using(collection, using, input_kind(input), topology)?;
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::Recommend {
            positive,
            negative,
            using,
            prefetch,
            ..
        } => {
            let kind = merge_input_kinds(positive.iter().chain(negative.iter()))?;
            resolve_using(collection, using, kind, topology)?;
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::Context {
            pairs,
            using,
            prefetch,
        } => {
            let kind = merge_input_kinds(
                pairs
                    .iter()
                    .flat_map(|pair| [&pair.positive, &pair.negative]),
            )?;
            resolve_using(collection, using, kind, topology)?;
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::Discover {
            target,
            context,
            using,
            prefetch,
        } => {
            let kind = merge_input_kinds(
                core::iter::once(&*target).chain(
                    context
                        .iter()
                        .flat_map(|pair| [&pair.positive, &pair.negative]),
                ),
            )?;
            resolve_using(collection, using, kind, topology)?;
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::RelevanceFeedback {
            target,
            feedback,
            using,
            prefetch,
            ..
        } => {
            let kind = merge_input_kinds(
                core::iter::once(&*target).chain(feedback.iter().map(|item| &item.example)),
            )?;
            resolve_using(collection, using, kind, topology)?;
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::Fusion { prefetch, .. } | QueryExpr::Formula { prefetch, .. } => {
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::Rerank {
            using, prefetch, ..
        } => {
            resolve_using(collection, using, Some(VectorKind::Dense), topology)?;
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::CrossRerank { prefetch, .. } => {
            configure_prefetches(collection, prefetch, topology, depth)
        }
        QueryExpr::Hybrid {
            dense_vector,
            sparse_vector,
            ..
        } => {
            resolve_required_vector(collection, dense_vector, &topology.dense, "dense")?;
            resolve_required_vector(collection, sparse_vector, &topology.sparse, "sparse")
        }
        QueryExpr::Points { .. } | QueryExpr::OrderBy { .. } | QueryExpr::SampleRandom => Ok(()),
    }
}

fn configure_prefetches(
    collection: &str,
    prefetches: &mut [Prefetch],
    topology: &QueryTopology,
    depth: usize,
) -> Result<(), QqlError> {
    for prefetch in prefetches {
        if let PrefetchSource::Query(query) = &mut prefetch.source {
            configure_query_at(collection, query, topology, depth + 1)?;
        }
    }
    Ok(())
}

fn input_kind(input: &QueryInput) -> Option<VectorKind> {
    match input {
        // Text/image/object/point kinds are filled from USING / schema before embed.
        QueryInput::Text { .. }
        | QueryInput::Image { .. }
        | QueryInput::Object { .. }
        | QueryInput::Point(_)
        | QueryInput::Param(..)
        | QueryInput::PositionalParam(..)
        | QueryInput::Vector(VectorValue::Param(..) | VectorValue::PositionalParam(..)) => None,
        QueryInput::Vector(VectorValue::Dense(_) | VectorValue::MultiDense(_)) => {
            Some(VectorKind::Dense)
        }
        QueryInput::Vector(VectorValue::Sparse { .. }) => Some(VectorKind::Sparse),
        // Per-point inference values never appear as query inputs through the
        // supported paths; hand-built ASTs resolve their kind from schema.
        QueryInput::Vector(
            VectorValue::Document { .. } | VectorValue::Image { .. } | VectorValue::Object { .. },
        ) => None,
    }
}

fn merge_input_kinds<'a>(
    inputs: impl IntoIterator<Item = &'a QueryInput>,
) -> Result<Option<VectorKind>, QqlError> {
    let mut resolved = None;
    for input in inputs {
        let Some(kind) = input_kind(input) else {
            continue;
        };
        if resolved.is_some_and(|current| current != kind) {
            return Err(QqlError::validation(
                "QQL-VALIDATION-VECTOR-KIND",
                "query inputs cannot mix dense and sparse vector values",
                None,
            ));
        }
        resolved = Some(kind);
    }
    Ok(resolved)
}

/// Fill a `USING` target's kind (and omitted targets) from collection topology.
///
/// Carve-out (deliberate, offline/mock-friendly): when the target names a
/// vector that is **not** on the collection topology but already declares an
/// `AS` kind, resolution keeps the declared kind and returns `Ok` instead of
/// failing closed. This lets offline-built queries (no collection schema
/// fetched yet) and hand-built mock topologies embed without a round trip.
/// A typo'd vector name in this situation embeds against a nonexistent vector
/// rather than erroring — callers that want fail-closed behavior must resolve
/// against the real collection schema first. Unknown names *without* a
/// declared kind still fail with [`QQL-UNKNOWN-VECTOR`](unknown_vector_error).
fn resolve_using(
    collection: &str,
    using: &mut Option<VectorTarget>,
    required_kind: Option<VectorKind>,
    topology: &QueryTopology,
) -> Result<(), QqlError> {
    if let Some(target) = using {
        // `AS TEXT` names a payload field with a full-text index, not a
        // vector: vector topology does not apply (native TextQuery).
        if target.kind == Some(VectorKind::Text) {
            return Ok(());
        }
        let Some(actual_kind) = topology.kind_of(&target.name) else {
            // Name not on the collection topology.
            // Keep an already-declared AS kind (offline / empty mock schema).
            // Only error when kind is still unknown.
            if target.kind.is_some() {
                return Ok(());
            }
            let available: Vec<String> = topology.all().map(str::to_string).collect();
            return Err(unknown_vector_error(collection, &target.name, &available));
        };
        if target.kind.is_some_and(|hint| hint != actual_kind)
            || required_kind.is_some_and(|required| required != actual_kind)
        {
            return Err(vector_kind_error(collection, &target.name, actual_kind));
        }
        // Explicit AS MULTI stays multi; schema may upgrade dense → multi.
        if topology.is_multi(&target.name) {
            target.multi = true;
        }
        if target.multi && actual_kind != VectorKind::Dense {
            return Err(QqlError::execution(
                "QQL-VECTOR-KIND",
                format!(
                    "Vector '{}' in collection '{collection}' cannot be multivector (not dense)",
                    target.name
                ),
                None,
            ));
        }
        target.kind = Some(actual_kind);
        return Ok(());
    }
    let Some((name, kind)) = topology.select(required_kind) else {
        return Err(missing_using_error(collection, topology));
    };
    if !name.is_empty() {
        *using = Some(VectorTarget {
            name: name.to_string(),
            kind: Some(kind),
            multi: topology.is_multi(name),
        });
    }
    Ok(())
}

fn resolve_required_vector(
    collection: &str,
    vector: &mut Option<String>,
    available: &[String],
    kind: &str,
) -> Result<(), QqlError> {
    if let Some(name) = vector.as_deref() {
        if available.iter().any(|candidate| candidate == name) {
            return Ok(());
        }
        return Err(unknown_vector_error(collection, name, available));
    }
    if available.len() != 1 || available[0].is_empty() {
        return Err(QqlError::execution(
            "QQL-MISSING-USING",
            format!(
                "Collection '{collection}' does not have exactly one named {kind} vector. Specify the {kind} vector explicitly. Available {kind} vectors: {}",
                display_names(available)
            ),
            None,
        ));
    }
    *vector = Some(available[0].clone());
    Ok(())
}

fn missing_using_error(collection: &str, topology: &QueryTopology) -> QqlError {
    let names: Vec<String> = topology.all().map(str::to_string).collect();
    QqlError::execution(
        "QQL-MISSING-USING",
        format!(
            "Collection '{collection}' has an ambiguous vector topology. Add USING <vector_name>. Available vectors: {}",
            display_names(&names)
        ),
        None,
    )
}

fn vector_kind_error(collection: &str, name: &str, actual: VectorKind) -> QqlError {
    QqlError::execution(
        "QQL-VECTOR-KIND",
        format!(
            "Vector '{name}' in collection '{collection}' is {}, which is incompatible with this query",
            match actual {
                VectorKind::Dense => "dense",
                VectorKind::Sparse => "sparse",
                VectorKind::Text => "a text field",
            }
        ),
        None,
    )
}

fn unknown_vector_error(collection: &str, name: &str, available: &[String]) -> QqlError {
    QqlError::execution(
        "QQL-UNKNOWN-VECTOR",
        format!(
            "Collection '{collection}' has no vector named '{name}'. Available vectors: {}",
            display_names(available)
        ),
        None,
    )
}

fn display_names(names: &[String]) -> String {
    names
        .iter()
        .map(|name| if name.is_empty() { "<default>" } else { name })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Error when text must be embedded but `USING` has no resolved kind.
pub fn unknown_using_kind_error(name: &str) -> QqlError {
    QqlError::execution(
        "QQL-VECTOR-KIND",
        format!(
            "vector kind for '{name}' is unknown; use `USING {name} AS DENSE|SPARSE|MULTI` or resolve kinds from the collection schema before embedding"
        ),
        None,
    )
}
