//! The component's stack (M23). WebAssembly code keeps its stack in the module's own
//! memory, at a size fixed when the module is linked, and a tree-walking interpreter
//! recurses natively. So the component is linked with a stack of `STACK` bytes, and the
//! interpreter's guard is told the same size (`WEFT_STACK_BYTES`), so that a program
//! that recurses too deeply stops with a diagnostic, not a trap. This reads nothing and
//! writes nothing: it only says how to link.

const STACK: usize = 64 * 1024 * 1024;

fn main() {
    println!("cargo:rustc-env=WEFT_STACK_BYTES={STACK}");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if arch == "wasm32" && os == "unknown" {
        println!("cargo:rustc-link-arg=-zstack-size={STACK}");
    }
}
