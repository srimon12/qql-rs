//! Typed OpenAPI DDL bodies → QQL AST, for callers that rebuild DDL from
//! collection metadata (`qql dump`, `qql migrate`) instead of a captured
//! request.
//!
//! These are the same fail-closed decoders behind [`crate::convert`]: an
//! unknown distance, index type, tokenizer, stemmer language, or config key
//! is a typed [`ConvertError`], never a guessed default.

use qql_core::ast::{CreateCollectionStmt, CreateIndexStmt};
use serde_json::Value;

use crate::ConvertError;
use crate::decode::{DecodeCtx, ddl, index};
use crate::request::RequestOpts;

/// Decode a `PUT /collections/{collection}` (`CreateCollection`) body into
/// its `CREATE COLLECTION` AST.
///
/// # Errors
///
/// Returns [`ConvertError`] for any field QQL cannot express exactly.
pub fn create_collection_stmt(
    collection: &str,
    body: &Value,
) -> Result<CreateCollectionStmt, ConvertError> {
    let opts = RequestOpts::default();
    ddl::create_collection(
        body,
        DecodeCtx {
            collection,
            opts: &opts,
        },
    )
}

/// Decode a `PUT /collections/{collection}/index` (`CreateFieldIndex`) body
/// into its `CREATE INDEX` AST.
///
/// # Errors
///
/// Returns [`ConvertError`] for an unknown index type or option.
pub fn create_index_stmt(collection: &str, body: &Value) -> Result<CreateIndexStmt, ConvertError> {
    let opts = RequestOpts::default();
    index::create_index(
        body,
        DecodeCtx {
            collection,
            opts: &opts,
        },
    )
}
