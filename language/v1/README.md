# QQL 1.0 language contract

This directory is the source of truth for the QQL 1.x language contract
(canonical AST schema `qql.ast/v1`). The **current language version is 1.9**.
The grammar, semantic rules, fixtures, and canonical AST snapshots are
versioned with the supported Rust implementation so a language change and its
implementation cannot drift across repositories.

## Authority

| Artifact | Contract |
|---|---|
| [`grammar.pest`](grammar.pest) | Complete lexical and syntactic acceptance |
| [`spec/semantics.md`](spec/semantics.md) | Type, normalization, and validation rules |
| [`spec/versioning.md`](spec/versioning.md) | Compatibility and evolution policy |
| [`fixtures/valid`](fixtures/valid) | Valid feature scripts |
| [`fixtures/invalid`](fixtures/invalid) | Isolated invalid cases and stable error codes |
| [`fixtures/expected`](fixtures/expected) | Versioned `qql.ast/v1` snapshots |

`grammar.pest` is the only handwritten core syntax grammar. The generated copy
under `crates/qql-core/grammar` must never be edited directly.

The grammar owns syntax only. Collection-schema inference (dense vs sparse vs
multivector flags), embedding, and other schema-dependent validation live in
`qql-embed` / `qql-runtime` and are specified in `spec/semantics.md`.

`USING name AS MULTI` / `AS MULTIVECTOR` is part of the grammar (dense multivector
role). Parse still stores untyped `USING name` with `kind: null` until execution
prep fills roles from the collection schema.

`USING HYBRID [DENSE n] [SPARSE n] [FUSION …]` is accepted on query tails and
lowers to the same `QueryExpr::Hybrid` AST as front-form `QUERY HYBRID TEXT …`.

Product / implementation gaps (edge limits, remaining UX) are tracked in
  [`skills/qql-skill/references/qql-gaps.md`](../../skills/qql-skill/references/qql-gaps.md).

## Contract Map & Protection Matrix

The relationship between the single source of truth (`language/v1/grammar.pest`) and generated or hand-written surfaces is enforced in CI:

| Surface | Nature | Target Location | Protection & CI Gate |
|---|---|---|---|
| Generated Pest Grammar | Derived | `crates/qql-core/grammar/qql.generated.pest` | `qql-grammar-gen check` (CI) |
| VS Code TextMate Syntax | Derived | `editors/vscode/syntaxes/qql.tmLanguage.json` | `qql-grammar-gen check` (CI) |
| VS Code TS Keywords | Derived | `editors/vscode/src/keywords.generated.ts` | `qql-grammar-gen check` (CI) |
| Website TS Keywords | Derived | `website/src/lib/playground/editor/qql-keywords.generated.ts` | `qql-grammar-gen check` (CI) |
| Rust Keyword PHF Map | Derived | `crates/qql-core/src/keywords.generated.rs` | `qql-grammar-gen check` + `cargo check` (CI) |
| Lexer & Token Table | Hand-written | `crates/qql-core/src/token.rs` | `grammar_keywords_in_token_rs` test (CI) |
| Recursive Descent Parser | Hand-written | `crates/qql-core/src/parser/*` | `parser_keywords_exist_in_grammar` test (CI) |
| Fixture Corpus | Hand-written | `language/v1/fixtures/` | `qql-conformance check` (CI) |

## Generation

After changing `grammar.pest`, regenerate the parser input:

```bash
cargo run -p qql-grammar-gen -- generate
```

Then update `qql-core` AST lowering when the new syntax produces new or changed
AST structure. Verify that no generated artifact is stale:

```bash
cargo run -p qql-grammar-gen -- check
```

`language/v1/grammar.pest` is the **language contract** (docs + CI sync via
`qql-grammar-gen`). Production acceptance in `qql-core` is the hand-written
`AstLowerer` only — pest is **not** linked into the runtime parser.

## Conformance

```bash
cargo run -p qql-conformance -- check language/v1
```

Expected result (language 1.8):

```text
conformant: 41 valid files (301 statements), 73 invalid cases, 41 AST snapshots, 41 canonical formats
```

(Counts track the fixture corpus and change as fixtures are added; the live
command above is authoritative.)

Regenerate AST snapshots only for an intentional contract change:

```bash
cargo run -p qql-conformance -- generate language/v1
```

Snapshot generation validates all valid and invalid fixtures before writing.
Generated JSON must be reviewed together with the grammar, lowering, and
fixture diff.

## Change workflow

1. Edit [`grammar.pest`](grammar.pest).
2. Add the smallest valid and invalid fixtures proving the change.
3. Run `qql-grammar-gen generate`.
4. Update qql-core lowering if the AST shape changes.
5. Run qql-core tests and conformance.
6. Regenerate canonical AST snapshots only when intended.
7. Run `qql-grammar-gen check` and review the complete diff.

QQL 1.0 has no compatibility parser. Pre-v1 `SELECT`, `INSERT`, `BOOST`, and
other removed aliases are invalid source.

`USING <field> AS TEXT` (QQL 1.9) runs Qdrant's native `TextQuery` against a
payload field's full-text index instead of embedding the text. With
`CREATE INDEX … TYPE text WITH (scoring = 'bm25')` the field ranks by BM25;
`PARAMS (bm25_k = 1.2, bm25_b = 0.75)` overrides the scorer per query.
