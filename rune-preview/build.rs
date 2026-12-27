fn main() {
    let rc = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/icon.rc");
    let _ = embed_resource::compile(rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
