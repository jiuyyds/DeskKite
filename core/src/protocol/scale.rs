//! Output dimensions and CPU BGRA to NV12 conversion for capture backends.

pub fn clamp_max_width(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else {
        raw.clamp(640, 7680)
    }
}

pub fn clamp_max_height(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else {
        raw.clamp(360, 4320)
    }
}

pub fn resolve_target_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if max_w == 0 || max_h == 0 {
        compute_scaled_dimensions(src_w, src_h, src_w, src_h)
    } else {
        compute_scaled_dimensions(src_w, src_h, max_w, max_h)
    }
}

/// Computes an even encoding target resolution that fits within `max_w x max_h`
/// while preserving source aspect ratio and avoiding upscaling.
pub fn compute_scaled_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let sw = src_w.max(2);
    let sh = src_h.max(2);
    let mw = max_w.max(2);
    let mh = max_h.max(2);

    let scale_w = mw as f64 / sw as f64;
    let scale_h = mh as f64 / sh as f64;
    let scale = scale_w.min(scale_h).min(1.0);

    let mut dw = ((sw as f64 * scale).round() as u32).max(2);
    let mut dh = ((sh as f64 * scale).round() as u32).max(2);
    dw &= !1;
    dh &= !1;
    (dw.max(2), dh.max(2))
}

#[inline(always)]
fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
    // BT.709 limited-range luma matching WebCodecs / Chromium default HD color matrix
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16).clamp(16, 235) as u8
}

#[inline(always)]
fn rgb_to_uv(r_avg: i32, g_avg: i32, b_avg: i32) -> (u8, u8) {
    // BT.709 limited-range chroma with exact neutral-gray sum (0)
    let u = (((-26 * r_avg - 86 * g_avg + 112 * b_avg + 128) >> 8) + 128).clamp(16, 240) as u8;
    let v = (((112 * r_avg - 102 * g_avg - 10 * b_avg + 128) >> 8) + 128).clamp(16, 240) as u8;
    (u, v)
}

#[inline(always)]
fn bilerp_u8(c00: u8, c01: u8, c10: u8, c11: u8, wx: i32, wy: i32) -> i32 {
    let inv_wx = 256 - wx;
    let inv_wy = 256 - wy;
    let top = (c00 as i32) * inv_wx + (c01 as i32) * wx;
    let bot = (c10 as i32) * inv_wx + (c11 as i32) * wx;
    (top * inv_wy + bot * wy + 32_768) >> 16
}

