/** QQL landing copy. Lead with the zero-rewrite CLI wedge; the grammar powers it all. */

export const hero = {
	headline: "The missing CLI for Qdrant.",
	lede: "Zero-downtime migrations, diffable backups, REST traffic capture, and EXPLAIN ANALYZE — keep your existing SDK. Built on one typed grammar for Rust, Python, Node, WASM, and edge.",
	eyebrow: "Open source · MIT · v0.6.0",
	specimenTitle: "search.qql",
	specimenMeta: "QQL · MIT",
	specimenRoute: "POST /collections/medical/points/query",
	specimenStatus: "1.2ms",
	primaryCta: { label: "Try the playground", href: "/playground/" },
	secondaryCta: {
		label: "Cluster migration guide",
		href: "/docs/operations/cluster-migration/",
	},
} as const;

export const stats = [
	{ value: "16", label: "CLI commands" },
	{ value: "12", label: "Query forms" },
	{ value: "6", label: "Runtimes & tools" },
	{ value: "2.5 MB", label: "WASM parser, in-browser" },
] as const;

// WASM size = shipped bytes in website/.wasm/qql-wasm/qql_wasm_bg.wasm
// (plain wasm-pack release, no wasm-opt step in build-playground-wasm.mjs).
// Re-measure and re-verify when the wasm crate changes.
export const wasmNote = "2.5 MB parser, in-browser" as const;

export const ops = {
	heading: "Keep your SDK. Fix the painful ops.",
	sub: "Zero code changes in your app. Run QQL from your terminal for upgrades, debugging, and schema reviews.",
	workflows: [
		{
			label: "01 · Migrate",
			title: "Quantize, reshard & cut over",
			cmd: "qql migrate docs --to docs_v2 \\\n  --quantize scalar \\\n  --shard-key-field tenant_id \\\n  --cutover docs --dry-run",
			detail:
				"Cross minor versions, auto-discover shard keys via FACET, resume from fingerprinted checkpoints, verify counts, and swap the alias atomically.",
			href: "/docs/operations/cluster-migration/",
		},
		{
			label: "02 · Debug",
			title: "Capture traffic & profile queries",
			cmd: "qql record --qql-out capture.qql\nqql explain --analyze \\\n  \"QUERY 'timeout' FROM docs LIMIT 5\"",
			detail:
				"Proxy your existing app on :6335 to capture REST calls as QQL, then inspect client phase timings, server time, and hardware usage.",
			href: "/docs/tools/cli/",
		},
		{
			label: "03 · Backup",
			title: "Schema in Git, dumps in storage",
			cmd: "qql dump docs schema.qql --schema-only\nqql dump docs - | zstd > docs.qql.zst",
			detail:
				"Commit tiny, PR-reviewable DDL to Git. Stream full point backups to compressed storage and replay with resumable qql restore.",
			href: "/docs/operations/backup-restore/",
		},
	],
	comparisonHeading: "Snapshots vs qql dump vs qql migrate",
	comparisonNote:
		"Multi-GB collections expand ~2.5–3.5× as plain text floats in qql dump — pipe to zstd for cold backups, commit --schema-only DDL to Git, and use native snapshots for identical-version fast DR restores.",
	comparisonRows: [
		{
			job: "Same-version fast DR restore",
			snapshot: "Best (raw segments)",
			dump: "Slower (rebuilds HNSW)",
			migrate: "Slower (rebuilds HNSW)",
		},
		{
			job: "Cross-minor version leap",
			snapshot: "Consecutive only",
			dump: "Yes",
			migrate: "Yes",
		},
		{
			job: "Change shards or quantization",
			snapshot: "No",
			dump: "Edit DDL, restore",
			migrate: "On the fly (--quantize, --shard-number)",
		},
		{
			job: "Extract filtered tenant subset",
			snapshot: "No",
			dump: "Yes (--where)",
			migrate: "Yes (--where)",
		},
		{
			job: "Git-tracked schema DDL",
			snapshot: "No (binary)",
			dump: "Yes (--schema-only)",
			migrate: "Preview (--dry-run)",
		},
		{
			job: "Crash-safe resume & alias cutover",
			snapshot: "Manual",
			dump: "Resumable restore",
			migrate: "Yes (checkpoint + --cutover)",
		},
		{
			job: "Publish local edge → remote",
			snapshot: "No",
			dump: "Yes",
			migrate: "Yes (qql --edge migrate)",
		},
	],
} as const;

export const problem = {
	heading: "One grammar makes all of it possible.",
	sub: "Dry-run DDL plans, AST-safe restore --to, REST-to-QQL conversion, CI lint, and tenant filter injection all share the same typed AST.",
	guideHref: "/docs/guides/qql-vs-qdrant-json/",
	guideLabel: "Full comparison in the docs",
} as const;

