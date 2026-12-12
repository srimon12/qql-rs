#!/usr/bin/env python3
"""QQL 5-line happy path (Python / pyqql) — offline, no Qdrant server.

Runs in CI: parse → hybrid CTE as text → tenant isolation → bind →
compile → `:rows` ingest shape. Also checks the Qdrant 1.20.x surface on
QQL 1.9: native `AS TEXT` BM25, weighted `FUSION DBSF`, and
`turbo8` / PiPNN collection DDL. Live execution (`Client.execute`,
`Client.upsert_many`) needs a server and is covered by live integration
tests, not here.
"""

import pyqql

# 1. One language for complex retrieval — hybrid fusion as text.
q = """
WITH
  dense  AS (QUERY TEXT 'vector databases' FROM docs USING dense  LIMIT 100),
  sparse AS (QUERY TEXT 'vector databases' FROM docs USING sparse LIMIT 100)
QUERY FUSION RRF FROM docs PREFETCH (dense, sparse) LIMIT 10
"""
assert pyqql.is_valid(q)

# 2. Tenant isolation: inject_filter always; SHARD routes.
stmt = pyqql.parse(q)[0]
stmt.inject_filter("tenant_id", "=", "acme")
stmt.shard_key = "acme"

# 3. Bind + compile offline — the exact REST route, no I/O.
param_q = "QUERY TEXT :q FROM docs WHERE tenant_id = :t LIMIT :lim"
route = pyqql.compile(
    param_q, {"q": "vector databases", "t": "acme", "lim": 10}
)
assert route["method"] == "POST"
assert route["path"] == "/collections/docs/points/query"

# 4. Ingest shape is data, not text: point dicts splice into `:rows`.
# Live: client.upsert_many("docs", rows, batch_size=100).
rows = [
    {"id": 1, "vector": {"dense": [0.1, 0.2, 0.3]}, "tag": "a"},
    {"id": 2, "vector": {"dense": [0.4, 0.5, 0.6]}, "tag": "b"},
]
tpl = pyqql.parse("UPSERT INTO docs VALUES :rows")[0]
bound = tpl.bind({"rows": rows})
assert "id: 1" in str(bound) and "id: 2" in str(bound)
assert callable(pyqql.Client.upsert_many)

# 5. Native BM25 over a payload text index (`USING <field> AS TEXT`).
assert pyqql.is_valid(
    "CREATE INDEX ON COLLECTION docs FOR body TYPE text "
    "WITH (tokenizer = 'word', scoring = 'bm25')"
)
bm25 = pyqql.compile(
    "QUERY TEXT 'vector databases' FROM docs USING body AS TEXT "
    "PARAMS (bm25_k = 1.2, bm25_b = 0.75) LIMIT 10"
)
assert bm25["path"] == "/collections/docs/points/query"

# 6. Weighted DBSF: one weight per PREFETCH leg, in PREFETCH order.
weighted = """
WITH
  dense  AS (QUERY TEXT 'vector databases' FROM docs USING dense  LIMIT 100),
  sparse AS (QUERY TEXT 'vector databases' FROM docs USING sparse LIMIT 100)
QUERY FUSION DBSF FROM docs PREFETCH (dense, sparse)
PARAMS (weights = [0.75, 0.25]) LIMIT 10
"""
assert pyqql.compile(weighted)["payload"]["query"] == {
    "dbsf": {"weights": [0.75, 0.25]}
}

# 7. turbo8 vector storage + PiPNN graph-build controls (server-side DDL).
ddl = pyqql.compile(
    "CREATE COLLECTION docs (dense VECTOR(384, COSINE) "
    "WITH VECTOR (datatype = 'turbo8')) "
    "WITH HNSW (indexing_algorithm = 'auto', indexing_effort = 'medium')"
)
assert ddl["method"] == "PUT" and ddl["path"] == "/collections/docs"

print("quickstart ok: hybrid + isolation + bind + :rows + bm25 + weighted dbsf + ddl")
