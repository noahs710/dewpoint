use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_PIXELS: u64 = 12_000_000;
const BMP_EDGE: usize = 1_536;

struct Prepared {
    bytes: Vec<u8>,
    extension: &'static str,
    width: u32,
    height: u32,
}
fn le16(b: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(offset..offset + 2)?.try_into().ok()?))
}
fn le32(b: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(offset..offset + 4)?.try_into().ok()?))
}
fn dims(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("Image dimensions exceed the supported local vision limit.".into());
    }
    Ok(())
}
fn stride(w: usize) -> usize { (w * 3 + 3) & !3 }
fn prepare(bytes: Vec<u8>) -> Result<Prepared, String> {
    if bytes.len() > MAX_BYTES { return Err("Image exceeds 32 MiB.".into()); }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        if bytes.len() < 33 || bytes.get(8..12) != Some(&13u32.to_be_bytes()) || bytes.get(12..16) != Some(b"IHDR") {
            return Err("Invalid PNG header.".into());
        }
        let width = u32::from_be_bytes(bytes[16..20].try_into().map_err(|_| "Invalid PNG width")?);
        let height = u32::from_be_bytes(bytes[20..24].try_into().map_err(|_| "Invalid PNG height")?);
        dims(width, height)?;
        return Ok(Prepared { bytes, extension: "png", width, height });
    }
    if !bytes.starts_with(b"BM") || bytes.len() < 54 || le32(&bytes, 14) != Some(40)
        || le16(&bytes, 26) != Some(1) || le16(&bytes, 28) != Some(24) || le32(&bytes, 30) != Some(0) {
        return Err("Choose a PNG or an uncompressed 24-bit BMP image.".into());
    }
    let offset = le32(&bytes, 10).ok_or("Invalid BMP offset")? as usize;
    let width = le32(&bytes, 18).ok_or("Invalid BMP width")? as i32;
    let signed_height = le32(&bytes, 22).ok_or("Invalid BMP height")? as i32;
    if width <= 0 || signed_height == i32::MIN { return Err("Invalid BMP dimensions.".into()); }
    let height = signed_height.unsigned_abs();
    dims(width as u32, height)?;
    let (w, h) = (width as usize, height as usize);
    let src_stride = stride(w);
    let end = offset.checked_add(src_stride.checked_mul(h).ok_or("Invalid BMP size")?).ok_or("Invalid BMP size")?;
    if offset < 54 || end > bytes.len() { return Err("Truncated BMP pixels.".into()); }
    let max = w.max(h);
    let (ow, oh) = if max > BMP_EDGE {
        ((w * BMP_EDGE / max).max(1), (h * BMP_EDGE / max).max(1))
    } else { (w, h) };
    if (ow, oh) == (w, h) {
        return Ok(Prepared { bytes, extension: "bmp", width: w as u32, height: h as u32 });
    }
    // Box average covers each source pixel once. Read rows in stored orientation,
    // preserve BMP top-down vs bottom-up orientation in the output header.
    let dst_stride = stride(ow);
    let mut out = vec![0u8; 54 + dst_stride * oh];
    out[..54].copy_from_slice(&bytes[..54]);
    let len = out.len() as u32;
    out[2..6].copy_from_slice(&len.to_le_bytes());
    out[10..14].copy_from_slice(&54u32.to_le_bytes());
    out[18..22].copy_from_slice(&(ow as i32).to_le_bytes());
    let out_h = if signed_height < 0 { -(oh as i32) } else { oh as i32 };
    out[22..26].copy_from_slice(&out_h.to_le_bytes());
    out[34..38].copy_from_slice(&((dst_stride * oh) as u32).to_le_bytes());
    for y in 0..oh {
        let y0 = y * h / oh;
        let y1 = (y + 1) * h / oh;
        for x in 0..ow {
            let x0 = x * w / ow;
            let x1 = (x + 1) * w / ow;
            let mut sum = [0u32; 3];
            let count = ((y1-y0)*(x1-x0)) as u32;
            for iy in y0..y1 {
                for ix in x0..x1 {
                    let base = offset + iy * src_stride + ix * 3;
                    for c in 0..3 { sum[c] += u32::from(bytes[base+c]); }
                }
            }
            let base = 54 + y * dst_stride + x * 3;
            for c in 0..3 { out[base+c] = ((sum[c] + count/2)/count) as u8; }
        }
    }
    Ok(Prepared { bytes: out, extension: "bmp", width: ow as u32, height: oh as u32 })
}