/// Fused 1:1 sequential fast-path or center-aligned bilinear downscale + BT.709 limited-range BGRA -> NV12.
/// Both `dst_w` and `dst_h` must be positive even numbers.
pub fn bgra_to_nv12_scaled(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    out_nv12: &mut Vec<u8>,
) {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = (dst_w as usize) & !1;
    let dh = (dst_h as usize) & !1;
    let src_stride = sw.saturating_mul(4);
    let y_size = dw.saturating_mul(dh);
    let nv12_size = y_size.saturating_add(y_size / 2);
    if sw == 0
        || sh == 0
        || y_size == 0
        || src_bgra.len() < sh.saturating_mul(src_stride)
        || out_nv12
            .try_reserve(nv12_size.saturating_sub(out_nv12.len()))
            .is_err()
    {
        out_nv12.clear();
        return;
    }

    out_nv12.resize(nv12_size, 0);

    let (y_plane, uv_plane) = out_nv12.split_at_mut(y_size);

    // 1:1 native fast-path: sequential 8-byte chunks, zero index indirection or scaling math.
    if sw == dw && sh == dh {
        for dy_pair in 0..(dh / 2) {
            let dy = dy_pair * 2;
            let row0 = &src_bgra[dy * src_stride..(dy + 1) * src_stride];
            let row1 = &src_bgra[(dy + 1) * src_stride..(dy + 2) * src_stride];
            let (y_row0, y_row1) = y_plane[dy * dw..(dy + 2) * dw].split_at_mut(dw);
            let uv_row = &mut uv_plane[dy_pair * dw..(dy_pair + 1) * dw];

            for (((p0, p1), (y0, y1)), uv) in row0
                .chunks_exact(8)
                .zip(row1.chunks_exact(8))
                .zip(y_row0.chunks_exact_mut(2).zip(y_row1.chunks_exact_mut(2)))
                .zip(uv_row.chunks_exact_mut(2))
            {
                let (b00, g00, r00) = (p0[0] as i32, p0[1] as i32, p0[2] as i32);
                let (b01, g01, r01) = (p0[4] as i32, p0[5] as i32, p0[6] as i32);
                let (b10, g10, r10) = (p1[0] as i32, p1[1] as i32, p1[2] as i32);
                let (b11, g11, r11) = (p1[4] as i32, p1[5] as i32, p1[6] as i32);

                y0[0] = rgb_to_y(r00, g00, b00);
                y0[1] = rgb_to_y(r01, g01, b01);
                y1[0] = rgb_to_y(r10, g10, b10);
                y1[1] = rgb_to_y(r11, g11, b11);

                let (u, v) = rgb_to_uv(
                    (r00 + r01 + r10 + r11 + 2) >> 2,
                    (g00 + g01 + g10 + g11 + 2) >> 2,
                    (b00 + b01 + b10 + b11 + 2) >> 2,
                );
                uv[0] = u;
                uv[1] = v;
            }
        }
        return;
    }

    // Center-aligned 8-bit fixed-point bilinear coordinates: ((dx + 0.5) * sw / dw - 0.5)
    let max_x_fp = (sw - 1) * 256;
    let max_y_fp = (sh - 1) * 256;
    let mut x_taps: Vec<(usize, usize, i32)> = Vec::with_capacity(dw);
    for dx in 0..dw {
        let pos_fp = (((2 * dx + 1) * sw * 256) / (2 * dw))
            .saturating_sub(128)
            .min(max_x_fp);
        let sx0 = pos_fp >> 8;
        let sx1 = (sx0 + 1).min(sw - 1);
        let wx = (pos_fp & 255) as i32;
        x_taps.push((sx0 * 4, sx1 * 4, wx));
    }

    for dy_pair in 0..(dh / 2) {
        let dy0 = dy_pair * 2;
        let dy1 = dy0 + 1;

        let y0_fp = (((2 * dy0 + 1) * sh * 256) / (2 * dh))
            .saturating_sub(128)
            .min(max_y_fp);
        let sy0_a = y0_fp >> 8;
        let sy0_b = (sy0_a + 1).min(sh - 1);
        let wy0 = (y0_fp & 255) as i32;

        let y1_fp = (((2 * dy1 + 1) * sh * 256) / (2 * dh))
            .saturating_sub(128)
            .min(max_y_fp);
        let sy1_a = y1_fp >> 8;
        let sy1_b = (sy1_a + 1).min(sh - 1);
        let wy1 = (y1_fp & 255) as i32;

        let r0a = &src_bgra[sy0_a * src_stride..(sy0_a + 1) * src_stride];
        let r0b = &src_bgra[sy0_b * src_stride..(sy0_b + 1) * src_stride];
        let r1a = &src_bgra[sy1_a * src_stride..(sy1_a + 1) * src_stride];
        let r1b = &src_bgra[sy1_b * src_stride..(sy1_b + 1) * src_stride];

        let (y_row0, y_row1) = y_plane[dy0 * dw..(dy0 + 2) * dw].split_at_mut(dw);
        let uv_row = &mut uv_plane[dy_pair * dw..(dy_pair + 1) * dw];

        for dx_pair in 0..(dw / 2) {
            let dx0 = dx_pair * 2;
            let dx1 = dx0 + 1;
            let (ox0a, ox0b, wx0) = x_taps[dx0];
            let (ox1a, ox1b, wx1) = x_taps[dx1];

            let b00 = bilerp_u8(r0a[ox0a], r0a[ox0b], r0b[ox0a], r0b[ox0b], wx0, wy0);
            let g00 = bilerp_u8(
                r0a[ox0a + 1],
                r0a[ox0b + 1],
                r0b[ox0a + 1],
                r0b[ox0b + 1],
                wx0,
                wy0,
            );
            let r00 = bilerp_u8(
                r0a[ox0a + 2],
                r0a[ox0b + 2],
                r0b[ox0a + 2],
                r0b[ox0b + 2],
                wx0,
                wy0,
            );

            let b01 = bilerp_u8(r0a[ox1a], r0a[ox1b], r0b[ox1a], r0b[ox1b], wx1, wy0);
            let g01 = bilerp_u8(
                r0a[ox1a + 1],
                r0a[ox1b + 1],
                r0b[ox1a + 1],
                r0b[ox1b + 1],
                wx1,
                wy0,
            );
            let r01 = bilerp_u8(
                r0a[ox1a + 2],
                r0a[ox1b + 2],
                r0b[ox1a + 2],
                r0b[ox1b + 2],
                wx1,
                wy0,
            );

            let b10 = bilerp_u8(r1a[ox0a], r1a[ox0b], r1b[ox0a], r1b[ox0b], wx0, wy1);
            let g10 = bilerp_u8(
                r1a[ox0a + 1],
                r1a[ox0b + 1],
                r1b[ox0a + 1],
                r1b[ox0b + 1],
                wx0,
                wy1,
            );
            let r10 = bilerp_u8(
                r1a[ox0a + 2],
                r1a[ox0b + 2],
                r1b[ox0a + 2],
                r1b[ox0b + 2],
                wx0,
                wy1,
            );

            let b11 = bilerp_u8(r1a[ox1a], r1a[ox1b], r1b[ox1a], r1b[ox1b], wx1, wy1);
            let g11 = bilerp_u8(
                r1a[ox1a + 1],
                r1a[ox1b + 1],
                r1b[ox1a + 1],
                r1b[ox1b + 1],
                wx1,
                wy1,
            );
            let r11 = bilerp_u8(
                r1a[ox1a + 2],
                r1a[ox1b + 2],
                r1b[ox1a + 2],
                r1b[ox1b + 2],
                wx1,
                wy1,
            );

            y_row0[dx0] = rgb_to_y(r00, g00, b00);
            y_row0[dx1] = rgb_to_y(r01, g01, b01);
            y_row1[dx0] = rgb_to_y(r10, g10, b10);
            y_row1[dx1] = rgb_to_y(r11, g11, b11);

            let (u, v) = rgb_to_uv(
                (r00 + r01 + r10 + r11 + 2) >> 2,
                (g00 + g01 + g10 + g11 + 2) >> 2,
                (b00 + b01 + b10 + b11 + 2) >> 2,
            );
            uv_row[dx0] = u;
            uv_row[dx1] = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_native_and_capped_host_dimensions() {
        assert_eq!(resolve_target_dimensions(2560, 1440, 0, 0), (2560, 1440));
        assert_eq!(resolve_target_dimensions(1920, 1080, 0, 0), (1920, 1080));
        assert_eq!(
            resolve_target_dimensions(2560, 1440, 1920, 1080),
            (1920, 1080)
        );
        assert_eq!(
            resolve_target_dimensions(1920, 1080, 2560, 1440),
            (1920, 1080)
        );
    }

    #[test]
    fn scales_dimensions_preserving_aspect_ratio_and_even() {
        assert_eq!(
            compute_scaled_dimensions(2560, 1440, 1920, 1080),
            (1920, 1080)
        );
        assert_eq!(
            compute_scaled_dimensions(1920, 1080, 1280, 720),
            (1280, 720)
        );
        assert_eq!(
            compute_scaled_dimensions(1280, 720, 1920, 1080),
            (1280, 720)
        );
    }

    #[test]
    fn converts_bgra_to_nv12_expected_size_and_luma() {
        // Pure white 4x4 BGRA -> 2x2 NV12 (downscaled box-filter path)
        let bgra = vec![255u8; 4 * 4 * 4];
        let mut nv12 = Vec::new();
        bgra_to_nv12_scaled(&bgra, 4, 4, 2, 2, &mut nv12);
        assert_eq!(nv12.len(), 2 * 2 * 3 / 2);
        assert_eq!(nv12[0], 235);
        assert_eq!(nv12[4], 128);
        assert_eq!(nv12[5], 128);
    }

    #[test]
    fn converts_bgra_1to1_fast_path_and_averages_box_downscale() {
        // 1:1 native fast-path: black 2x2 BGRA -> 2x2 NV12 (Y=16, UV=128)
        let mut black_bgra = vec![0u8; 2 * 2 * 4];
        for px in black_bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let mut nv12 = Vec::new();
        bgra_to_nv12_scaled(&black_bgra, 2, 2, 2, 2, &mut nv12);
        assert_eq!(nv12, vec![16, 16, 16, 16, 128, 128]);

        // Box filter downscale: alternating black/white columns in 4x2 -> 2x2 averages to mid-gray
        let mut checker = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                let idx = (y * 4 + x) * 4;
                let val = if x % 2 == 0 { 255 } else { 0 };
                checker[idx] = val;
                checker[idx + 1] = val;
                checker[idx + 2] = val;
                checker[idx + 3] = 255;
            }
        }
        bgra_to_nv12_scaled(&checker, 4, 2, 2, 2, &mut nv12);
        assert_eq!(nv12.len(), 6);
        assert!(nv12[0] > 110 && nv12[0] < 140);
    }

    #[test]
    fn bgra_to_nv12_preserves_all_four_quadrants_1to1_and_downscaled() {
        let sw = 16usize;
        let sh = 8usize;
        let mut bgra = vec![0u8; sw * sh * 4];
        for y in 0..sh {
            for x in 0..sw {
                // Distinct intensities per quadrant: TL=240, TR=170, BL=95, BR=20
                let v = match (y < sh / 2, x < sw / 2) {
                    (true, true) => 240u8,
                    (true, false) => 170u8,
                    (false, true) => 95u8,
                    (false, false) => 20u8,
                };
                let idx = (y * sw + x) * 4;
                bgra[idx] = v;
                bgra[idx + 1] = v;
                bgra[idx + 2] = v;
                bgra[idx + 3] = 255;
            }
        }

        // 1:1 path
        let mut nv12_1to1 = Vec::new();
        bgra_to_nv12_scaled(
            &bgra,
            sw as u32,
            sh as u32,
            sw as u32,
            sh as u32,
            &mut nv12_1to1,
        );
        assert_eq!(nv12_1to1.len(), sw * sh * 3 / 2);
        let y_tl_1 = nv12_1to1[sw + 2];
        let y_tr_1 = nv12_1to1[sw + (sw - 2)];
        let y_bl_1 = nv12_1to1[(sh - 2) * sw + 2];
        let y_br_1 = nv12_1to1[(sh - 2) * sw + (sw - 2)];
        assert!(y_tl_1 > y_tr_1 && y_tr_1 > y_bl_1 && y_bl_1 > y_br_1);
        assert!(y_tr_1 > 140 && y_bl_1 > 80 && y_br_1 < 45);

        // Downscaled path (simulates 2K -> 1K downscale)
        let dw = 12usize;
        let dh = 6usize;
        let mut nv12_scaled = Vec::new();
        bgra_to_nv12_scaled(
            &bgra,
            sw as u32,
            sh as u32,
            dw as u32,
            dh as u32,
            &mut nv12_scaled,
        );
        assert_eq!(nv12_scaled.len(), dw * dh * 3 / 2);
        let y_tl_s = nv12_scaled[1];
        let y_tr_s = nv12_scaled[dw - 2];
        let y_bl_s = nv12_scaled[(dh - 1) * dw + 1];
        let y_br_s = nv12_scaled[(dh - 1) * dw + (dw - 2)];
        assert!(y_tl_s > y_tr_s && y_tr_s > y_bl_s && y_bl_s > y_br_s);
        assert!(y_tr_s > 140 && y_bl_s > 80 && y_br_s < 45);
    }

    #[test]
    fn missing_cap_keeps_native_size_and_results_are_even() {
        assert_eq!(resolve_target_dimensions(1919, 1079, 800, 0), (1918, 1078));
        assert_eq!(resolve_target_dimensions(0, 0, 0, 0), (2, 2));
        assert_eq!(resolve_target_dimensions(1080, 1920, 1280, 720), (404, 720));
    }

    #[test]
    fn rejects_overflowing_bgra_and_nv12_sizes() {
        let mut output = vec![255; 6];
        bgra_to_nv12_scaled(&[0; 16], u32::MAX, u32::MAX, 2, 2, &mut output);
        assert!(output.is_empty());
        bgra_to_nv12_scaled(&[0; 16], 2, 2, u32::MAX, u32::MAX, &mut output);
        assert!(output.is_empty());
    }

    #[test]
    fn invalid_bgra_buffer_cannot_reuse_previous_frame() {
        let mut output = vec![255; 6];
        bgra_to_nv12_scaled(&[0; 15], 2, 2, 2, 2, &mut output);
        assert!(output.is_empty());
    }
}
