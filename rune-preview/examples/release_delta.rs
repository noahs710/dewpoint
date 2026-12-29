use rune_update::delta::{DiffOptions, apply_patch, create_patch};
use std::path::Path;

fn main() -> Result<(), String> {
    let [old, new, patch, check, from, to]: [String; 6] = std::env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "expected old new patch check from_hash to_hash")?;
    let opts = DiffOptions {
        // Release packaging only needs a compact patch; max-level zstd made
        // the publish job spend minutes in single-file compression.
        zstd_level: 3,
        from_sha256: Some(from.clone()),
        to_sha256: Some(to.clone()),
        ..Default::default()
    };
    create_patch(Path::new(&old), Path::new(&new), Path::new(&patch), &opts)?;
    apply_patch(
        Path::new(&old),
        Path::new(&patch),
        Path::new(&check),
        Some(&from),
        Some(&to),
        None,
    )?;
    Ok(())
}
