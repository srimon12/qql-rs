//! Backend error classification for the migrator.
//!
//! Typed [`QqlError`] codes and HTTP statuses win. Executor reports only carry
//! a message string, so each predicate keeps one narrow text fallback for
//! those untyped paths.

use std::error::Error;

use qql_core::error::QqlError;

/// The typed error behind a boxed error, when it survived as one.
pub(crate) fn as_qql<'a>(err: &'a (dyn Error + 'static)) -> Option<&'a QqlError> {
    err.downcast_ref::<QqlError>()
}

fn status(err: &QqlError) -> Option<u16> {
    err.field("status_code").and_then(|s| s.parse().ok())
}

/// What a failed backend call means for the migrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// The resource already exists (idempotent create succeeded earlier).
    AlreadyExists,
    /// The resource (alias, collection) does not exist.
    NotFound,
    /// FACET needs a payload index on the field.
    MissingIndex,
    /// The backend cannot create custom shard keys (standalone Qdrant).
    ShardKeyUnsupported,
    /// Anything else: propagate.
    Other,
}

/// Classify a boxed error: typed code/status first, then the message fallback.
pub(crate) fn classify(err: &(dyn Error + 'static)) -> Class {
    if let Some(qql) = as_qql(err) {
        let typed = classify_typed(qql);
        if typed != Class::Other {
            return typed;
        }
        return classify_message(&qql.message);
    }
    classify_message(&err.to_string())
}

fn classify_typed(err: &QqlError) -> Class {
    match (err.code.as_ref(), status(err)) {
        ("QQL-BACKEND-COLLECTION-NOT-FOUND", _) | (_, Some(404)) => Class::NotFound,
        (_, Some(409)) => Class::AlreadyExists,
        (_, Some(501)) => Class::ShardKeyUnsupported,
        _ => Class::Other,
    }
}

/// Narrow fallback for executor report messages, which carry no code.
pub(crate) fn classify_message(msg: &str) -> Class {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("already exists") {
        Class::AlreadyExists
    } else if lower.contains("standalone")
        || lower.contains("not implemented")
        || lower.contains("unsupported-shard-key")
        || lower.contains("unsupported_shard_key")
    {
        Class::ShardKeyUnsupported
    } else if lower.contains("index does not exist")
        || lower.contains("no payload index")
        || lower.contains("index required")
    {
        Class::MissingIndex
    } else if lower.contains("not found")
        || lower.contains("doesn't exist")
        || lower.contains("does not exist")
    {
        Class::NotFound
    } else {
        Class::Other
    }
}
