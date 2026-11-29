fn main() {
    // `webgpu_ep`: the WebGPU provider is offered, which is the
    // `webgpu` feature everywhere but an Intel Mac and ARM64 Linux. On
    // an Intel Mac the package ships our own build of ONNX Runtime with
    // Core ML and without WebGPU (pyke makes no x86-64 macOS build to
    // take Dawn from); on ARM64 Linux it ships one made from pyke's one
    // build for that target, which has the CPU's provider alone. In
    // either, offering the provider would only fail a session build at
    // every model. A feature cannot default per target, and
    // greycard-ai's dependents take its defaults, so the target turns
    // it off here.
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(webgpu_ep)");
    let feature = std::env::var_os("CARGO_FEATURE_WEBGPU").is_some();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let without = matches!(
        (os.as_str(), arch.as_str()),
        ("macos", "x86_64") | ("linux", "aarch64")
    );
    if feature && !without {
        println!("cargo::rustc-cfg=webgpu_ep");
    }
}
