//! Input header validation and in-memory Windows WIC normalization for QQ vision.
use std::fmt;

pub(crate) const MAX_MEDIA_INPUT: usize = 10 * 1024 * 1024;
pub(crate) const MAX_MEDIA_OUTPUT: usize = 1536 * 1024;
const MAX_STATIC_PIXELS: usize = 12_000_000;
const MAX_STATIC_SIDE: usize = 8192;
const MAX_GIF_CANVAS: usize = 1_500_000;
const MAX_GIF_FRAME_WORK: usize = 24_000_000;
const MAX_GIF_CANVAS_WORK: usize = 32_000_000;
const MAX_GIF_FRAMES: usize = 96;
const STATIC_EDGE: usize = 600;
const GIF_EDGE: usize = 300;
const MAX_OUTPUT_FRAMES: usize = 4;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MediaError {
    Unsupported,
    Malformed,
    TooLarge,
    DecodeUnavailable,
}
impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "unsupported image type or animation",
            Self::Malformed => "invalid or incomplete image",
            Self::TooLarge => "image exceeds safe decode limits",
            Self::DecodeUnavailable => "Windows image codec could not decode this image",
        })
    }
}
impl std::error::Error for MediaError {}
#[derive(Debug)]
pub(crate) struct MediaFrame {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
    pub source_index: usize,
}
#[derive(Debug)]
pub(crate) struct NormalizedMedia {
    pub frames: Vec<MediaFrame>,
    pub source_kind: &'static str,
    pub total_frames: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Png,
    Jpeg,
    Webp,
    Gif,
}
impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
            Self::Gif => "gif",
        }
    }
}
#[derive(Clone, Copy, Debug)]
struct Shape {
    w: usize,
    h: usize,
}
impl Shape {
    fn validate(self, max_pixels: usize, max_side: usize) -> Result<Self, MediaError> {
        if self.w == 0 || self.h == 0 {
            return Err(MediaError::Malformed);
        }
        if self.w > max_side
            || self.h > max_side
            || self.w.checked_mul(self.h).is_none_or(|p| p > max_pixels)
        {
            return Err(MediaError::TooLarge);
        }
        Ok(self)
    }
    fn pixels(self) -> usize {
        self.w * self.h
    }
    fn fit(self, edge: usize) -> Self {
        let m = self.w.max(self.h);
        if m <= edge {
            return self;
        }
        Self {
            w: (self.w * edge / m).max(1),
            h: (self.h * edge / m).max(1),
        }
    }
}
struct Source {
    kind: Kind,
    shape: Shape,
    gif: Option<Gif>,
}
#[derive(Clone, Copy)]
struct GifFrame {
    x: usize,
    y: usize,
    shape: Shape,
    delay: u64,
    disposal: u8,
    transparent: bool,
}
struct Gif {
    frames: Vec<GifFrame>,
    background: [u8; 4],
}

type MediaResult<T> = Result<T, MediaError>;
fn u16le(b: &[u8]) -> usize {
    u16::from_le_bytes([b[0], b[1]]) as usize
}
fn u24le(b: &[u8]) -> usize {
    u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize
}
fn u32le(b: &[u8]) -> usize {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize
}
fn u16be(b: &[u8]) -> usize {
    u16::from_be_bytes([b[0], b[1]]) as usize
}
fn u32be(b: &[u8]) -> usize {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize
}
fn inspect(bytes: &[u8]) -> MediaResult<Source> {
    if bytes.len() > MAX_MEDIA_INPUT {
        return Err(MediaError::TooLarge);
    }
    let (kind, shape, gif) = if bytes.starts_with(PNG_MAGIC) {
        (Kind::Png, png_shape(bytes)?, None)
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        (Kind::Jpeg, jpeg_shape(bytes)?, None)
    } else if bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a") {
        let (s, g) = gif_shape(bytes)?;
        (Kind::Gif, s, Some(g))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        (Kind::Webp, webp_shape(bytes)?, None)
    } else {
        return Err(MediaError::Unsupported);
    };
    let shape = shape.validate(MAX_STATIC_PIXELS, MAX_STATIC_SIDE)?;
    Ok(Source { kind, shape, gif })
}

