fn main() {
    // Rune's native DX12 host builds several large stack frames during cold startup.
    // Keep this executable's reserve at 8 MiB (not a larger initial commit), without
    // changing the installer, tests' libraries, or other target linkers.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rerun-if-changed=native");
        cc::Build::new().cpp(true).file("native/decode.cpp").compile("dewpoint_decode");
        println!("cargo:rustc-link-arg-bin=dewpoint-rune-preview=/STACK:8388608");
    }
    let rc = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/icon.rc");
    let _ = embed_resource::compile(rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
