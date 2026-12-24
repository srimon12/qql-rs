# Convert and migration reference

Deep docs: [convert and record](https://qql.veristamp.in/docs/operations/convert/), [cluster migration](https://qql.veristamp.in/docs/operations/cluster-migration/), [backup and restore](https://qql.veristamp.in/docs/operations/backup-restore/), [edge persistence](https://qql.veristamp.in/docs/edge/persistence/).

## `qql record` + `qql convert`

```bash
qql record --listen 127.0.0.1:6334 --target http://127.0.0.1:6333 --out capture.jsonl --qql-out capture.qql
qql convert --collection docs capture.jsonl
qql convert curl.txt --var TENANT=acme --var COLLECTION=docs
echo '{"ids": [1, "point-2"]}' | qql convert --collection docs
```

- Output is canonical `qql fmt` QQL that re-parses; no compatibility mode. Covers query/groups, scroll, count, facet, points, payload, vectors, upsert, collection/index/shard-key/quota DDL, and `SHOW`.
- Filters convert structurally (`must`→`AND`, `should`→`OR`, `must_not`→`NOT`, `match_text_any`→`MATCH TOKENS`, `substring`→`MATCH SUBSTRING`). Query-batch `on_error` decodes too.
- Unrepresentable input fails with typed `ConvertError` (`UnsupportedEndpoint`, `UndecodableBody`, `InvalidField`, `InvalidJson`, `MissingCollection`), never a silent drop. `--var` substitutes `$NAME`, `${NAME}`, `<NAME>`; curl `-d @file` reads files.
- Workflow: record → convert → `qql check` / `qql explain` → `qql run`.

## `qql migrate` (logical streaming copy)

```bash
qql migrate docs --to docs_copy --dry-run
qql --url grpc://old:6334 migrate docs --target-url grpc://new:6334 --to docs_v2 --cutover docs
qql migrate docs --to docs_copy --recreate --workers 4 --batch-size 128 --quantize turbo --quantize-bits 4
qql migrate docs --to docs_copy --resume
```

- Scroll + upsert into a fresh target (not a snapshot): crosses versions, reshards, requantizes, filters (`--where`). Phases: validate, schema, ingest, optimize restore, verify, cutover. Checkpoints under `.qql-migrate/` (`--resume` / `--restart`).
- Fast-bulk on by default (`--bulk-threshold-kb`, `--no-fast-bulk`). Defaults `--batch-size 128`, `--workers 2`; `--max-rps` caps upserts.
- Sharding: `--shard-key <k>` or `--shard-key-field <f>` with `--on-missing-shard-key error|skip|default=<k>`.
- `--cutover <alias>` swaps the alias after verify; `--drop-source-after-cutover` requires `--cutover`. Full flag table: [cluster migration](https://qql.veristamp.in/docs/operations/cluster-migration/).

## Edge seed and publish

```bash
qql edge bootstrap docs --from http://localhost:6333 [--shard-id 0] [--force] [--json]
qql --edge migrate local_docs --target-url http://server:6333 --to docs
```

- Bootstrap streams a remote shard snapshot, verifies, then swaps it in. Multi-shard sources need `--shard-id` (else `QQL-SNAPSHOT-SHARD`).
- Edge → remote publish works; edge → edge is refused. `qdrant-edge` cannot create snapshots: never copy shard directories; back up via server snapshots or `qql dump`.
- Rust: `qql::snapshots::RemoteSnapshotClient` + `select_shard_id`.

## `qql dump`

```bash
qql dump my_collection output.qql [--batch-size 256] [--bulk-threshold-kb 2000000]
qql run output.qql --stop-on-error
```

The script replays schema, indexes, shard keys, a bulk `ALTER ... WITH OPTIMIZERS (indexing_threshold = ...)`, upserts, then restores the source `indexing_threshold` on its last line (restore by hand if replay stops early).