fn png_shape(b: &[u8]) -> MediaResult<Shape> {
    if b.len() < 45 || u32be(&b[8..12]) != 13 || &b[12..16] != b"IHDR" {
        return Err(MediaError::Malformed);
    }
    let shape = Shape {
        w: u32be(&b[16..20]),
        h: u32be(&b[20..24]),
    }
    .validate(MAX_STATIC_PIXELS, MAX_STATIC_SIDE)?;
    let mut idat = false;
    let mut c = 8usize;
    while let Some(head) = b.get(c..c + 8) {
        let end = c
            .checked_add(12)
            .and_then(|n| n.checked_add(u32be(head)))
            .filter(|&n| n <= b.len())
            .ok_or(MediaError::Malformed)?;
        match &head[4..8] {
            b"acTL" | b"fcTL" | b"fdAT" => return Err(MediaError::Unsupported),
            b"IDAT" => idat = true,
            b"IEND" => {
                return if idat && u32be(head) == 0 && end == b.len() {
                    Ok(shape)
                } else {
                    Err(MediaError::Malformed)
                };
            }
            _ => (),
        }
        c = end;
    }
    Err(MediaError::Malformed)
}
fn jpeg_shape(b: &[u8]) -> MediaResult<Shape> {
    if b.len() < 8 || !b.ends_with(b"\xff\xd9") {
        return Err(MediaError::Malformed);
    }
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xff {
            return Err(MediaError::Malformed);
        }
        while i < b.len() && b[i] == 0xff {
            i += 1
        }
        let marker = *b.get(i).ok_or(MediaError::Malformed)?;
        i += 1;
        if matches!(marker, 0xd8 | 0xd9 | 0xda | 0x00 | 0x01 | 0xd0..=0xd7) {
            return Err(MediaError::Malformed);
        }
        let size = u16be(b.get(i..i + 2).ok_or(MediaError::Malformed)?);
        let chunk = b
            .get(i..i + size)
            .filter(|_| size >= 2)
            .ok_or(MediaError::Malformed)?;
        if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) {
            if chunk.len() < 8 {
                return Err(MediaError::Malformed);
            }
            return Ok(Shape {
                w: u16be(&chunk[5..7]),
                h: u16be(&chunk[3..5]),
            });
        }
        i += size;
    }
    Err(MediaError::Malformed)
}
fn webp_shape(b: &[u8]) -> MediaResult<Shape> {
    if b.len() < 20 || u32le(&b[4..8]).checked_add(8) != Some(b.len()) {
        return Err(MediaError::Malformed);
    }
    let mut c = 12usize;
    let mut declared = None;
    let mut raw = None;
    while let Some(head) = b.get(c..c + 8) {
        let n = u32le(&head[4..8]);
        let end = c
            .checked_add(8)
            .and_then(|x| x.checked_add(n))
            .ok_or(MediaError::Malformed)?;
        let ch = b.get(c + 8..end).ok_or(MediaError::Malformed)?;
        match &head[..4] {
            b"ANIM" | b"ANMF" => return Err(MediaError::Unsupported),
            b"VP8X" => {
                if declared.is_some() || ch.len() != 10 {
                    return Err(MediaError::Malformed);
                }
                if ch[0] & 2 != 0 {
                    return Err(MediaError::Unsupported);
                }
                declared = Some(Shape {
                    w: u24le(&ch[4..7]) + 1,
                    h: u24le(&ch[7..10]) + 1,
                });
            }
            b"VP8 " => {
                if raw.is_some() || ch.len() < 10 || ch[0] & 1 != 0 || &ch[3..6] != b"\x9d\x01\x2a"
                {
                    return Err(MediaError::Malformed);
                }
                raw = Some(Shape {
                    w: u16le(&ch[6..8]) & 0x3fff,
                    h: u16le(&ch[8..10]) & 0x3fff,
                });
            }
            b"VP8L" => {
                if raw.is_some() || ch.len() < 5 || ch[0] != 0x2f || ch[4] >> 5 != 0 {
                    return Err(MediaError::Malformed);
                }
                let bits = u32le(&ch[1..5]);
                raw = Some(Shape {
                    w: (bits & 0x3fff) + 1,
                    h: ((bits >> 14) & 0x3fff) + 1,
                });
            }
            _ => (),
        }
        c = end + (n & 1);
    }
    if c != b.len() {
        return Err(MediaError::Malformed);
    }
    let raw = raw.ok_or(MediaError::Malformed)?;
    if declared.is_some_and(|s| s.w != raw.w || s.h != raw.h) {
        return Err(MediaError::Malformed);
    }
    Ok(raw)
}
fn subblocks(b: &[u8], mut i: usize) -> MediaResult<usize> {
    loop {
        let n = *b.get(i).ok_or(MediaError::Malformed)? as usize;
        i += 1;
        if n == 0 {
            return Ok(i);
        }
        i = i
            .checked_add(n)
            .filter(|&e| e < b.len())
            .ok_or(MediaError::Malformed)?;
    }
}
fn gif_shape(b: &[u8]) -> MediaResult<(Shape, Gif)> {
    if b.len() < 14 {
        return Err(MediaError::Malformed);
    }
    let shape = Shape {
        w: u16le(&b[6..8]),
        h: u16le(&b[8..10]),
    }
    .validate(MAX_GIF_CANVAS, 4096)?;
    let palette_bytes = |flags: u8| {
        if flags & 0x80 != 0 {
            3usize << (usize::from(flags & 7) + 1)
        } else {
            0
        }
    };
    let mut i = 13 + palette_bytes(b[10]);
    if i >= b.len() {
        return Err(MediaError::Malformed);
    }
    let bg_index = usize::from(b[11]);
    let bg = 13 + 3 * bg_index;
    let background = if bg + 3 <= i {
        [b[bg + 2], b[bg + 1], b[bg], 255]
    } else {
        [0; 4]
    };
    let mut frames = Vec::new();
    let mut delay = 10u64;
    let mut disposal = 0u8;
    let mut transparent = false;
    let mut frame_work = 0usize;
    loop {
        let marker = *b.get(i).ok_or(MediaError::Malformed)?;
        i += 1;
        match marker {
            0x3b => {
                return if i == b.len() && !frames.is_empty() {
                    Ok((shape, Gif { frames, background }))
                } else {
                    Err(MediaError::Malformed)
                };
            }
            0x21 => {
                let ext = *b.get(i).ok_or(MediaError::Malformed)?;
                i += 1;
                if ext == 0xf9 {
                    let desc = b.get(i..i + 6).ok_or(MediaError::Malformed)?;
                    if desc[0] != 4 || desc[5] != 0 {
                        return Err(MediaError::Malformed);
                    }
                    disposal = (desc[1] >> 2) & 7;
                    if disposal > 3 {
                        return Err(MediaError::Unsupported);
                    }
                    transparent = desc[1] & 1 != 0;
                    delay = (u16le(&desc[2..4]).clamp(2, 500)) as u64;
                    i += 6;
                } else if ext == 0x01 {
                    return Err(MediaError::Unsupported);
                } else {
                    i = subblocks(b, i)?;
                }
            }
            0x2c => {
                let h = b.get(i..i + 9).ok_or(MediaError::Malformed)?;
                let x = u16le(h);
                let y = u16le(&h[2..4]);
                let patch = Shape {
                    w: u16le(&h[4..6]),
                    h: u16le(&h[6..8]),
                }
                .validate(MAX_GIF_CANVAS, 4096)?;
                if x + patch.w > shape.w || y + patch.h > shape.h {
                    return Err(MediaError::Malformed);
                }
                frame_work = frame_work
                    .checked_add(patch.pixels())
                    .ok_or(MediaError::TooLarge)?;
                if frames.len() >= MAX_GIF_FRAMES
                    || frame_work > MAX_GIF_FRAME_WORK
                    || (frames.len() + 1) * shape.pixels() > MAX_GIF_CANVAS_WORK
                {
                    return Err(MediaError::TooLarge);
                }
                frames.push(GifFrame {
                    x,
                    y,
                    shape: patch,
                    delay,
                    disposal,
                    transparent,
                });
                (delay, disposal, transparent) = (10, 0, false);
                i += 9 + palette_bytes(h[8]);
                let code = *b.get(i).ok_or(MediaError::Malformed)?;
                if !(2..=8).contains(&code) {
                    return Err(MediaError::Malformed);
                }
                i = subblocks(b, i + 1)?;
            }
            _ => return Err(MediaError::Malformed),
        }
    }
}