export const pipeline = {
	heading: "How a statement runs.",
	sub: "One pass from source to dispatch. The plan is the contract between every runtime.",
	steps: [
		{
			step: "01",
			title: "Parse",
			detail:
				"qql-core lexes and parses into a typed AST. Malformed clauses fail with a span, never a silent default.",
		},
		{
			step: "02",
			title: "Validate",
			detail:
				"Named vectors resolve against the collection schema. Unknown USING kinds fail closed.",
		},
		{
			step: "03",
			title: "Plan",
			detail:
				"plan() lowers the AST to one transport-neutral PlannedOperation.",
		},
		{
			step: "04",
			title: "Dispatch",
			detail:
				"The same plan projects to REST JSON, gRPC protobuf, or the in-process edge backend.",
		},
	],
} as const;

export const cliInstall = {
	cmd: "curl -fsSL https://raw.githubusercontent.com/srimon12/qql-rs/main/scripts/install.sh | sh",
	display: "curl -fsSL https://…/install.sh | sh",
} as const;

export const language = {
	heading: "One grammar. The whole surface.",
	sub: "Hybrid retrieval, faceting, and formula scoring. Twelve query forms over one typed grammar.",
	footHref: "/docs/language/",
	footLabel: "Language reference",
} as const;

export const getStarted = {
	heading: "One statement. Every runtime.",
	sub: "Same plan, six surfaces: CLI, Python, Node, Rust, WASM, and VS Code.",
	installs: [
		{
			name: "CLI",
			cmd: cliInstall.cmd,
			display: cliInstall.display,
			href: "/docs/getting-started/installation/",
		},
		{ name: "Python", cmd: "pip install pyqql", href: "/docs/sdks/python/" },
		{ name: "Node.js", cmd: "npm i @veristamp/nqql", href: "/docs/sdks/node/" },
		{ name: "Rust", cmd: "cargo add qql qql-core", href: "/docs/sdks/rust/" },
		{
			name: "WASM",
			cmd: "npm i qql-wasm",
			href: "/docs/sdks/wasm/",
			note: wasmNote,
		},
		{ name: "VS Code", cmd: "srimon12.qql-lang", href: "/docs/tools/editors/" },
	],
	footHref: "/docs/getting-started/quickstart/",
	footLabel: "Quickstart",
} as const;

export const cta = {
	heading: "Parse a query in the browser.",
	eyebrow: "WASM parser · MIT",
	body: "The playground runs the real WASM parser locally: tokens, AST, plan and wire JSON. Point it at Docker or your Qdrant URL to execute.",
	primaryCta: { label: "Try the playground", href: "/playground/" },
	secondaryCta: { label: "Read the docs", href: "/docs/" },
} as const;

export const faq = {
	heading: "Questions",
	items: [
		{
			question: "Do I have to replace qdrant-client to use QQL?",
			answer:
				"No. Most teams keep their official SDK in production and use the qql CLI for migrations, diffable backups, traffic capture (qql record/convert), offline CI linting, and EXPLAIN ANALYZE.",
		},
		{
			question: "How is qql migrate different from Qdrant snapshots?",
			answer:
				"Snapshots are fastest for identical-version DR restores. qql migrate streams schema plus points across minor versions, changes shards or quantization on the fly, auto-discovers shard keys via FACET, filters with --where, checkpoints locally, verifies counts, and swaps aliases atomically.",
		},
		{
			question: "Should I commit a full qql dump to Git?",
			answer:
				"No. Multi-GB binary f32 vectors expand ~2.5–3.5× as text floats. Commit qql dump --schema-only (tiny DDL) and .qql query files to Git; pipe full dumps through zstd for cold backups.",
		},
		{
			question: "What does qql explain --analyze do?",
			answer:
				"It executes one statement and reports the plan tree, client phase timings (parse, prepare+plan, dispatch, decode), Qdrant server time, and hardware/inference usage. Warning: Qdrant has no rollback, so write/DDL statements mutate data.",
		},
		{
			question: "Is QQL a SQL dialect?",
			answer:
				"No. QQL borrows SQL's readable shape (QUERY ... FROM ... WHERE ... LIMIT), but each statement plans to Qdrant operations — vector retrieval, filtering, mutations, and collection management — rather than a relational engine.",
		},
		{
			question: "How does multitenancy work?",
			answer:
				"Parse untrusted QQL, then inject a trusted tenant filter into the AST before planning. SHARD routing is a separate locality concern and can run alongside the filter.",
		},
		{
			question: "Which runtimes ship today?",
			// ~2.5 MB = shipped website/.wasm/qql-wasm/qql_wasm_bg.wasm
			// (plain wasm-pack release); re-verify on wasm crate changes.
			answer:
				"Rust crates, native Python and Node.js bindings, a ~2.5 MB WASM package, the qql CLI, and a VS Code extension with live diagnostics.",
		},
		{
			question: "Is it production-ready?",
			answer:
				"It is young: v0.6.0. Fail-closed defaults, OpenAPI contract tests, a conformance corpus, and a public gaps document. The API surface is stabilizing, not frozen.",
		},
	],
} as const;
