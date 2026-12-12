use super::catalog::{is_sparse_alias, resolve_sparse_model};
use super::*;
use fastembed::SparseModel;
use std::path::PathBuf;

#[test]
fn cache_dir_key_empty_for_none() {
    assert_eq!(cache_dir_key(None), "");
}

#[test]
fn cache_dir_key_preserves_path() {
    let p = PathBuf::from("/tmp/my_cache");
    assert_eq!(cache_dir_key(Some(&p)), "/tmp/my_cache");
}

#[test]
fn resolve_sparse_model_splade_default() {
    let m = resolve_sparse_model("").unwrap();
    assert_eq!(m, SparseModel::SPLADEPPV1);
}

#[test]
fn resolve_sparse_model_by_alias() {
    let m = resolve_sparse_model("splade").unwrap();
    assert_eq!(m, SparseModel::SPLADEPPV1);
}

#[test]
fn resolve_sparse_model_by_enum_name() {
    let m = resolve_sparse_model("SPLADEPPV1").unwrap();
    assert_eq!(m, SparseModel::SPLADEPPV1);
}

#[test]
fn resolve_sparse_model_by_model_code() {
    let m = resolve_sparse_model("Qdrant/Splade_PP_en_v1").unwrap();
    assert_eq!(m, SparseModel::SPLADEPPV1);
}

#[test]
fn resolve_sparse_model_bgem3() {
    let m = resolve_sparse_model("bge-m3").unwrap();
    assert_eq!(m, SparseModel::BGEM3);
    let m = resolve_sparse_model("BGEM3").unwrap();
    assert_eq!(m, SparseModel::BGEM3);
    let m = resolve_sparse_model("BAAI/bge-m3").unwrap();
    assert_eq!(m, SparseModel::BGEM3);
}

#[test]
fn resolve_sparse_model_unknown_errors() {
    let e = resolve_sparse_model("nonexistent_model").unwrap_err();
    assert!(e.message.contains("nonexistent_model"));
}

/// `"bm25"` names the built-in encoder, not an ONNX sparse model: resolving it
/// to SPLADE would silently download the wrong model.
#[test]
fn resolve_sparse_model_rejects_bm25_alias() {
    for alias in ["bm25", "BM25", "Qdrant/bm25"] {
        let e = resolve_sparse_model(alias).unwrap_err();
        assert!(e.message.contains("built-in"), "{alias}: {e}");
        assert!(e.message.contains("omit `sparse_model`"), "{alias}: {e}");
    }
    assert!(!is_sparse_alias("bm25"));
    assert!(!is_sparse_alias("Qdrant/bm25"));
}

/// Cached sessions are shared while live and released (then reloaded) once the
/// last holder drops, so an unused model is not pinned in RAM forever.
#[test]
fn load_cached_shares_and_reloads_after_last_drop() {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::cache::ModelCache;

    let cache: ModelCache<u8> = Mutex::new(HashMap::new());
    let loads = AtomicUsize::new(0);
    let key = || ("model".to_string(), String::new());

    let first = load_cached("test", &cache, key(), || {
        loads.fetch_add(1, Ordering::SeqCst);
        Ok(9)
    })
    .expect("first load");
    let second = load_cached("test", &cache, key(), || {
        loads.fetch_add(1, Ordering::SeqCst);
        Ok(9)
    })
    .expect("second load reuses the live session");
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(loads.load(Ordering::SeqCst), 1);

    drop(first);
    drop(second);
    assert_eq!(loads.load(Ordering::SeqCst), 1, "dropping does not reload");
    let third = load_cached("test", &cache, key(), || {
        loads.fetch_add(1, Ordering::SeqCst);
        Ok(9)
    })
    .expect("reload after the last holder dropped");
    assert_eq!(*third.lock().unwrap(), 9);
    assert_eq!(
        loads.load(Ordering::SeqCst),
        2,
        "the dead weak entry must be replaced, not reused"
    );
}

#[test]
fn is_sparse_alias_matches() {
    assert!(is_sparse_alias("splade"));
    assert!(is_sparse_alias("SPLADE"));
    assert!(is_sparse_alias("bge-m3"));
    assert!(is_sparse_alias("bgem3"));
    assert!(!is_sparse_alias("unknown"));
}

#[test]
fn options_default_has_no_sparse_model() {
    let opts = FastEmbedderOptions::default();
    assert!(opts.sparse_model.is_none());
    assert!(opts.model.is_none());
}

#[test]
fn options_with_sparse_model() {
    let opts = FastEmbedderOptions {
        sparse_model: Some("splade".into()),
        ..Default::default()
    };
    assert_eq!(opts.sparse_model.as_deref(), Some("splade"));
}