pub(crate) fn normalize(bytes: &[u8]) -> MediaResult<NormalizedMedia> {
    let source = inspect(bytes)?;
    platform::decode(bytes, source)
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub fn decode(_: &[u8], _: Source) -> MediaResult<NormalizedMedia> {
        Err(MediaError::DecodeUnavailable)
    }
}
#[cfg(windows)]
mod platform {
    use super::*;
    use std::ptr;
    use windows::Win32::{
        Foundation::HGLOBAL,
        Graphics::Imaging::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, STREAM_SEEK_END, STREAM_SEEK_SET,
            StructuredStorage::CreateStreamOnHGlobal,
        },
    };
    struct Apartment(bool);
    impl Apartment {
        fn enter() -> MediaResult<Self> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(Self(true))
            } else if hr.0 as u32 == 0x80010106 {
                Ok(Self(false))
            } else {
                Err(MediaError::DecodeUnavailable)
            }
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() }
            }
        }
    }
    fn wic<T>(v: windows::core::Result<T>) -> MediaResult<T> {
        v.map_err(|_| MediaError::DecodeUnavailable)
    }
    pub fn decode(bytes: &[u8], source: Source) -> MediaResult<NormalizedMedia> {
        let _guard = Apartment::enter()?;
        let factory: IWICImagingFactory =
            wic(unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) })?;
        // Copy into private Windows-owned memory instead of aliasing a Rust
        // read-only slice through the writable COM stream interface.
        let stream = wic(unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) })?;
        let mut written = 0u32;
        wic(unsafe {
            stream
                .Write(
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    Some(&mut written),
                )
                .ok()
        })?;
        if written as usize != bytes.len() {
            return Err(MediaError::DecodeUnavailable);
        }
        wic(unsafe { stream.Seek(0, STREAM_SEEK_SET, None) })?;
        let class = match source.kind {
            Kind::Png => CLSID_WICPngDecoder,
            Kind::Jpeg => CLSID_WICJpegDecoder,
            Kind::Webp => CLSID_WICWebpDecoder,
            Kind::Gif => CLSID_WICGifDecoder,
        };
        let decoder: IWICBitmapDecoder =
            wic(unsafe { CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER) })?;
        wic(unsafe { decoder.Initialize(&stream, WICDecodeMetadataCacheOnDemand) })?;
        let total_frames = wic(unsafe { decoder.GetFrameCount() })? as usize;
        let frames = if let Some(gif) = source.gif {
            if total_frames != gif.frames.len() {
                return Err(MediaError::Malformed);
            }
            animated(&factory, &decoder, source.shape, &gif)?
        } else {
            if total_frames != 1 {
                return Err(MediaError::Unsupported);
            }
            let frame = wic(unsafe { decoder.GetFrame(0) })?;
            let size = actual(&frame)?;
            if size.w != source.shape.w || size.h != source.shape.h {
                return Err(MediaError::Malformed);
            }
            let target = size.fit(STATIC_EDGE);
            let bytes = pixels(&factory, &frame, target, size)?;
            vec![MediaFrame {
                mime: "image/png",
                bytes: png(&factory, target, &bytes)?,
                source_index: 0,
            }]
        };
        if frames.is_empty()
            || frames.len() > MAX_OUTPUT_FRAMES
            || frames.iter().map(|f| f.bytes.len()).sum::<usize>() > MAX_MEDIA_OUTPUT
        {
            return Err(MediaError::TooLarge);
        }
        Ok(NormalizedMedia {
            frames,
            source_kind: source.kind.as_str(),
            total_frames,
        })
    }
    fn actual(src: &IWICBitmapSource) -> MediaResult<Shape> {
        let (mut w, mut h) = (0, 0);
        wic(unsafe { src.GetSize(&mut w, &mut h) })?;
        Shape {
            w: w as usize,
            h: h as usize,
        }
        .validate(MAX_STATIC_PIXELS, MAX_STATIC_SIDE)
    }
    fn pixels(
        factory: &IWICImagingFactory,
        raw: &IWICBitmapSource,
        target: Shape,
        source: Shape,
    ) -> MediaResult<Vec<u8>> {
        let scale = if target.w != source.w || target.h != source.h {
            let scaler = wic(unsafe { factory.CreateBitmapScaler() })?;
            wic(unsafe {
                scaler.Initialize(
                    raw,
                    target.w as u32,
                    target.h as u32,
                    WICBitmapInterpolationModeFant,
                )
            })?;
            Some(scaler)
        } else {
            None
        };
        let input = scale.as_deref().unwrap_or(raw);
        let cv = wic(unsafe { factory.CreateFormatConverter() })?;
        wic(unsafe {
            cv.Initialize(
                input,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
        })?;
        let mut p = vec![0; target.pixels() * 4];
        wic(unsafe { cv.CopyPixels(ptr::null(), (target.w * 4) as u32, &mut p) })?;
        Ok(p)
    }
    fn png(factory: &IWICImagingFactory, shape: Shape, bgra: &[u8]) -> MediaResult<Vec<u8>> {
        if bgra.len() != shape.pixels() * 4 || shape.w > STATIC_EDGE || shape.h > STATIC_EDGE {
            return Err(MediaError::Malformed);
        }
        let m = wic(unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) })?;
        let encoder = wic(unsafe { factory.CreateEncoder(&GUID_ContainerFormatPng, ptr::null()) })?;
        wic(unsafe { encoder.Initialize(&m, WICBitmapEncoderNoCache) })?;
        let (mut target, mut params) = (None, None);
        wic(unsafe { encoder.CreateNewFrame(&mut target, &mut params) })?;
        let target = target.ok_or(MediaError::DecodeUnavailable)?;
        wic(unsafe { target.Initialize(params.as_ref()) })?;
        wic(unsafe { target.SetSize(shape.w as u32, shape.h as u32) })?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        wic(unsafe { target.SetPixelFormat(&mut format) })?;
        if format != GUID_WICPixelFormat32bppBGRA {
            return Err(MediaError::DecodeUnavailable);
        }
        wic(unsafe { target.WritePixels(shape.h as u32, (shape.w * 4) as u32, bgra) })?;
        wic(unsafe { target.Commit() })?;
        wic(unsafe { encoder.Commit() })?;
        let mut end = 0u64;
        wic(unsafe { m.Seek(0, STREAM_SEEK_END, Some(&mut end)) })?;
        if end == 0 || end > MAX_MEDIA_OUTPUT as u64 {
            return Err(MediaError::TooLarge);
        }
        wic(unsafe { m.Seek(0, STREAM_SEEK_SET, None) })?;
        let mut bytes = vec![0; end as usize];
        let mut n = 0u32;
        wic(unsafe {
            m.Read(bytes.as_mut_ptr().cast(), end as u32, Some(&mut n))
                .ok()
        })?;
        if u64::from(n) != end || !bytes.starts_with(PNG_MAGIC) {
            return Err(MediaError::DecodeUnavailable);
        }
        Ok(bytes)
    }
    fn scale_canvas(canvas: &[u8], from: Shape, to: Shape) -> Vec<u8> {
        let mut out = vec![0; to.pixels() * 4];
        for y in 0..to.h {
            for x in 0..to.w {
                let dy = y * from.h / to.h;
                let dx = x * from.w / to.w;
                let a = 4 * (dy * from.w + dx);
                let b = 4 * (y * to.w + x);
                out[b..b + 4].copy_from_slice(&canvas[a..a + 4]);
            }
        }
        out
    }
    fn thumb(canvas: &[u8], shape: Shape) -> Vec<u8> {
        let r = scale_canvas(canvas, shape, shape.fit(22));
        r.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                if p[3] == 0 {
                    [0, 0, 0, 0]
                } else {
                    [p[0], p[1], p[2], p[3]]
                }
            })
            .collect()
    }
    fn difference(a: &[u8], b: &[u8]) -> u64 {
        a.iter()
            .zip(b)
            .map(|(&x, &y)| u64::from(x.abs_diff(y)))
            .sum()
    }
    fn snapshot(
        index: usize,
        shape: Shape,
        target: Shape,
        canvas: &[u8],
        thumb: Vec<u8>,
        score: u64,
    ) -> Candidate {
        Candidate {
            index,
            small: thumb,
            bgra: scale_canvas(canvas, shape, target),
            score,
        }
    }
    struct Candidate {
        index: usize,
        small: Vec<u8>,
        bgra: Vec<u8>,
        score: u64,
    }
    fn hold(best: &mut Option<Candidate>, chosen: &mut Vec<Candidate>) {
        if let Some(b) = best.take()
            && chosen.len() < MAX_OUTPUT_FRAMES
            && !chosen.iter().any(|s| s.small == b.small)
        {
            chosen.push(b)
        }
    }
    fn animated(
        factory: &IWICImagingFactory,
        decoder: &IWICBitmapDecoder,
        shape: Shape,
        gif: &Gif,
    ) -> MediaResult<Vec<MediaFrame>> {
        let target = shape.fit(GIF_EDGE);
        let mut total: u64 = gif.frames.iter().map(|f| f.delay).sum();
        if total == 0 {
            total = 1
        }
        let mut canvas = vec![0; shape.pixels() * 4];
        if !gif.frames.first().is_some_and(|f| f.transparent) {
            for p in canvas.as_chunks_mut::<4>().0 {
                p.copy_from_slice(&gif.background);
            }
        }
        let mut prev_bucket = 0;
        let mut elapsed = 0u64;
        let mut chosen: Vec<Candidate> = Vec::with_capacity(MAX_OUTPUT_FRAMES);
        let mut best: Option<Candidate> = None;
        for (i, f) in gif.frames.iter().enumerate() {
            let bucket = if gif.frames.len() <= 4 {
                i
            } else {
                ((elapsed * 3 / total) as usize) + 1
            };
            elapsed += f.delay;
            if bucket != prev_bucket {
                hold(&mut best, &mut chosen);
                prev_bucket = bucket;
            }
            let frame = wic(unsafe { decoder.GetFrame(i as u32) })?;
            let raw = actual(&frame)?;
            if raw.w != f.shape.w || raw.h != f.shape.h {
                return Err(MediaError::Malformed);
            }
            let bytes = pixels(factory, &frame, raw, raw)?;
            let restore = (f.disposal == 3).then(|| canvas.clone());
            for y in 0..f.shape.h {
                let a = 4 * y * f.shape.w;
                let b = 4 * ((y + f.y) * shape.w + f.x);
                for (src, dst) in bytes[a..a + f.shape.w * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(canvas[b..b + f.shape.w * 4].as_chunks_mut::<4>().0)
                {
                    if src[3] != 0 {
                        dst.copy_from_slice(src);
                    }
                }
            }
            if i == 0 {
                chosen.push(snapshot(
                    i,
                    shape,
                    target,
                    &canvas,
                    thumb(&canvas, shape),
                    0,
                ));
            } else if chosen.len() < MAX_OUTPUT_FRAMES {
                let fingerprint = thumb(&canvas, shape);
                if !chosen.iter().any(|prev| prev.small == fingerprint) {
                    let score = chosen
                        .iter()
                        .map(|c| difference(&c.small, &fingerprint))
                        .min()
                        .unwrap_or(0);
                    if best.as_ref().is_none_or(|p| score > p.score) {
                        best = Some(snapshot(i, shape, target, &canvas, fingerprint, score));
                    }
                }
            }
            if let Some(old) = restore {
                canvas = old;
            } else if f.disposal == 2 {
                let bg = if f.transparent {
                    [0; 4]
                } else {
                    gif.background
                };
                for y in f.y..f.y + f.shape.h {
                    let a = 4 * (y * shape.w + f.x);
                    for p in canvas[a..a + 4 * f.shape.w].as_chunks_mut::<4>().0 {
                        p.copy_from_slice(&bg);
                    }
                }
            }
        }
        hold(&mut best, &mut chosen);
        chosen
            .into_iter()
            .map(|c| {
                png(factory, target, &c.bgra).map(|bytes| MediaFrame {
                    mime: "image/png",
                    bytes,
                    source_index: c.index,
                })
            })
            .collect()
    }
    #[cfg(test)]
    pub(super) fn test_png(w: usize, h: usize, color: [u8; 4]) -> Vec<u8> {
        let _g = Apartment::enter().unwrap();
        let f: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .unwrap();
        png(&f, Shape { w, h }, &color.repeat(w * h)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn gif_two(left_second: u8) -> Vec<u8> {
        let mut v = b"GIF89a\x02\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00".to_vec();
        for (x, px) in [(0, 0x4c), (left_second, 0x4c)] {
            v.extend([0x21, 0xf9, 4, 4, 10, 0, 0, 0]);
            v.extend([0x2c, x, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, px, 1, 0]);
        }
        v.push(0x3b);
        v
    }
    #[test]
    fn bounded_headers_fail_closed() {
        assert!(matches!(
            normalize(&vec![0; MAX_MEDIA_INPUT + 1]),
            Err(MediaError::TooLarge)
        ));
        assert!(matches!(
            normalize(b"GG not an image"),
            Err(MediaError::Unsupported)
        ));
        let mut g = gif_two(1);
        g[6] = 0xff;
        g[7] = 0xff;
        assert!(matches!(normalize(&g), Err(MediaError::TooLarge)));
        let mut off = gif_two(2);
        assert!(matches!(normalize(&off), Err(MediaError::Malformed)));
        off.pop();
        assert!(matches!(normalize(&off), Err(MediaError::Malformed)));
        let mut anim =
            b"RIFF\x16\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00"
                .to_vec();
        assert!(matches!(normalize(&anim), Err(MediaError::Unsupported)));
        anim[4] = 0;
        assert!(matches!(normalize(&anim), Err(MediaError::Malformed)));
    }
    #[cfg(windows)]
    #[test]
    fn off_canvas_updates_are_composited_and_redundant_frames_dropped() {
        let decoded = normalize(&gif_two(1)).unwrap();
        assert_eq!(decoded.total_frames, 2);
        assert_eq!(decoded.source_kind, "gif");
        assert_eq!(decoded.frames.len(), 2);
        assert_eq!(decoded.frames[1].source_index, 1);
        assert_eq!(decoded.frames[1].mime, "image/png");
        let black = platform::test_png(2, 1, [0, 0, 0, 255]);
        assert_eq!(
            decoded.frames[1].bytes, black,
            "second patch must retain the first patch"
        );
        let same = normalize(&gif_two(0)).unwrap();
        assert_eq!(same.total_frames, 2);
        assert_eq!(same.frames.len(), 1);
    }
    #[cfg(windows)]
    #[test]
    fn gif_restore_previous_disposal_is_applied_before_following_patch() {
        let mut v = b"GIF89a\x02\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00".to_vec();
        for (x, px, disp) in [(0, 0x4c, 4), (1, 0x4c, 12), (0, 0x44, 4)] {
            v.extend([0x21, 0xf9, 4, disp, 10, 0, 0, 0]);
            v.extend([0x2c, x, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, px, 1, 0]);
        }
        v.push(0x3b);
        let out = normalize(&v).unwrap();
        assert_eq!(out.frames.len(), 3);
        assert_eq!(out.frames[2].source_index, 2);
        assert_eq!(
            out.frames[2].bytes,
            platform::test_png(2, 1, [255, 255, 255, 255])
        );
    }
    #[cfg(windows)]
    fn synthetic_hex(s: &str) -> Vec<u8> {
        s.as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect()
    }
    #[cfg(windows)]
    #[test]
    fn static_jpeg_is_reencoded_and_webp_fails_safely_when_codec_missing() {
        // 8x8 solid-red synthetic FFmpeg JPEG and WebP fixtures; no user media.
        let jpeg = synthetic_hex(
            "FFD8FFE000104A46494600010200000100010000FFFE00104C61766336322E32382E31303000FFDB0043000804040404040505050505050606060606060606060606060607070708080807070706060707080808080909090808080809090A0A0A0C0C0B0B0E0E0E111114FFC4004C0001010000000000000000000000000000000601010100000000000000000000000000000607100100000000000000000000000000000000110100000000000000000000000000000000FFC00011080008000803012200021100031100FFDA000C03010002110311003F008B004D7F7FFFD9",
        );
        let out = normalize(&jpeg).unwrap();
        assert_eq!(out.source_kind, "jpeg");
        assert_eq!(out.frames.len(), 1);
        assert!(out.frames[0].bytes.starts_with(PNG_MAGIC));
        let webp = synthetic_hex(
            "524946463C000000574542505650382030000000D001009D012A0800080002003425A00274BA01F80003B000FEF0E8F7FF20B96175C8D7FF203FE407FC80FFF8F2000000",
        );
        let w = inspect(&webp).unwrap();
        assert_eq!(w.kind, Kind::Webp);
        assert_eq!((w.shape.w, w.shape.h), (8, 8));
        match normalize(&webp) {
            Ok(out) => {
                assert_eq!(out.frames.len(), 1);
                assert_eq!(out.source_kind, "webp");
                assert!(out.frames[0].bytes.starts_with(PNG_MAGIC));
                eprintln!("native_static_webp=true");
            }
            Err(MediaError::DecodeUnavailable) => eprintln!("native_static_webp=false"),
            other => panic!("unexpected WebP state: {other:?}"),
        }
    }
    #[cfg(windows)]
    #[test]
    fn static_png_is_reencoded_and_stripped_of_container_metadata() {
        let frame = platform::test_png(10, 5, [17, 29, 57, 255]);
        let out = normalize(&frame).unwrap();
        assert_eq!(out.source_kind, "png");
        assert_eq!(out.frames.len(), 1);
        assert_eq!(out.frames[0].bytes, frame);
        assert_eq!(out.frames[0].source_index, 0);
    }
}
