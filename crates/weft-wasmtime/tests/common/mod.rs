//! What the component's tests share: the component itself, built once per test binary.

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use weft_wasmtime::Weft;

/// The component, built from the guest crate for wasm32 once per test run, into a
/// target directory of its own so it does not wait on the build this test is part of.
pub fn weft() -> &'static Weft {
    static WEFT: OnceLock<Weft> = OnceLock::new();
    WEFT.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let target = root.join("target").join("component");
        let status = Command::new(env!("CARGO"))
            .current_dir(&root)
            .args(["build", "--release", "-j", "4", "-p", "weft-component"])
            .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
            .arg(&target)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .env_remove("RUSTC_WRAPPER")
            .status()
            .expect("cargo runs");
        assert!(status.success(), "the component builds");
        let module = target.join("wasm32-unknown-unknown/release/weft_component.wasm");
        let bytes = std::fs::read(&module).expect("the component was built");
        Weft::load(&bytes).expect("the component loads")
    })
}