pub(crate) struct OwnedImage {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    directory: PathBuf,
}
impl OwnedImage {
    pub(crate) fn new(root: &Path, selected: &Path) -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NONCE: AtomicU64 = AtomicU64::new(0);
        let file = std::fs::File::open(selected).map_err(|e| format!("Opening selected image: {e}"))?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() { return Err("Select an ordinary image file.".into()); }
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(|e| format!("Reading selected image: {e}"))?;
        let image = prepare(bytes)?;
        let root = root.join("tmp");
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        for _ in 0..64 {
            let directory = root.join(format!("selected-image-{}-{}", std::process::id(), NONCE.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&directory) {
                Ok(()) => {
                    let owned = Self { path: directory.join(format!("image.{}", image.extension)), width: image.width, height: image.height, directory };
                    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&owned.path).map_err(|e| e.to_string())?;
                    file.write_all(&image.bytes).map_err(|e| e.to_string())?;
                    return Ok(owned);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Could not reserve unique image scratch.".into())
    }
}
impl Drop for OwnedImage {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir(&self.directory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(w: usize, h: usize, color: [u8;3]) -> Vec<u8> {
        let mut bytes = vec![0u8; 54 + stride(w)*h];
        bytes[0..2].copy_from_slice(b"BM");
        let len = bytes.len() as u32;
        bytes[2..6].copy_from_slice(&len.to_le_bytes());
        bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
        bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
        bytes[18..22].copy_from_slice(&(w as u32).to_le_bytes());
        bytes[22..26].copy_from_slice(&(h as u32).to_le_bytes());
        bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
        bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
        for y in 0..h { for x in 0..w { let i=54+y*stride(w)+x*3; bytes[i..i+3].copy_from_slice(&color); } }
        bytes
    }
    #[test]
    fn four_k_bmp_resizes_with_exact_solid_color_and_aspect() {
        let image = fixture(3840, 2160, [13, 127, 231]);
        let input = image.len();
        let output = prepare(image).unwrap();
        assert_eq!((output.width, output.height), (1536, 864));
        assert!(output.bytes.len() < input/6);
        for y in 0..864 { for x in 0..1536 { let i=54+y*stride(1536)+x*3; assert_eq!(&output.bytes[i..i+3], &[13, 127, 231]); } }
    }
    #[test]
    fn small_bmp_unchanged_and_invalid_headers_rejected() {
        let original=fixture(641, 480, [10,30,90]);
        assert_eq!(prepare(original.clone()).unwrap().bytes, original);
        let mut broken=fixture(10, 10, [0;3]); broken.truncate(60);
        assert!(prepare(broken).is_err());
        assert!(prepare(b"not image".to_vec()).is_err());
        let mut png=vec![0u8;33]; png[0..8].copy_from_slice(b"\x89PNG\r\n\x1a\n"); png[8..12].copy_from_slice(&13u32.to_be_bytes()); png[12..16].copy_from_slice(b"IHDR"); png[16..20].copy_from_slice(&u32::MAX.to_be_bytes()); png[20..24].copy_from_slice(&1u32.to_be_bytes());
        assert!(prepare(png).is_err());
    }
    #[test]
    fn area_filter_preserves_average_and_temp_copy_is_cleaned() {
        let mut original = fixture(3072, 2, [0;3]);
        for y in 0..2 { for x in (1..3072).step_by(2) { let i=54+y*stride(3072)+x*3; original[i..i+3].fill(255); } }
        let root = std::env::temp_dir().join(format!("dewpoint-owned-image-fixture-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let original_path = root.join("input.bmp");
        std::fs::write(&original_path, &original).unwrap();
        let owned = OwnedImage::new(&root, &original_path).unwrap();
        assert_eq!((owned.width, owned.height), (1536, 1));
        let converted = std::fs::read(&owned.path).unwrap();
        assert!(converted[54..54+1536*3].iter().all(|b| *b == 128));
        let scratch = owned.path.clone();
        drop(owned);
        assert!(!scratch.exists());
        assert_eq!(std::fs::read(&original_path).unwrap(), original);
        std::fs::remove_file(original_path).unwrap();
        std::fs::remove_dir(root.join("tmp")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
