use std::io::Cursor;

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

/// Fast header-only PNG dimension probe (does not decode pixel data).
pub fn png_dimensions(png_bytes: &[u8]) -> Option<(u32, u32)> {
    let decoder = png::Decoder::new(Cursor::new(png_bytes));
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    Some((info.width, info.height))
}

fn mask_shift_and_bits(mask: u32) -> (u32, u32) {
    if mask == 0 {
        return (0, 0);
    }
    let shift = mask.trailing_zeros();
    let bits = (mask >> shift).count_ones();
    (shift, bits)
}

fn extract_channel(pixel: u32, mask: u32, shift: u32, bits: u32) -> u8 {
    if mask == 0 || bits == 0 {
        return 0;
    }
    let val = (pixel & mask) >> shift;
    if bits == 8 {
        val as u8
    } else if bits < 8 {
        ((val * 255) / ((1u32 << bits) - 1)) as u8
    } else {
        (val >> (bits - 8)) as u8
    }
}

/// Converts a Windows `CF_DIB` / `CF_DIBV5` memory block (BITMAPINFOHEADER + pixels)
/// into a compact lossless PNG using fast compression suitable for real-time clipboard sync.
pub fn dib_to_png(dib: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    if dib.len() < 40 {
        return Err("CF_DIB buffer smaller than BITMAPINFOHEADER (40 bytes)".to_string());
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().unwrap()) as usize;
    if header_size < 40 || header_size > dib.len() {
        return Err(format!("invalid DIB header size: {header_size}"));
    }
    let width_i32 = i32::from_le_bytes(dib[4..8].try_into().unwrap());
    let height_i32 = i32::from_le_bytes(dib[8..12].try_into().unwrap());
    let bpp = u16::from_le_bytes(dib[14..16].try_into().unwrap());
    let compression = u32::from_le_bytes(dib[16..20].try_into().unwrap());
    let clr_used = u32::from_le_bytes(dib[32..36].try_into().unwrap()) as usize;

    if width_i32 <= 0 || height_i32 == 0 {
        return Err(format!("invalid DIB dimensions: {width_i32}x{height_i32}"));
    }
    let width = width_i32 as u32;
    let height = height_i32.unsigned_abs();
    let top_down = height_i32 < 0;

    if width > 16384 || height > 16384 {
        return Err(format!("DIB dimensions too large: {width}x{height}"));
    }
    if bpp != 24 && bpp != 32 {
        return Err(format!("unsupported DIB bit depth: {bpp}"));
    }
    if compression != BI_RGB && compression != BI_BITFIELDS {
        return Err(format!("unsupported DIB compression: {compression}"));
    }

    let (r_mask, g_mask, b_mask, a_mask, pixel_offset) = if compression == BI_BITFIELDS {
        if header_size == 40 {
            if dib.len() < 52 {
                return Err("DIB BI_BITFIELDS missing color masks".to_string());
            }
            let rm = u32::from_le_bytes(dib[40..44].try_into().unwrap());
            let gm = u32::from_le_bytes(dib[44..48].try_into().unwrap());
            let bm = u32::from_le_bytes(dib[48..52].try_into().unwrap());
            (rm, gm, bm, 0u32, 52 + clr_used * 4)
        } else {
            let rm = if dib.len() >= 44 {
                u32::from_le_bytes(dib[40..44].try_into().unwrap())
            } else {
                0x00FF_0000
            };
            let gm = if dib.len() >= 48 {
                u32::from_le_bytes(dib[44..48].try_into().unwrap())
            } else {
                0x0000_FF00
            };
            let bm = if dib.len() >= 52 {
                u32::from_le_bytes(dib[48..52].try_into().unwrap())
            } else {
                0x0000_00FF
            };
            let am = if header_size >= 56 && dib.len() >= 56 {
                u32::from_le_bytes(dib[52..56].try_into().unwrap())
            } else {
                0u32
            };
            (rm, gm, bm, am, header_size + clr_used * 4)
        }
    } else {
        (
            0x00FF_0000u32,
            0x0000_FF00u32,
            0x0000_00FFu32,
            0xFF00_0000u32,
            header_size + clr_used * 4,
        )
    };

    let row_stride = (((width as usize) * (bpp as usize) + 31) / 32) * 4;
    let needed = pixel_offset
        .checked_add(row_stride.saturating_mul(height as usize))
        .ok_or_else(|| "DIB size overflow".to_string())?;
    if dib.len() < needed {
        return Err(format!(
            "DIB pixel buffer truncated: have {}, need {needed}",
            dib.len()
        ));
    }

    let pixels = &dib[pixel_offset..needed];
    let pixel_count = (width as usize) * (height as usize);
    let mut rgba = vec![0u8; pixel_count * 4];
    let mut any_nonzero_alpha = false;

    if bpp == 24 {
        for y in 0..height as usize {
            let src_y = if top_down { y } else { (height as usize) - 1 - y };
            let src_row = &pixels[src_y * row_stride..src_y * row_stride + (width as usize) * 3];
            let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
            for x in 0..width as usize {
                dst_row[x * 4] = src_row[x * 3 + 2];
                dst_row[x * 4 + 1] = src_row[x * 3 + 1];
                dst_row[x * 4 + 2] = src_row[x * 3];
                dst_row[x * 4 + 3] = 255;
            }
        }
        any_nonzero_alpha = true;
    } else if compression == BI_RGB {
        for y in 0..height as usize {
            let src_y = if top_down { y } else { (height as usize) - 1 - y };
            let src_row = &pixels[src_y * row_stride..src_y * row_stride + (width as usize) * 4];
            let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
            for x in 0..width as usize {
                let b = src_row[x * 4];
                let g = src_row[x * 4 + 1];
                let r = src_row[x * 4 + 2];
                let a = src_row[x * 4 + 3];
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                dst_row[x * 4] = r;
                dst_row[x * 4 + 1] = g;
                dst_row[x * 4 + 2] = b;
                dst_row[x * 4 + 3] = a;
            }
        }
    } else {
        let (rs, rb) = mask_shift_and_bits(r_mask);
        let (gs, gb) = mask_shift_and_bits(g_mask);
        let (bs, bb) = mask_shift_and_bits(b_mask);
        let (as_, ab) = mask_shift_and_bits(a_mask);
        for y in 0..height as usize {
            let src_y = if top_down { y } else { (height as usize) - 1 - y };
            let src_row = &pixels[src_y * row_stride..src_y * row_stride + (width as usize) * 4];
            let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
            for x in 0..width as usize {
                let p = u32::from_le_bytes(src_row[x * 4..x * 4 + 4].try_into().unwrap());
                let r = extract_channel(p, r_mask, rs, rb);
                let g = extract_channel(p, g_mask, gs, gb);
                let b = extract_channel(p, b_mask, bs, bb);
                let a = if a_mask != 0 {
                    extract_channel(p, a_mask, as_, ab)
                } else {
                    255
                };
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                dst_row[x * 4] = r;
                dst_row[x * 4 + 1] = g;
                dst_row[x * 4 + 2] = b;
                dst_row[x * 4 + 3] = a;
            }
        }
    }

    // Many Windows GDI / screenshot tools leave all alpha bytes = 0 in 32-bit BI_RGB DIBs.
    let all_opaque = !any_nonzero_alpha || rgba.chunks_exact(4).all(|px| px[3] == 255);

    let mut out = Vec::with_capacity((width as usize * height as usize) / 4);
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_filter(png::FilterType::Sub);
        if all_opaque {
            encoder.set_color(png::ColorType::Rgb);
            let mut rgb = Vec::with_capacity(pixel_count * 3);
            for px in rgba.chunks_exact(4) {
                rgb.push(px[0]);
                rgb.push(px[1]);
                rgb.push(px[2]);
            }
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
        } else {
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
        }
    }

    Ok((out, width, height))
}

