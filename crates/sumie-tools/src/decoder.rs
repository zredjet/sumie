//! 照合の道具の画像のデコーダ（M3 の C7。ADR-172・ADR-113 (6)）：Kura と同じ版の PNG（`png =0.18.1`）・JPEG（`zune-jpeg
//! =0.5.15`、SIMD なし）・GIF（`gif =0.14.2`、最初の枠）で読み、乗算済みの RGBA8（`(c × a + 127) / 255`）にする。
//!
//! 形式は中身の頭のバイトで決める（Chrome も MIME の型に依らず中身で読む）。本番に入らない（道具だけ）。

use std::io::Cursor;

/// 識別子（報告に入る）。
pub const ID: &str = "sumie-tools/png-0.18.1+zune-jpeg-0.5.15+gif-0.14.2/1";

/// 道具のデコーダ。
pub struct ToolDecoder;

/// 乗算しない RGBA8 の画像。
struct Straight {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

fn kind(data: &[u8]) -> Option<u8> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(0)
    } else if data.starts_with(&[0xFF, 0xD8]) {
        Some(1)
    } else if data.starts_with(b"GIF8") {
        Some(2)
    } else {
        None
    }
}

fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    let dec = png18::Decoder::new(Cursor::new(data));
    let r = dec.read_info().ok()?;
    let i = r.info();
    Some((i.width, i.height))
}

fn png_read(data: &[u8]) -> Option<Straight> {
    let mut dec = png18::Decoder::new(Cursor::new(data));
    dec.set_transformations(png18::Transformations::EXPAND | png18::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0u8; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    let n = (w as usize) * (h as usize);
    let mut px = vec![0u8; n * 4];
    let stride = info.line_size;
    for y in 0..h as usize {
        let row = &buf[y * stride..];
        for x in 0..w as usize {
            let o = &mut px[(y * w as usize + x) * 4..][..4];
            match info.color_type {
                png18::ColorType::Grayscale => o.copy_from_slice(&[row[x], row[x], row[x], 255]),
                png18::ColorType::GrayscaleAlpha => {
                    o.copy_from_slice(&[row[x * 2], row[x * 2], row[x * 2], row[x * 2 + 1]])
                }
                png18::ColorType::Rgb => o.copy_from_slice(&[row[x * 3], row[x * 3 + 1], row[x * 3 + 2], 255]),
                png18::ColorType::Rgba => o.copy_from_slice(&row[x * 4..x * 4 + 4]),
                png18::ColorType::Indexed => return None,
            }
        }
    }
    Some(Straight { w, h, px })
}

fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    let mut d = zune_jpeg::JpegDecoder::new(Cursor::new(data));
    d.decode_headers().ok()?;
    let (w, h) = d.dimensions()?;
    Some((w as u32, h as u32))
}

fn jpeg_read(data: &[u8]) -> Option<Straight> {
    let opts = zune_jpeg::zune_core::options::DecoderOptions::default()
        .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGBA);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(Cursor::new(data), opts);
    let px = d.decode().ok()?;
    let (w, h) = d.dimensions()?;
    Some(Straight { w: w as u32, h: h as u32, px })
}

fn gif_size(data: &[u8]) -> Option<(u32, u32)> {
    let mut o = gif::DecodeOptions::new();
    o.set_color_output(gif::ColorOutput::RGBA);
    let d = o.read_info(Cursor::new(data)).ok()?;
    Some((u32::from(d.width()), u32::from(d.height())))
}

fn gif_read(data: &[u8]) -> Option<Straight> {
    let mut o = gif::DecodeOptions::new();
    o.set_color_output(gif::ColorOutput::RGBA);
    let mut d = o.read_info(Cursor::new(data)).ok()?;
    let (w, h) = (u32::from(d.width()), u32::from(d.height()));
    let mut px = vec![0u8; w as usize * h as usize * 4];
    if let Some(f) = d.read_next_frame().ok()? {
        for y in 0..usize::from(f.height) {
            for x in 0..usize::from(f.width) {
                let (dx, dy) = (x + usize::from(f.left), y + usize::from(f.top));
                if dx >= w as usize || dy >= h as usize {
                    continue;
                }
                let s = &f.buffer[(y * usize::from(f.width) + x) * 4..][..4];
                px[(dy * w as usize + dx) * 4..][..4].copy_from_slice(s);
            }
        }
    }
    Some(Straight { w, h, px })
}

impl sumie::ImageDecoder for ToolDecoder {
    fn id(&self) -> &str {
        ID
    }

    fn size(&self, _mime: &str, data: &[u8]) -> Result<sumie::PixelSize, sumie::ImageError> {
        let s = match kind(data) {
            Some(0) => png_size(data),
            Some(1) => jpeg_size(data),
            Some(2) => gif_size(data),
            _ => return Err(sumie::ImageError::Unsupported),
        };
        let (width, height) = s.ok_or(sumie::ImageError::Invalid)?;
        Ok(sumie::PixelSize { width, height })
    }

    fn decode(&self, _mime: &str, data: &[u8], out: &mut sumie::PixmapMut<'_>) -> Result<(), sumie::ImageError> {
        let s = match kind(data) {
            Some(0) => png_read(data),
            Some(1) => jpeg_read(data),
            Some(2) => gif_read(data),
            _ => return Err(sumie::ImageError::Unsupported),
        }
        .ok_or(sumie::ImageError::Invalid)?;
        if s.w != out.width() || s.h != out.height() {
            return Err(sumie::ImageError::Invalid);
        }
        for y in 0..s.h {
            let row = out.row_mut(y).ok_or(sumie::ImageError::Invalid)?;
            for x in 0..s.w as usize {
                let p = &s.px[(y as usize * s.w as usize + x) * 4..][..4];
                let a = u32::from(p[3]);
                let pm = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
                row[x * 4..x * 4 + 4].copy_from_slice(&[pm(p[0]), pm(p[1]), pm(p[2]), p[3]]);
            }
        }
        Ok(())
    }
}

/// 道具の資源（画像のデコーダつき）。
pub fn resources() -> sumie::Resources<'static> {
    sumie::Resources::with_images(&ToolDecoder)
}
