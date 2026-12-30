//! Bounded in-memory frame validation for the private QQ HTTP adapter.
use crate::json::Value;
const MAX_DECODED: usize = 1536 * 1024;
pub(crate) const MAX_WIRE: usize = 4 * MAX_DECODED.div_ceil(3) + 16 * 1024;
const MAX_SIDE: u32 = 4096;
pub(crate) struct Image<'a> {
    base64: &'a str,
}
impl Image<'_> {
    pub(crate) fn data_url(&self) -> String {
        format!("data:image/png;base64,{}", self.base64)
    }
}
fn digit(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
fn decode(text: &str, budget: usize) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) || bytes.len() > 4 * budget.div_ceil(3) {
        return None;
    }
    let pad = usize::from(bytes.ends_with(b"=")) + usize::from(bytes.ends_with(b"=="));
    let size = 3 * (bytes.len() / 4) - pad;
    if size > budget {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    for (i, row) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let last = i + 1 == bytes.len() / 4;
        let a = digit(row[0])?;
        let b = digit(row[1])?;
        out.push(a << 2 | b >> 4);
        if last && pad == 2 {
            if b & 15 != 0 || row[2] != b'=' {
                return None;
            }
            continue;
        }
        let c = digit(row[2])?;
        out.push(b << 4 | c >> 2);
        if last && pad == 1 {
            if c & 3 != 0 {
                return None;
            }
            continue;
        }
        out.push(c << 6 | digit(row[3])?);
    }
    Some(out)
}
fn png_size(b: &[u8]) -> Option<u64> {
    if !b.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return None;
    }
    let be = |p: &[u8]| u32::from_be_bytes(p.try_into().expect("verified PNG field size"));
    let head = b.get(16..29)?;
    let (w, h) = (be(&head[..4]), be(&head[4..8]));
    let valid = match head[9] {
        0 => matches!(head[8], 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(head[8], 8 | 16),
        3 => matches!(head[8], 1 | 2 | 4 | 8),
        _ => false,
    };
    if !(1..=MAX_SIDE).contains(&w)
        || !(1..=MAX_SIDE).contains(&h)
        || !valid
        || head[10] != 0
        || head[11] != 0
        || head[12] > 1
    {
        return None;
    }
    // Do not forward APNG controls, compressed metadata, EXIF or text
    // metadata. The bridge submits normalized standalone PNG stills.
    let mut at = 33usize;
    let mut data = false;
    for _ in 0..4096 {
        let row = b.get(at..at.checked_add(8)?)?;
        let n = usize::try_from(be(&row[..4])).ok()?;
        let end = at.checked_add(12)?.checked_add(n)?;
        if end > b.len() {
            return None;
        }
        match &row[4..8] {
            b"IDAT" => data |= n > 0,
            b"IEND" if n == 0 && data && end == b.len() => {
                return Some(u64::from(w) * u64::from(h));
            }
            b"PLTE" | b"tRNS" | b"gAMA" | b"cHRM" | b"sRGB" | b"pHYs" | b"bKGD" | b"sBIT"
                if n <= 1024 => {}
            _ => return None,
        }
        at = end;
    }
    None
}
pub(crate) fn images(value: &Value) -> Option<Vec<Image<'_>>> {
    let rows = value.as_array()?;
    if !(1..=4).contains(&rows.len()) {
        return None;
    }
    let mut remaining = MAX_DECODED;
    let mut pixels = 0u64;
    let mut images = Vec::with_capacity(rows.len());
    for row in rows {
        if !matches!(row,Value::Object(fields) if fields.len()==2)
            || row.get("mime").and_then(Value::as_str) != Some("image/png")
        {
            return None;
        }
        let base64 = row.get("base64").and_then(Value::as_str)?;
        let decoded = decode(base64, remaining)?;
        pixels = pixels.checked_add(png_size(&decoded)?)?;
        if pixels > 12_000_000 {
            return None;
        }
        remaining -= decoded.len();
        images.push(Image { base64 });
    }
    Some(images)
}
#[cfg(test)]
pub(crate) const PNG_TEST: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jZp0AAAAASUVORK5CYII=";
#[cfg(all(test, windows))]
#[path = "qq_media.rs"]
mod native_decoder_fixture;

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn qq_media_wire_accepts_real_wic_normalized_animation_frames() {
        let mut gif = b"GIF89a\x02\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00".to_vec();
        for x in [0, 1] {
            gif.extend([0x21, 0xf9, 4, 4, 10, 0, 0, 0]);
            gif.extend([0x2c, x, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x4c, 1, 0]);
        }
        gif.push(0x3b);
        let prepared = super::native_decoder_fixture::normalize(&gif).unwrap();
        assert_eq!(prepared.frames.len(), 2);
        for frame in prepared.frames {
            assert_eq!(frame.mime, "image/png");
            assert_eq!(super::png_size(&frame.bytes), Some(2));
        }
    }

    use super::*;
    #[test]
    fn qq_media_wire_strict_png_frames_and_limits() {
        let row = |b: &str, m: &str| {
            Value::Object(
                [
                    ("base64".into(), Value::String(b.into())),
                    ("mime".into(), Value::String(m.into())),
                ]
                .into_iter()
                .collect(),
            )
        };
        assert!(images(&Value::Array(vec![row(PNG_TEST, "image/png"); 4])).is_some());
        assert!(images(&Value::Array(vec![row(PNG_TEST, "image/png"); 5])).is_none());
        assert!(images(&Value::Array(vec![row(PNG_TEST, "image/jpeg")])).is_none());
        assert!(
            images(&Value::Array(vec![row(
                "https://example.invalid/image",
                "image/png"
            )]))
            .is_none()
        );
        assert!(decode(&"A".repeat(4 * (MAX_DECODED / 3 + 1)), MAX_DECODED).is_none());
        assert_eq!(png_size(&decode(PNG_TEST, 1000).unwrap()), Some(1));
        assert!(decode(&PNG_TEST.replace("II=", "IJ="), 1000).is_none());
    }
}