/// Decodes a PNG image into a standard 40-byte `BITMAPINFOHEADER` 32-bit BGRA bottom-up `CF_DIB`
/// buffer compatible with every Windows application (Paint, Word, Explorer, WeChat, QQ, Chrome).
pub fn png_to_dib(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG decode header failed: {e}"))?;
    let mut raw = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut raw)
        .map_err(|e| format!("PNG decode frame failed: {e}"))?;
    let src = &raw[..info.buffer_size()];

    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return Err(format!("invalid PNG dimensions: {width}x{height}"));
    }

    let pixel_bytes = (width as usize) * (height as usize) * 4;
    let mut dib = vec![0u8; 40 + pixel_bytes];

    // Write 40-byte BITMAPINFOHEADER
    dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
    dib[4..8].copy_from_slice(&(width as i32).to_le_bytes()); // biWidth
    dib[8..12].copy_from_slice(&(height as i32).to_le_bytes()); // biHeight (>0 bottom-up)
    dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib[14..16].copy_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib[16..20].copy_from_slice(&BI_RGB.to_le_bytes()); // biCompression
    dib[20..24].copy_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage

    let dst = &mut dib[40..];
    let w = width as usize;
    let h = height as usize;

    match info.color_type {
        png::ColorType::Rgba => {
            for y in 0..h {
                let dst_y = h - 1 - y;
                let srow = &src[y * w * 4..(y + 1) * w * 4];
                let drow = &mut dst[dst_y * w * 4..(dst_y + 1) * w * 4];
                for x in 0..w {
                    drow[x * 4] = srow[x * 4 + 2];
                    drow[x * 4 + 1] = srow[x * 4 + 1];
                    drow[x * 4 + 2] = srow[x * 4];
                    drow[x * 4 + 3] = srow[x * 4 + 3];
                }
            }
        }
        png::ColorType::Rgb => {
            for y in 0..h {
                let dst_y = h - 1 - y;
                let srow = &src[y * w * 3..(y + 1) * w * 3];
                let drow = &mut dst[dst_y * w * 4..(dst_y + 1) * w * 4];
                for x in 0..w {
                    drow[x * 4] = srow[x * 3 + 2];
                    drow[x * 4 + 1] = srow[x * 3 + 1];
                    drow[x * 4 + 2] = srow[x * 3];
                    drow[x * 4 + 3] = 255;
                }
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for y in 0..h {
                let dst_y = h - 1 - y;
                let srow = &src[y * w * 2..(y + 1) * w * 2];
                let drow = &mut dst[dst_y * w * 4..(dst_y + 1) * w * 4];
                for x in 0..w {
                    let g = srow[x * 2];
                    let a = srow[x * 2 + 1];
                    drow[x * 4] = g;
                    drow[x * 4 + 1] = g;
                    drow[x * 4 + 2] = g;
                    drow[x * 4 + 3] = a;
                }
            }
        }
        png::ColorType::Grayscale => {
            for y in 0..h {
                let dst_y = h - 1 - y;
                let srow = &src[y * w..(y + 1) * w];
                let drow = &mut dst[dst_y * w * 4..(dst_y + 1) * w * 4];
                for x in 0..w {
                    let g = srow[x];
                    drow[x * 4] = g;
                    drow[x * 4 + 1] = g;
                    drow[x * 4 + 2] = g;
                    drow[x * 4 + 3] = 255;
                }
            }
        }
        other => return Err(format!("unexpected expanded PNG color type: {other:?}")),
    }

    Ok((dib, width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_dib_png_dib_pixel_exact_and_handles_zero_alpha() {
        let w = 4u32;
        let h = 2u32;
        let mut dib = vec![0u8; 40 + (w * h * 4) as usize];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&(w as i32).to_le_bytes());
        dib[8..12].copy_from_slice(&(h as i32).to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        // Bottom-up row 0 (y=1 in image): red pixel (B=0, G=0, R=255, A=0 -> forced opaque!)
        dib[40..44].copy_from_slice(&[0, 0, 255, 0]);
        // Bottom-up row 1 (y=0 in image): green pixel (B=0, G=200, R=10, A=0)
        dib[40 + 16..40 + 20].copy_from_slice(&[0, 200, 10, 0]);

        let (png_bytes, pw, ph) = dib_to_png(&dib).expect("dib_to_png");
        assert_eq!((pw, ph), (w, h));
        assert_eq!(png_dimensions(&png_bytes), Some((w, h)));

        let (dib2, dw, dh) = png_to_dib(&png_bytes).expect("png_to_dib");
        assert_eq!((dw, dh), (w, h));
        // Bottom row pixel 0 should be red with opaque alpha 255
        assert_eq!(&dib2[40..44], &[0, 0, 255, 255]);
        // Top row pixel 0 should be green with opaque alpha 255
        assert_eq!(&dib2[40 + 16..40 + 20], &[0, 200, 10, 255]);
    }

    #[test]
    fn compresses_2k_desktop_dib_dramatically_and_fast() {
        let w = 2560u32;
        let h = 1440u32;
        let pixel_bytes = (w * h * 4) as usize;
        let mut dib = vec![0u8; 40 + pixel_bytes];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&(w as i32).to_le_bytes());
        dib[8..12].copy_from_slice(&(h as i32).to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        // Fill synthetic UI-like desktop bands
        for y in 0..h as usize {
            let row_start = 40 + y * (w as usize) * 4;
            let band = ((y / 64) * 37) as u8;
            for x in 0..w as usize {
                let p = row_start + x * 4;
                dib[p] = band.wrapping_add((x / 128) as u8);
                dib[p + 1] = 240u8.saturating_sub(band / 2);
                dib[p + 2] = 250;
                dib[p + 3] = 255;
            }
        }
        let t0 = std::time::Instant::now();
        let (png_bytes, pw, ph) = dib_to_png(&dib).expect("2k dib_to_png");
        let elapsed_ms = t0.elapsed().as_millis();
        assert_eq!((pw, ph), (w, h));
        // 14.7 MB raw DIB should compress to well under 1 MB for UI-like screens
        assert!(
            png_bytes.len() < 1_000_000,
            "expected <1MB PNG, got {} bytes",
            png_bytes.len()
        );
        eprintln!(
            "2560x1440 DIB ({} KB) -> PNG ({} KB) in {} ms",
            dib.len() / 1024,
            png_bytes.len() / 1024,
            elapsed_ms
        );
    }
}
