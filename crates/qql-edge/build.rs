//! Build script for `qql-edge`.
//!
//! Links Apple's clang runtime on macOS so `ort-sys`'s prebuilt CoreML
//! objects resolve `___isPlatformVersionAtLeast` under thin LTO.

use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    // ONNX Runtime's prebuilt CoreML objects call `___isPlatformVersionAtLeast`.
    // Thin LTO drops std's weak definition, so link Apple's compiler runtime
    // archive explicitly on macOS. See pykeio/ort#681.
    let output = Command::new("clang")
        .arg("--print-resource-dir")
        .output()
        .expect("failed to run clang --print-resource-dir");
    assert!(
        output.status.success(),
        "clang --print-resource-dir failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let resource_dir =
        String::from_utf8(output.stdout).expect("clang --print-resource-dir output is not UTF-8");
    let resource_dir = resource_dir.trim();
    println!("cargo:rustc-link-search=native={resource_dir}/lib/darwin");
    println!("cargo:rustc-link-lib=static=clang_rt.osx");
}
