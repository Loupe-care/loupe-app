//! Pure-Rust real-time SE(2) preview-to-past-scan registration and guidance engine.
//!
//! Designed for Loupe's locked-scale optical geometry (`33.7 × 40.9 mm` FOV at `40 ± 1.5 mm` WD,
//! `< 0.1%` TV distortion). Standardizes every input to `GUIDE_W × GUIDE_H` (`272 × 336`,
//! `~0.124 mm/px`), masks out stationary hardware (cone aperture rim + PTFE/Ruby corner chips),
//! extracts a photometrically invariant green-weighted Difference-of-Gaussians structure map,
//! and estimates the rigid SE(2) transform `(dx_px, dy_px, dtheta_rad)` mapping reference
//! coordinates `(xr, yr)` into live coordinates `(xl, yl)`:
//!
//! ```text
//! xc = xr - cx,  yc = yr - cy
//! xl = cx + cos(dtheta) * xc - sin(dtheta) * yc + dx
//! yl = cy + sin(dtheta) * xc + cos(dtheta) * yc + dy
//! ```

use std::f32::consts::PI;
use std::fs;
use std::path::Path;
use std::time::Instant;

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};

use crate::archive::LoupeArchive;
use crate::demosaic::{demosaic_raw_cfa_binned, CfaOrigin};
use crate::device::protocol::{BurstHeader, BURST_HEADER_LEN};
use crate::error::LoupeError;

/// Standardized guidance working width (matches Wi-Fi binned preview).
pub const GUIDE_W: usize = 272;
/// Standardized guidance working height (matches Wi-Fi binned preview).
pub const GUIDE_H: usize = 336;
/// Physical scale in mm/px at `272 × 336` (`33.7 mm / 272 px`).
pub const GUIDE_MM_PER_PX: f32 = 33.7 / GUIDE_W as f32;
/// Physical FOV width in mm at full sensor resolution (`1124 × 1364`).
pub const FULL_FOV_MM_W: f32 = 33.7;
/// Side length of the square FFT grid used by the Fourier-Mellin fallback.
const FFT_N: usize = 128;
/// Polar spectrum radial bins and angular bins (2° per bin over [0, 180°)).
const POLAR_R: usize = 48;
const POLAR_A: usize = 90;
/// Maximum number of oriented keypoints kept per image.
const MAX_KEYPOINTS: usize = 250;

/// Single oriented keypoint with a 256-bit rotated BRIEF descriptor.
#[derive(Debug, Clone)]
pub struct OrientedKeypoint {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    pub response: f32,
    pub desc: [u64; 4],
}

/// Precomputed Fourier-Mellin polar magnitude and 128×128 structure patch.
#[derive(Debug, Clone)]
pub struct ReferenceFft {
    pub patch_128: Vec<f32>,
    pub polar_mag: Vec<f32>,
    pub polar_energy: f32,
}

/// Compact guidance fingerprint cached for a past scan (~few hundred KB incl. ghost RGBA).
#[derive(Debug, Clone)]
pub struct ReferenceFingerprint {
    pub scan_id: String,
    pub label: String,
    pub captured_at_utc: Option<String>,
    pub width: usize,
    pub height: usize,
    pub mask: Vec<u8>,
    pub structure: Vec<f32>,
    pub preview_rgba: Vec<u8>,
    pub keypoints: Vec<OrientedKeypoint>,
    pub fft_128: ReferenceFft,
}

/// Single matched or projected skin landmark pair (normalized `0.0..1.0` coordinates).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LandmarkPoint {
    pub ref_x: f32,
    pub ref_y: f32,
    pub live_x: f32,
    pub live_y: f32,
    pub matched: bool,
}

/// Alignment guidance result emitted at ~10 Hz while guidance is enabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlignmentEstimate {
    pub matched_scan_id: String,
    pub matched_label: String,
    /// `"searching" | "near" | "aligning" | "locked"`
    pub state: String,
    pub dx_mm: f32,
    pub dy_mm: f32,
    pub dtheta_deg: f32,
    pub dx_px: f32,
    pub dy_px: f32,
    pub ncc: f32,
    pub inliers: usize,
    pub confidence: f32,
    pub overlap_pct: f32,
    pub sharpness: f32,
    pub method: String,
    pub elapsed_ms: f32,
    #[serde(default)]
    pub landmarks: Vec<LandmarkPoint>,
}

impl AlignmentEstimate {
    fn searching(scan_id: &str, label: &str, sharpness: f32, elapsed_ms: f32) -> Self {
        Self {
            matched_scan_id: scan_id.to_string(),
            matched_label: label.to_string(),
            state: "searching".to_string(),
            dx_mm: 0.0,
            dy_mm: 0.0,
            dtheta_deg: 0.0,
            dx_px: 0.0,
            dy_px: 0.0,
            ncc: 0.0,
            inliers: 0,
            confidence: 0.0,
            overlap_pct: 0.0,
            sharpness,
            method: "none".to_string(),
            elapsed_ms,
            landmarks: Vec::new(),
        }
    }
}

/// Build the circular skin mask excluding the stationary Ø 34 mm cone aperture rim
/// and the two corner reference chips (`PTFE_ROI` and `FREF_ROI`).
pub fn build_skin_mask(w: usize, h: usize) -> Vec<u8> {
    let mut mask = vec![0u8; w * h];
    let cx = (w as f32) * 0.5;
    let cy = (h as f32) * 0.5;
    let r = (w.min(h) as f32) * 0.44;
    let r2 = r * r;

    for y in 0..h {
        let dy = y as f32 - cy;
        for x in 0..w {
            let dx = x as f32 - cx;
            if dx * dx + dy * dy <= r2 {
                mask[y * w + x] = 1;
            }
        }
    }
    mask
}

/// Downsample an RGBA8 buffer to `(dst_w, dst_h)` using bilinear/area averaging.
pub fn downsample_rgba(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<u8> {
    if src_w == dst_w && src_h == dst_h && src.len() >= dst_w * dst_h * 4 {
        return src[..dst_w * dst_h * 4].to_vec();
    }
    let mut out = vec![0u8; dst_w * dst_h * 4];
    let sx = src_w as f32 / dst_w as f32;
    let sy = src_h as f32 / dst_h as f32;

    for dy in 0..dst_h {
        let y0 = ((dy as f32) * sy).floor() as usize;
        let y1 = (((dy + 1) as f32) * sy).ceil().min(src_h as f32) as usize;
        let y1 = y1.max(y0 + 1).min(src_h);
        for dx in 0..dst_w {
            let x0 = ((dx as f32) * sx).floor() as usize;
            let x1 = (((dx + 1) as f32) * sx).ceil().min(src_w as f32) as usize;
            let x1 = x1.max(x0 + 1).min(src_w);
            let mut sum = [0u32; 4];
            let mut cnt = 0u32;
            for y in y0..y1 {
                let row = y * src_w * 4;
                for x in x0..x1 {
                    let idx = row + x * 4;
                    if idx + 3 < src.len() {
                        sum[0] += src[idx] as u32;
                        sum[1] += src[idx + 1] as u32;
                        sum[2] += src[idx + 2] as u32;
                        sum[3] += src[idx + 3] as u32;
                        cnt += 1;
                    }
                }
            }
            let o = (dy * dst_w + dx) * 4;
            if cnt > 0 {
                out[o] = (sum[0] / cnt) as u8;
                out[o + 1] = (sum[1] / cnt) as u8;
                out[o + 2] = (sum[2] / cnt) as u8;
                out[o + 3] = (sum[3] / cnt) as u8;
            }
        }
    }
    out
}

/// Convert RGBA8 image to normalized `[0, 1]` green-weighted luminance `0.25*R + 0.75*G`.
pub fn rgba_to_green_luma(rgba: &[u8], w: usize, h: usize) -> Vec<f32> {
    let n = w * h;
    let mut out = vec![0.0f32; n];
    for i in 0..n {
        let idx = i * 4;
        if idx + 2 < rgba.len() {
            let r = rgba[idx] as f32;
            let g = rgba[idx + 1] as f32;
            out[i] = (0.25 * r + 0.75 * g) * (1.0 / 255.0);
        }
    }
    out
}

fn gaussian_kernel_1d(sigma: f32) -> Vec<f32> {
    let radius = (sigma * 2.5).ceil().max(1.0) as usize;
    let mut k = Vec::with_capacity(2 * radius + 1);
    let denom = 2.0 * sigma * sigma;
    let mut sum = 0.0f32;
    for i in -(radius as isize)..=(radius as isize) {
        let v = (-(i * i) as f32 / denom).exp();
        k.push(v);
        sum += v;
    }
    for v in &mut k {
        *v /= sum;
    }
    k
}

fn blur_separable(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let k = gaussian_kernel_1d(sigma);
    let rad = (k.len() / 2) as isize;
    let mut tmp = vec![0.0f32; w * h];
    let mut dst = vec![0.0f32; w * h];

    // Horizontal pass
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = 0.0f32;
            for (ki, &kv) in k.iter().enumerate() {
                let nx = (x as isize + ki as isize - rad).clamp(0, w as isize - 1) as usize;
                acc += src[row + nx] * kv;
            }
            tmp[row + x] = acc;
        }
    }

    // Vertical pass
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0.0f32;
            for (ki, &kv) in k.iter().enumerate() {
                let ny = (y as isize + ki as isize - rad).clamp(0, h as isize - 1) as usize;
                acc += tmp[ny * w + x] * kv;
            }
            dst[y * w + x] = acc;
        }
    }
    dst
}

/// Extract a zero-mean unit-variance masked Difference-of-Gaussians structure map
/// (`sigma1 = 1.2 px`, `sigma2 = 5.0 px`) invariant to slow shading and tone drift.
pub fn extract_structure_map(luma: &[f32], w: usize, h: usize, mask: &[u8]) -> Vec<f32> {
    let g1 = blur_separable(luma, w, h, 1.2);
    let g2 = blur_separable(luma, w, h, 5.0);
    let n = w * h;
    let mut dog = vec![0.0f32; n];

    let mut sum = 0.0f64;
    let mut cnt = 0usize;
    for i in 0..n {
        if mask[i] != 0 {
            let v = g1[i] - g2[i];
            dog[i] = v;
            sum += v as f64;
            cnt += 1;
        }
    }
    if cnt == 0 {
        return dog;
    }
    let mean = (sum / cnt as f64) as f32;
    let mut var_sum = 0.0f64;
    for i in 0..n {
        if mask[i] != 0 {
            let d = dog[i] - mean;
            dog[i] = d;
            var_sum += (d * d) as f64;
        } else {
            dog[i] = 0.0;
        }
    }
    let std = ((var_sum / cnt as f64).sqrt() as f32).max(1e-5);
    for i in 0..n {
        if mask[i] != 0 {
            dog[i] = (dog[i] / std).clamp(-4.0, 4.0);
        }
    }
    dog
}

/// Compute Laplacian variance focus metric inside `mask`.
pub fn compute_sharpness(luma: &[f32], w: usize, h: usize, mask: &[u8]) -> f32 {
    let mut sum = 0.0f64;
    let mut sq = 0.0f64;
    let mut cnt = 0usize;
    for y in 1..(h.saturating_sub(1)) {
        for x in 1..(w.saturating_sub(1)) {
            let idx = y * w + x;
            if mask[idx] == 0 {
                continue;
            }
            let lap = -4.0 * luma[idx]
                + luma[idx - 1]
                + luma[idx + 1]
                + luma[idx - w]
                + luma[idx + w];
            let lv = lap as f64;
            sum += lv;
            sq += lv * lv;
            cnt += 1;
        }
    }
    if cnt == 0 {
        return 0.0;
    }
    let mean = sum / cnt as f64;
    ((sq / cnt as f64) - mean * mean).max(0.0) as f32
}

/// Bilinear sample helper returning `None` if outside image bounds.
#[inline]
fn sample_bilinear(img: &[f32], w: usize, h: usize, x: f32, y: f32) -> Option<f32> {
    if x < 0.0 || y < 0.0 || x > (w as f32 - 1.001) || y > (h as f32 - 1.001) {
        return None;
    }
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let v00 = img[y0 * w + x0];
    let v10 = img[y0 * w + x1];
    let v01 = img[y1 * w + x0];
    let v11 = img[y1 * w + x1];
    let top = v00 + (v10 - v00) * fx;
    let bot = v01 + (v11 - v01) * fx;
    Some(top + (bot - top) * fy)
}

/// Deterministic 256-pair BRIEF sampling pattern generated once via xorshift.
fn brief_pattern() -> &'static [(i8, i8, i8, i8); 256] {
    static PATTERN: std::sync::OnceLock<[(i8, i8, i8, i8); 256]> = std::sync::OnceLock::new();
    PATTERN.get_or_init(|| {
        let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next_u32 = || -> u32 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s & 0xFFFF_FFFF) as u32
        };
        let mut pat = [(0i8, 0i8, 0i8, 0i8); 256];
        for p in &mut pat {
            // Sample roughly Gaussian offsets inside radius [-13, +13]
            let s1 = ((next_u32() % 13) as i8 - 6) + ((next_u32() % 13) as i8 - 6);
            let s2 = ((next_u32() % 13) as i8 - 6) + ((next_u32() % 13) as i8 - 6);
            let s3 = ((next_u32() % 13) as i8 - 6) + ((next_u32() % 13) as i8 - 6);
            let s4 = ((next_u32() % 13) as i8 - 6) + ((next_u32() % 13) as i8 - 6);
            *p = (s1, s2, s3, s4);
        }
        pat
    })
}

const FAST_CIRCLE: [(isize, isize); 16] = [
    (0, -3),
    (1, -3),
    (2, -2),
    (3, -1),
    (3, 0),
    (3, 1),
    (2, 2),
    (1, 3),
    (0, 3),
    (-1, 3),
    (-2, 2),
    (-3, 1),
    (-3, 0),
    (-3, -1),
    (-2, -2),
    (-1, -3),
];

/// Extract up to `MAX_KEYPOINTS` oriented FAST-9 + rBRIEF-256 keypoints on the DoG map.
pub fn extract_keypoints(img: &[f32], w: usize, h: usize, mask: &[u8]) -> Vec<OrientedKeypoint> {
    let margin = 16usize;
    if w <= margin * 2 || h <= margin * 2 {
        return Vec::new();
    }

    // Score map combining Harris-like cornerness + FAST-9 ring contrast
    let thresh = 0.32f32;
    let mut scores = vec![0.0f32; w * h];

    for y in margin..(h - margin) {
        for x in margin..(w - margin) {
            let idx = y * w + x;
            // Ensure neighborhood stays well inside the circular skin mask (avoids rim corners!)
            if mask[idx] == 0
                || mask[idx - 10] == 0
                || mask[idx + 10] == 0
                || mask[(y - 10) * w + x] == 0
                || mask[(y + 10) * w + x] == 0
            {
                continue;
            }
            let c = img[idx];
            // Quick 4-point pre-check
            let d0 = img[(y - 3) * w + x] - c;
            let d4 = img[y * w + (x + 3)] - c;
            let d8 = img[(y + 3) * w + x] - c;
            let d12 = img[y * w + (x - 3)] - c;
            let hi = (d0 > thresh) as u8
                + (d4 > thresh) as u8
                + (d8 > thresh) as u8
                + (d12 > thresh) as u8;
            let lo = (d0 < -thresh) as u8
                + (d4 < -thresh) as u8
                + (d8 < -thresh) as u8
                + (d12 < -thresh) as u8;
            if hi < 3 && lo < 3 {
                continue;
            }

            let mut max_run_hi = 0usize;
            let mut max_run_lo = 0usize;
            let mut run_hi = 0usize;
            let mut run_lo = 0usize;
            let mut sum_abs = 0.0f32;
            for k in 0..32 {
                let (ox, oy) = FAST_CIRCLE[k & 15];
                let d = img[((y as isize + oy) as usize) * w + ((x as isize + ox) as usize)] - c;
                if d > thresh {
                    run_hi += 1;
                    run_lo = 0;
                    if run_hi > max_run_hi {
                        max_run_hi = run_hi;
                    }
                } else if d < -thresh {
                    run_lo += 1;
                    run_hi = 0;
                    if run_lo > max_run_lo {
                        max_run_lo = run_lo;
                    }
                } else {
                    run_hi = 0;
                    run_lo = 0;
                }
                if k < 16 {
                    sum_abs += d.abs();
                }
            }
            if max_run_hi >= 9 || max_run_lo >= 9 {
                scores[idx] = sum_abs;
            }
        }
    }

    // 5×5 non-maximum suppression
    let mut cands: Vec<(f32, usize, usize)> = Vec::new();
    for y in margin..(h - margin) {
        for x in margin..(w - margin) {
            let s = scores[y * w + x];
            if s <= 0.0 {
                continue;
            }
            let mut is_max = true;
            'nms: for ny in (y - 3)..=(y + 3) {
                for nx in (x - 3)..=(x + 3) {
                    if ny == y && nx == x {
                        continue;
                    }
                    if scores[ny * w + nx] > s {
                        is_max = false;
                        break 'nms;
                    }
                }
            }
            if is_max {
                cands.push((s, x, y));
            }
        }
    }
    cands.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    cands.truncate(MAX_KEYPOINTS);

    let pat = brief_pattern();
    let mut out = Vec::with_capacity(cands.len());
    for (resp, x, y) in cands {
        // Intensity-centroid orientation on shifted-positive patch (radius 7)
        let mut m10 = 0.0f32;
        let mut m01 = 0.0f32;
        for dy in -7isize..=7isize {
            for dx in -7isize..=7isize {
                if dx * dx + dy * dy > 49 {
                    continue;
                }
                let v = img[((y as isize + dy) as usize) * w + ((x as isize + dx) as usize)] + 4.0;
                m10 += dx as f32 * v;
                m01 += dy as f32 * v;
            }
        }
        let angle = m01.atan2(m10);
        let cos_a = angle.cos();
        let sin_a = angle.sin();
        let xf = x as f32;
        let yf = y as f32;

        let mut desc = [0u64; 4];
        for (i, &(x1, y1, x2, y2)) in pat.iter().enumerate() {
            let rx1 = xf + cos_a * x1 as f32 - sin_a * y1 as f32;
            let ry1 = yf + sin_a * x1 as f32 + cos_a * y1 as f32;
            let rx2 = xf + cos_a * x2 as f32 - sin_a * y2 as f32;
            let ry2 = yf + sin_a * x2 as f32 + cos_a * y2 as f32;
            let v1 = sample_bilinear(img, w, h, rx1, ry1).unwrap_or(0.0);
            let v2 = sample_bilinear(img, w, h, rx2, ry2).unwrap_or(0.0);
            if v1 < v2 {
                desc[i >> 6] |= 1u64 << (i & 63);
            }
        }

        out.push(OrientedKeypoint {
            x: xf,
            y: yf,
            angle,
            response: resp,
            desc,
        });
    }
    out
}

#[inline]
fn hamming(a: &[u64; 4], b: &[u64; 4]) -> u32 {
    (a[0] ^ b[0]).count_ones()
        + (a[1] ^ b[1]).count_ones()
        + (a[2] ^ b[2]).count_ones()
        + (a[3] ^ b[3]).count_ones()
}

/// Match reference descriptors against live descriptors with Lowe ratio test `< 0.80`.
fn match_keypoints(
    ref_kps: &[OrientedKeypoint],
    live_kps: &[OrientedKeypoint],
) -> Vec<(usize, usize)> {
    if ref_kps.is_empty() || live_kps.len() < 2 {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for (ri, rk) in ref_kps.iter().enumerate() {
        let mut best_d = u32::MAX;
        let mut second_d = u32::MAX;
        let mut best_j = 0usize;
        for (li, lk) in live_kps.iter().enumerate() {
            let d = hamming(&rk.desc, &lk.desc);
            if d < best_d {
                second_d = best_d;
                best_d = d;
                best_j = li;
            } else if d < second_d {
                second_d = d;
            }
        }
        if best_d <= 84 && (best_d as f32) < 0.80 * (second_d as f32).max(1.0) {
            matches.push((ri, best_j));
        }
    }
    matches
}

/// Deterministic 2-point SE(2) RANSAC mapping `(xr, yr) -> (xl, yl)`.
fn ransac_se2(
    ref_kps: &[OrientedKeypoint],
    live_kps: &[OrientedKeypoint],
    matches: &[(usize, usize)],
    cx: f32,
    cy: f32,
) -> Option<(f32, f32, f32, usize)> {
    if matches.len() < 4 {
        return None;
    }
    let mlen = matches.len();
    let inlier_thresh2 = 3.5f32 * 3.5f32;
    let mut best_inliers: Vec<usize> = Vec::new();
    let mut best_pose = (0.0f32, 0.0f32, 0.0f32);

    let mut s: u64 = 0x517C_C1B7_2722_0A95;
    let mut next_idx = |bound: usize| -> usize {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s as usize) % bound
    };

    for _ in 0..160 {
        let i0 = next_idx(mlen);
        let i1 = next_idx(mlen);
        if i0 == i1 {
            continue;
        }
        let r0 = &ref_kps[matches[i0].0];
        let l0 = &live_kps[matches[i0].1];
        let r1 = &ref_kps[matches[i1].0];
        let l1 = &live_kps[matches[i1].1];

        let drx = r1.x - r0.x;
        let dry = r1.y - r0.y;
        let dlx = l1.x - l0.x;
        let dly = l1.y - l0.y;
        let dr = (drx * drx + dry * dry).sqrt();
        let dl = (dlx * dlx + dly * dly).sqrt();
        if dr < 10.0 || dl < 10.0 {
            continue;
        }
        let scale = dl / dr;
        if !(0.92..=1.08).contains(&scale) {
            continue;
        }

        let dtheta = dly.atan2(dlx) - dry.atan2(drx);
        let c = dtheta.cos();
        let sn = dtheta.sin();
        let xc0 = r0.x - cx;
        let yc0 = r0.y - cy;
        let dx = l0.x - (cx + c * xc0 - sn * yc0);
        let dy = l0.y - (cy + sn * xc0 + c * yc0);

        let mut inliers = Vec::new();
        for (mi, &(ri, li)) in matches.iter().enumerate() {
            let rp = &ref_kps[ri];
            let lp = &live_kps[li];
            let xc = rp.x - cx;
            let yc = rp.y - cy;
            let px = cx + c * xc - sn * yc + dx;
            let py = cy + sn * xc + c * yc + dy;
            let ex = lp.x - px;
            let ey = lp.y - py;
            if ex * ex + ey * ey <= inlier_thresh2 {
                inliers.push(mi);
            }
        }
        if inliers.len() > best_inliers.len() {
            best_inliers = inliers;
            best_pose = (dx, dy, dtheta);
        }
    }

    if best_inliers.len() < 4 {
        return None;
    }

    // Refine with Kabsch / rigid 2D Procrustes on all inliers
    let n = best_inliers.len() as f32;
    let (mut mr_x, mut mr_y, mut ml_x, mut ml_y) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for &mi in &best_inliers {
        let rp = &ref_kps[matches[mi].0];
        let lp = &live_kps[matches[mi].1];
        mr_x += rp.x;
        mr_y += rp.y;
        ml_x += lp.x;
        ml_y += lp.y;
    }
    mr_x /= n;
    mr_y /= n;
    ml_x /= n;
    ml_y /= n;
    let (mut a, mut b) = (0.0f32, 0.0f32);
    for &mi in &best_inliers {
        let rx = ref_kps[matches[mi].0].x - mr_x;
        let ry = ref_kps[matches[mi].0].y - mr_y;
        let lx = live_kps[matches[mi].1].x - ml_x;
        let ly = live_kps[matches[mi].1].y - ml_y;
        a += rx * lx + ry * ly;
        b += rx * ly - ry * lx;
    }
    let dtheta = b.atan2(a);
    let c = dtheta.cos();
    let sn = dtheta.sin();
    let rxc = mr_x - cx;
    let ryc = mr_y - cy;
    let dx = ml_x - (cx + c * rxc - sn * ryc);
    let dy = ml_y - (cy + sn * rxc + c * ryc);

    if dx.is_finite() && dy.is_finite() && dtheta.is_finite() {
        Some((dx, dy, dtheta, best_inliers.len()))
    } else {
        Some((best_pose.0, best_pose.1, best_pose.2, best_inliers.len()))
    }
}

/// 2D forward/inverse complex FFT of size `n × n` using pure-Rust `rustfft`.
fn fft2d(buf: &mut [Complex<f32>], n: usize, inverse: bool) {
    let mut planner = FftPlanner::<f32>::new();
    let fft = if inverse {
        planner.plan_fft_inverse(n)
    } else {
        planner.plan_fft_forward(n)
    };
    let mut col = vec![Complex::new(0.0f32, 0.0f32); n];
    for y in 0..n {
        fft.process(&mut buf[y * n..(y + 1) * n]);
    }
    for x in 0..n {
        for y in 0..n {
            col[y] = buf[y * n + x];
        }
        fft.process(&mut col);
        for y in 0..n {
            buf[y * n + x] = col[y];
        }
    }
    if inverse {
        let inv = 1.0 / (n * n) as f32;
        for c in buf.iter_mut() {
            *c *= inv;
        }
    }
}

fn resample_patch_128(src: &[f32], w: usize, h: usize, mask: &[u8]) -> Vec<f32> {
    let mut out = vec![0.0f32; FFT_N * FFT_N];
    let scale = (w.min(h) as f32) * 0.88 / FFT_N as f32;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let half = FFT_N as f32 * 0.5;

    for y in 0..FFT_N {
        let wy = 0.5 * (1.0 - (2.0 * PI * y as f32 / (FFT_N - 1) as f32).cos());
        let sy = cy + (y as f32 - half) * scale;
        for x in 0..FFT_N {
            let wx = 0.5 * (1.0 - (2.0 * PI * x as f32 / (FFT_N - 1) as f32).cos());
            let sx = cx + (x as f32 - half) * scale;
            let xi = sx.round() as isize;
            let yi = sy.round() as isize;
            if xi >= 0 && yi >= 0 && (xi as usize) < w && (yi as usize) < h {
                let m = mask[yi as usize * w + xi as usize];
                if m != 0 {
                    out[y * FFT_N + x] = sample_bilinear(src, w, h, sx, sy).unwrap_or(0.0) * wx * wy;
                }
            }
        }
    }
    out
}

fn build_fft_ref(structure: &[f32], w: usize, h: usize, mask: &[u8]) -> ReferenceFft {
    let patch_128 = resample_patch_128(structure, w, h, mask);
    let mut spec: Vec<Complex<f32>> = patch_128.iter().map(|&v| Complex::new(v, 0.0)).collect();
    fft2d(&mut spec, FFT_N, false);

    // Log magnitude shifted to center
    let mut mag = vec![0.0f32; FFT_N * FFT_N];
    let half = FFT_N / 2;
    for y in 0..FFT_N {
        let sy = (y + half) % FFT_N;
        for x in 0..FFT_N {
            let sx = (x + half) % FFT_N;
            mag[sy * FFT_N + sx] = (1.0 + spec[y * FFT_N + x].norm()).ln();
        }
    }

    // Polar spectrum on [0, 180°) (symmetric for real FFT)
    let mut polar = vec![0.0f32; POLAR_R * POLAR_A];
    let mut sum = 0.0f32;
    for a in 0..POLAR_A {
        let th = (a as f32) * (PI / POLAR_A as f32);
        let ct = th.cos();
        let st = th.sin();
        for r in 0..POLAR_R {
            let rf = 4.0 + (r as f32) * ((half as f32 - 6.0) / POLAR_R as f32);
            let px = half as f32 + rf * ct;
            let py = half as f32 + rf * st;
            let v = sample_bilinear(&mag, FFT_N, FFT_N, px, py).unwrap_or(0.0);
            polar[a * POLAR_R + r] = v;
            sum += v;
        }
    }
    let mean = sum / (POLAR_R * POLAR_A) as f32;
    let mut energy = 0.0f32;
    for v in &mut polar {
        *v -= mean;
        energy += *v * *v;
    }
    ReferenceFft {
        patch_128,
        polar_mag: polar,
        polar_energy: energy.sqrt().max(1e-5),
    }
}

/// Phase-correlation translation between two `128 × 128` patches (`(dx, dy, psr)`).
fn phase_correlate_128(ref_patch: &[f32], live_patch: &[f32]) -> (f32, f32, f32) {
    let mut fa: Vec<Complex<f32>> = ref_patch.iter().map(|&v| Complex::new(v, 0.0)).collect();
    let mut fb: Vec<Complex<f32>> = live_patch.iter().map(|&v| Complex::new(v, 0.0)).collect();
    fft2d(&mut fa, FFT_N, false);
    fft2d(&mut fb, FFT_N, false);

    let mut cross = vec![Complex::new(0.0f32, 0.0f32); FFT_N * FFT_N];
    for i in 0..(FFT_N * FFT_N) {
        let p = fb[i] * fa[i].conj();
        let n = p.norm();
        cross[i] = if n > 1e-6 { p / n } else { Complex::new(0.0, 0.0) };
    }
    fft2d(&mut cross, FFT_N, true);

    let mut peak_val = -1.0f32;
    let mut peak_x = 0usize;
    let mut peak_y = 0usize;
    let mut sum = 0.0f64;
    let mut sq = 0.0f64;
    for y in 0..FFT_N {
        for x in 0..FFT_N {
            let v = cross[y * FFT_N + x].re;
            if v > peak_val {
                peak_val = v;
                peak_x = x;
                peak_y = y;
            }
            sum += v as f64;
            sq += (v * v) as f64;
        }
    }
    let n_tot = (FFT_N * FFT_N) as f64;
    let mean = sum / n_tot;
    let std = ((sq / n_tot) - mean * mean).max(1e-8).sqrt();
    let psr = ((peak_val as f64 - mean) / std) as f32;

    // Parabolic sub-pixel peak refinement
    let get = |x: isize, y: isize| -> f32 {
        let wx = x.rem_euclid(FFT_N as isize) as usize;
        let wy = y.rem_euclid(FFT_N as isize) as usize;
        cross[wy * FFT_N + wx].re
    };
    let lx = get(peak_x as isize - 1, peak_y as isize);
    let rx = get(peak_x as isize + 1, peak_y as isize);
    let sub_x = if (lx - 2.0 * peak_val + rx).abs() > 1e-6 {
        (0.5 * (lx - rx) / (lx - 2.0 * peak_val + rx)).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    let ly = get(peak_x as isize, peak_y as isize - 1);
    let ry = get(peak_x as isize, peak_y as isize + 1);
    let sub_y = if (ly - 2.0 * peak_val + ry).abs() > 1e-6 {
        (0.5 * (ly - ry) / (ly - 2.0 * peak_val + ry)).clamp(-0.5, 0.5)
    } else {
        0.0
    };

    let mut dx = peak_x as f32 + sub_x;
    let mut dy = peak_y as f32 + sub_y;
    let half = FFT_N as f32 * 0.5;
    if dx > half {
        dx -= FFT_N as f32;
    }
    if dy > half {
        dy -= FFT_N as f32;
    }
    (dx, dy, psr)
}

fn rotate_patch_128(src: &[f32], theta_rad: f32) -> Vec<f32> {
    let mut out = vec![0.0f32; FFT_N * FFT_N];
    let half = FFT_N as f32 * 0.5;
    let c = theta_rad.cos();
    let s = theta_rad.sin();
    for y in 0..FFT_N {
        let dy = y as f32 - half;
        for x in 0..FFT_N {
            let dx = x as f32 - half;
            // Forward-rotate patch by +theta_rad => inverse-sample at -theta_rad
            let sx = half + c * dx + s * dy;
            let sy = half - s * dx + c * dy;
            out[y * FFT_N + x] = sample_bilinear(src, FFT_N, FFT_N, sx, sy).unwrap_or(0.0);
        }
    }
    out
}

/// Fourier-Mellin rotation + phase-correlation fallback for smooth/featureless skin.
fn fourier_mellin_se2(
    ref_fft: &ReferenceFft,
    live_fft: &ReferenceFft,
    w: usize,
    h: usize,
) -> Option<(f32, f32, f32, f32)> {
    let scale = (w.min(h) as f32) * 0.88 / FFT_N as f32;
    let denom = (ref_fft.polar_energy * live_fft.polar_energy).max(1e-5);

    // Correlate polar angle bins over [0, 180°)
    let mut scores = vec![(0.0f32, 0usize); POLAR_A];
    for shift in 0..POLAR_A {
        let mut dot = 0.0f32;
        for a in 0..POLAR_A {
            let la = (a + shift) % POLAR_A;
            let r0 = a * POLAR_R;
            let l0 = la * POLAR_R;
            for r in 0..POLAR_R {
                dot += ref_fft.polar_mag[r0 + r] * live_fft.polar_mag[l0 + r];
            }
        }
        scores[shift] = (dot / denom, shift);
    }
    scores.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    // Evaluate top 3 angle peaks plus their 180° ambiguity pairs
    let mut best_psr = 0.0f32;
    let mut best_pose = None;
    for &(_corr, shift) in scores.iter().take(3) {
        let deg = shift as f32 * (180.0 / POLAR_A as f32);
        for extra in [0.0f32, 180.0f32] {
            let mut th_deg = deg + extra;
            if th_deg > 180.0 {
                th_deg -= 360.0;
            }
            let th_rad = th_deg.to_radians();
            // Rotate ref patch forward by +th_rad to align with live patch
            let rotated_ref = rotate_patch_128(&ref_fft.patch_128, th_rad);
            let (dx128, dy128, psr) = phase_correlate_128(&rotated_ref, &live_fft.patch_128);
            if psr > best_psr {
                best_psr = psr;
                best_pose = Some((dx128 * scale, dy128 * scale, th_rad, psr));
            }
        }
    }
    best_pose
}

/// Evaluate masked normalized cross-correlation (NCC) and overlap percentage for `(dx, dy, dtheta)`.
pub fn evaluate_pose_ncc(
    ref_img: &[f32],
    ref_mask: &[u8],
    live_img: &[f32],
    live_mask: &[u8],
    w: usize,
    h: usize,
    dx: f32,
    dy: f32,
    dtheta: f32,
) -> (f32, f32) {
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let c = dtheta.cos();
    let s = dtheta.sin();

    let mut sum_r = 0.0f64;
    let mut sum_l = 0.0f64;
    let mut rr = 0.0f64;
    let mut ll = 0.0f64;
    let mut rl = 0.0f64;
    let mut overlap = 0usize;
    let mut total_ref = 0usize;

    for y in (0..h).step_by(2) {
        let yc = y as f32 - cy;
        for x in (0..w).step_by(2) {
            let idx = y * w + x;
            if ref_mask[idx] == 0 {
                continue;
            }
            total_ref += 1;
            let xc = x as f32 - cx;
            let lx = cx + c * xc - s * yc + dx;
            let ly = cy + s * xc + c * yc + dy;
            let lxi = lx.round() as isize;
            let lyi = ly.round() as isize;
            if lxi < 0 || lyi < 0 || (lxi as usize) >= w || (lyi as usize) >= h {
                continue;
            }
            if live_mask[lyi as usize * w + lxi as usize] == 0 {
                continue;
            }
            if let Some(lv) = sample_bilinear(live_img, w, h, lx, ly) {
                let rv = ref_img[idx] as f64;
                let lvd = lv as f64;
                sum_r += rv;
                sum_l += lvd;
                rr += rv * rv;
                ll += lvd * lvd;
                rl += rv * lvd;
                overlap += 1;
            }
        }
    }

    if overlap < 50 || total_ref == 0 {
        return (0.0, 0.0);
    }
    let nf = overlap as f64;
    let cov = rl - (sum_r * sum_l) / nf;
    let vr = (rr - (sum_r * sum_r) / nf).max(1e-9);
    let vl = (ll - (sum_l * sum_l) / nf).max(1e-9);
    let ncc = (cov / (vr * vl).sqrt()) as f32;
    let overlap_pct = 100.0 * (overlap as f32 / total_ref as f32);
    (ncc.clamp(-1.0, 1.0), overlap_pct)
}

/// Solve a `3 × 3` linear system `A x = b` via Gaussian elimination with partial pivoting.
fn solve_3x3(mut a: [[f64; 3]; 3], mut b: [f64; 3]) -> Option<[f64; 3]> {
    for col in 0..3 {
        let mut pivot = col;
        for row in (col + 1)..3 {
            if a[row][col].abs() > a[pivot][col].abs() {
                pivot = row;
            }
        }
        if a[pivot][col].abs() < 1e-9 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        let div = a[col][col];
        for row in (col + 1)..3 {
            let f = a[row][col] / div;
            for k in col..3 {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = [0.0f64; 3];
    for i in (0..3).rev() {
        let mut s = b[i];
        for k in (i + 1)..3 {
            s -= a[i][k] * x[k];
        }
        x[i] = s / a[i][i];
    }
    if x.iter().all(|v| v.is_finite()) {
        Some(x)
    } else {
        None
    }
}

/// Gauss-Newton SE(2) alignment refinement (forward additive Lucas-Kanade over masked DoG).
fn refine_se2_lk(
    ref_img: &[f32],
    ref_mask: &[u8],
    live_img: &[f32],
    live_mask: &[u8],
    w: usize,
    h: usize,
    mut dx: f32,
    mut dy: f32,
    mut dtheta: f32,
    iters: usize,
) -> (f32, f32, f32) {
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;

    for _ in 0..iters {
        let c = dtheta.cos();
        let s = dtheta.sin();
        let mut h_mat = [[0.0f64; 3]; 3];
        let mut g_vec = [0.0f64; 3];
        let mut count = 0usize;

        for y in (2..(h.saturating_sub(2))).step_by(2) {
            let yc = y as f32 - cy;
            for x in (2..(w.saturating_sub(2))).step_by(2) {
                let idx = y * w + x;
                if ref_mask[idx] == 0 {
                    continue;
                }
                let xc = x as f32 - cx;
                let lx = cx + c * xc - s * yc + dx;
                let ly = cy + s * xc + c * yc + dy;
                if lx < 2.0 || ly < 2.0 || lx >= (w as f32 - 3.0) || ly >= (h as f32 - 3.0) {
                    continue;
                }
                if live_mask[ly.round() as usize * w + lx.round() as usize] == 0 {
                    continue;
                }
                let lv = match sample_bilinear(live_img, w, h, lx, ly) {
                    Some(v) => v,
                    None => continue,
                };
                let gx = 0.5
                    * (sample_bilinear(live_img, w, h, lx + 1.0, ly).unwrap_or(lv)
                        - sample_bilinear(live_img, w, h, lx - 1.0, ly).unwrap_or(lv));
                let gy = 0.5
                    * (sample_bilinear(live_img, w, h, lx, ly + 1.0).unwrap_or(lv)
                        - sample_bilinear(live_img, w, h, lx, ly - 1.0).unwrap_or(lv));
                let d_lx_dth = -s * xc - c * yc;
                let d_ly_dth = c * xc - s * yc;

                let j = [gx as f64, gy as f64, (gx * d_lx_dth + gy * d_ly_dth) as f64];
                let err = (ref_img[idx] - lv) as f64;
                for r in 0..3 {
                    g_vec[r] += j[r] * err;
                    for col in 0..3 {
                        h_mat[r][col] += j[r] * j[col];
                    }
                }
                count += 1;
            }
        }
        if count < 100 {
            break;
        }
        // Mild Tikhonov damping for stability on smooth skin
        h_mat[0][0] += 1e-2;
        h_mat[1][1] += 1e-2;
        h_mat[2][2] += 1e2;

        let step = match solve_3x3(h_mat, g_vec) {
            Some(s) => s,
            None => break,
        };
        let ddx = (step[0] as f32).clamp(-6.0, 6.0);
        let ddy = (step[1] as f32).clamp(-6.0, 6.0);
        let ddt = (step[2] as f32).clamp(-0.15, 0.15);
        dx += ddx;
        dy += ddy;
        dtheta += ddt;
        if ddx.abs() < 0.02 && ddy.abs() < 0.02 && ddt.abs() < 0.0005 {
            break;
        }
    }
    (dx, dy, normalize_angle(dtheta))
}

#[inline]
fn normalize_angle(mut rad: f32) -> f32 {
    while rad > PI {
        rad -= 2.0 * PI;
    }
    while rad < -PI {
        rad += 2.0 * PI;
    }
    rad
}

/// Unpack a single packed MIPI RAW10 frame (`5 bytes / 4 pixels`) into `(H, W)` `u16`.
pub(crate) fn unpack_raw10_frame(data: &[u8], w: usize, h: usize) -> Result<Vec<u16>, LoupeError> {
    let expected_packed = (w * h * 5) / 4;
    let expected_u16 = w * h * 2;
    if data.len() == expected_packed && w % 4 == 0 {
        let mut out = vec![0u16; w * h];
        for (chunk, dst) in data.chunks_exact(5).zip(out.chunks_exact_mut(4)) {
            let b4 = chunk[4] as u16;
            dst[0] = ((chunk[0] as u16) << 2) | (b4 & 0x03);
            dst[1] = ((chunk[1] as u16) << 2) | ((b4 >> 2) & 0x03);
            dst[2] = ((chunk[2] as u16) << 2) | ((b4 >> 4) & 0x03);
            dst[3] = ((chunk[3] as u16) << 2) | ((b4 >> 6) & 0x03);
        }
        Ok(out)
    } else if data.len() == expected_u16 {
        let mut out = vec![0u16; w * h];
        for (c, d) in data.chunks_exact(2).zip(out.iter_mut()) {
            *d = u16::from_le_bytes([c[0], c[1]]) & 0x03FF;
        }
        Ok(out)
    } else {
        Err(LoupeError::Protocol(format!(
            "unexpected RAW10 byte length {} for {}x{}",
            data.len(),
            w,
            h
        )))
    }
}

/// Fast-demosaic a RAW10 VD16GZ frame to a 4× binned `u8` RGBA preview image.
pub(crate) fn raw10_to_preview_rgba(raw10: &[u8], w: usize, h: usize) -> Result<(usize, usize, Vec<u8>), LoupeError> {
    let unpacked = unpack_raw10_frame(raw10, w, h)?;
    let gray8: Vec<u8> = unpacked.iter().map(|&v| ((v >> 2).min(255)) as u8).collect();
    let cfg = crate::demosaic::DemosaicConfig {
        origin: CfaOrigin::VD16GZ_FULL_SENSOR,
        output_layout: crate::demosaic::PixelLayout::Rgba8,
        ..crate::demosaic::DemosaicConfig::strategy_b_preview()
    };
    let img = demosaic_raw_cfa_binned(&gray8, w, h, cfg)?;
    let dst = downsample_rgba(&img.data, img.width, img.height, GUIDE_W, GUIDE_H);
    Ok((GUIDE_W, GUIDE_H, dst))
}

impl ReferenceFingerprint {
    /// Build a guidance fingerprint from an RGBA8 image (automatically downsampled to `272×336`).
    pub fn from_rgba(
        scan_id: impl Into<String>,
        label: impl Into<String>,
        captured_at_utc: Option<String>,
        rgba: &[u8],
        src_w: usize,
        src_h: usize,
    ) -> Self {
        let preview_rgba = downsample_rgba(rgba, src_w, src_h, GUIDE_W, GUIDE_H);
        let mask = build_skin_mask(GUIDE_W, GUIDE_H);
        let luma = rgba_to_green_luma(&preview_rgba, GUIDE_W, GUIDE_H);
        let structure = extract_structure_map(&luma, GUIDE_W, GUIDE_H, &mask);
        let keypoints = extract_keypoints(&structure, GUIDE_W, GUIDE_H, &mask);
        let fft_128 = build_fft_ref(&structure, GUIDE_W, GUIDE_H, &mask);

        Self {
            scan_id: scan_id.into(),
            label: label.into(),
            captured_at_utc,
            width: GUIDE_W,
            height: GUIDE_H,
            mask,
            structure,
            preview_rgba,
            keypoints,
            fft_128,
        }
    }

    /// Build a guidance fingerprint from an `LPB1` 12-frame RAW10 burst file (`burst_*.bin`).
    /// Prefers frame index 5 (`05_CROSS_POL`), falling back to frame 0 if fewer than 6 frames.
    pub fn from_burst_file(path: impl AsRef<Path>) -> Result<Self, LoupeError> {
        let path_ref = path.as_ref();
        let bytes = fs::read(path_ref)?;
        if bytes.len() < BURST_HEADER_LEN {
            return Err(LoupeError::Protocol("burst file too short".into()));
        }
        let hdr = BurstHeader::decode(&bytes[..BURST_HEADER_LEN])?;
        let w = hdr.width as usize;
        let h = hdr.height as usize;
        let nf = hdr.num_frames as usize;
        if w == 0 || h == 0 || nf == 0 {
            return Err(LoupeError::Protocol("invalid burst dimensions".into()));
        }
        let frame_bytes = (w * h * 5) / 4;
        let payload = &bytes[BURST_HEADER_LEN..];
        let idx = if nf > 5 { 5 } else { 0 };
        let start = idx * frame_bytes;
        if start + frame_bytes > payload.len() {
            return Err(LoupeError::Protocol("burst file truncated".into()));
        }
        let (pw, ph, rgba) = raw10_to_preview_rgba(&payload[start..start + frame_bytes], w, h)?;
        let fname = path_ref
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("burst.bin")
            .to_string();
        Ok(Self::from_rgba(
            path_ref.to_string_lossy().to_string(),
            fname,
            None,
            &rgba,
            pw,
            ph,
        ))
    }

    /// Build a guidance fingerprint from a signed `.loupe` capture archive.
    /// Prefers the cross-polarized white frame (`"cross"` or `"xpol"`), else the first frame.
    pub fn from_loupe_archive(path: impl AsRef<Path>) -> Result<Self, LoupeError> {
        let path_ref = path.as_ref();
        let archive = LoupeArchive::from_file(path_ref)?;
        let picked = archive
            .frames
            .iter()
            .find(|(k, _)| {
                let low = k.to_lowercase();
                low.contains("cross") || low.contains("xpol")
            })
            .or_else(|| archive.frames.iter().next())
            .ok_or_else(|| LoupeError::MissingArchiveEntry("frames/*.raw10".into()))?;

        let (w, h) = if let Some(ref lcal_bytes) = archive.lcal_bin {
            if let Ok(parsed) = crate::lcal::parse_lcal(lcal_bytes) {
                (parsed.intrinsics.width as usize, parsed.intrinsics.height as usize)
            } else {
                (1124, 1364)
            }
        } else {
            (1124, 1364)
        };
        let (pw, ph, rgba) = raw10_to_preview_rgba(picked.1, w, h)?;
        let fname = path_ref
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("capture.loupe")
            .to_string();
        Ok(Self::from_rgba(
            path_ref.to_string_lossy().to_string(),
            fname,
            Some(archive.manifest.captured_at_utc),
            &rgba,
            pw,
            ph,
        ))
    }
}

/// Pure-Rust multi-reference SE(2) guidance tracker.
pub struct GuidanceTracker {
    references: Vec<ReferenceFingerprint>,
    last_match_idx: Option<usize>,
    last_pose: Option<(f32, f32, f32)>,
    smoothed_pose: Option<(f32, f32, f32)>,
}

impl Default for GuidanceTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl GuidanceTracker {
    pub fn new() -> Self {
        Self {
            references: Vec::new(),
            last_match_idx: None,
            last_pose: None,
            smoothed_pose: None,
        }
    }

    pub fn set_references(&mut self, refs: Vec<ReferenceFingerprint>) {
        self.references = refs;
        self.last_match_idx = None;
        self.last_pose = None;
        self.smoothed_pose = None;
    }

    pub fn reference_count(&self) -> usize {
        self.references.len()
    }

    pub fn has_references(&self) -> bool {
        !self.references.is_empty()
    }

    /// Estimate the best SE(2) alignment between the live preview RGBA frame and active reference(s).
    pub fn update_rgba(
        &mut self,
        rgba: &[u8],
        src_w: usize,
        src_h: usize,
    ) -> Option<AlignmentEstimate> {
        if self.references.is_empty() {
            return None;
        }
        let t0 = Instant::now();
        let live_rgba = downsample_rgba(rgba, src_w, src_h, GUIDE_W, GUIDE_H);
        let mask = build_skin_mask(GUIDE_W, GUIDE_H);
        let luma = rgba_to_green_luma(&live_rgba, GUIDE_W, GUIDE_H);
        let sharpness = compute_sharpness(&luma, GUIDE_W, GUIDE_H, &mask);
        let structure = extract_structure_map(&luma, GUIDE_W, GUIDE_H, &mask);
        let live_kps = extract_keypoints(&structure, GUIDE_W, GUIDE_H, &mask);
        let live_fft = build_fft_ref(&structure, GUIDE_W, GUIDE_H, &mask);

        let cx = GUIDE_W as f32 * 0.5;
        let cy = GUIDE_H as f32 * 0.5;

        // Fast tracking path on last locked reference
        if let (Some(ri), Some((pdx, pdy, pdt))) = (self.last_match_idx, self.last_pose) {
            if ri < self.references.len() {
                let r = &self.references[ri];
                let (dx, dy, dt) =
                    refine_se2_lk(&r.structure, &r.mask, &structure, &mask, GUIDE_W, GUIDE_H, pdx, pdy, pdt, 5);
                let (ncc, overlap) =
                    evaluate_pose_ncc(&r.structure, &r.mask, &structure, &mask, GUIDE_W, GUIDE_H, dx, dy, dt);
                if ncc >= 0.28 {
                    let est = self.finalize_estimate(ri, dx, dy, dt, ncc, 0, overlap, sharpness, "ic_lk", &live_kps, t0);
                    return Some(est);
                }
            }
        }

        // Full acquisition across all active references
        let mut best: Option<(usize, f32, f32, f32, f32, usize, f32, &'static str)> = None;

        for (ri, r) in self.references.iter().enumerate() {
            // Stage 1A: Oriented FAST + rBRIEF-256 + 2-pt SE(2) RANSAC
            let matches = match_keypoints(&r.keypoints, &live_kps);
            if let Some((dx0, dy0, dt0, inliers)) = ransac_se2(&r.keypoints, &live_kps, &matches, cx, cy) {
                let (dx, dy, dt) =
                    refine_se2_lk(&r.structure, &r.mask, &structure, &mask, GUIDE_W, GUIDE_H, dx0, dy0, dt0, 4);
                let (ncc, overlap) =
                    evaluate_pose_ncc(&r.structure, &r.mask, &structure, &mask, GUIDE_W, GUIDE_H, dx, dy, dt);
                if best.as_ref().is_none_or(|b| ncc > b.4) {
                    best = Some((ri, dx, dy, dt, ncc, inliers, overlap, "orb_ransac"));
                }
            }

            // Stage 1B: Fourier-Mellin + Phase Correlation fallback when feature match is weak
            if best.as_ref().is_none_or(|b| b.0 != ri || b.5 < 8 || b.4 < 0.40) {
                if let Some((dx0, dy0, dt0, _psr)) = fourier_mellin_se2(&r.fft_128, &live_fft, GUIDE_W, GUIDE_H) {
                    let (dx, dy, dt) =
                        refine_se2_lk(&r.structure, &r.mask, &structure, &mask, GUIDE_W, GUIDE_H, dx0, dy0, dt0, 5);
                    let (ncc, overlap) =
                        evaluate_pose_ncc(&r.structure, &r.mask, &structure, &mask, GUIDE_W, GUIDE_H, dx, dy, dt);
                    if best.as_ref().is_none_or(|b| ncc > b.4) {
                        best = Some((ri, dx, dy, dt, ncc, 0, overlap, "phase_corr"));
                    }
                }
            }
        }

        match best {
            Some((ri, dx, dy, dt, ncc, inliers, overlap, method)) if ncc >= 0.24 => {
                Some(self.finalize_estimate(ri, dx, dy, dt, ncc, inliers, overlap, sharpness, method, &live_kps, t0))
            }
            _ => {
                self.last_match_idx = None;
                self.last_pose = None;
                self.smoothed_pose = None;
                let first = &self.references[0];
                Some(AlignmentEstimate::searching(
                    &first.scan_id,
                    &first.label,
                    sharpness,
                    t0.elapsed().as_secs_f32() * 1000.0,
                ))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_estimate(
        &mut self,
        ri: usize,
        dx: f32,
        dy: f32,
        dt: f32,
        ncc: f32,
        inliers: usize,
        overlap: f32,
        sharpness: f32,
        method: &str,
        live_kps: &[OrientedKeypoint],
        t0: Instant,
    ) -> AlignmentEstimate {
        // Exponential smoothing for steady HUD guidance arrow
        let (sdx, sdy, sdt) = if self.last_match_idx == Some(ri) {
            if let Some((px, py, pt)) = self.smoothed_pose {
                let a = 0.55f32;
                let d_ang = normalize_angle(dt - pt);
                (px + a * (dx - px), py + a * (dy - py), normalize_angle(pt + a * d_ang))
            } else {
                (dx, dy, dt)
            }
        } else {
            (dx, dy, dt)
        };
        self.last_match_idx = Some(ri);
        self.last_pose = Some((dx, dy, dt));
        self.smoothed_pose = Some((sdx, sdy, sdt));

        let dx_mm = sdx * GUIDE_MM_PER_PX;
        let dy_mm = sdy * GUIDE_MM_PER_PX;
        let dtheta_deg = sdt.to_degrees();
        let dist_mm = dx_mm.hypot(dy_mm);

        let state = if dist_mm < 1.5 && dtheta_deg.abs() < 5.0 && ncc >= 0.38 {
            "locked"
        } else if dist_mm < 4.5 && dtheta_deg.abs() < 15.0 && ncc >= 0.30 {
            "aligning"
        } else if ncc >= 0.24 {
            "near"
        } else {
            "searching"
        };

        let confidence = (ncc * 0.75 + (inliers.min(25) as f32 / 25.0) * 0.25).clamp(0.0, 1.0);
        let r = &self.references[ri];

        // Project top 24 reference landmarks into live frame coordinates for Hybrid #4 overlay
        let cx = GUIDE_W as f32 * 0.5;
        let cy = GUIDE_H as f32 * 0.5;
        let c = sdt.cos();
        let s = sdt.sin();
        let inv_w = 1.0 / (GUIDE_W as f32);
        let inv_h = 1.0 / (GUIDE_H as f32);
        let mut landmarks = Vec::with_capacity(24);
        for kp in r.keypoints.iter().take(24) {
            let xc = kp.x - cx;
            let yc = kp.y - cy;
            let px = cx + c * xc - s * yc + sdx;
            let py = cy + s * xc + c * yc + sdy;
            if px < 0.0 || py < 0.0 || px >= GUIDE_W as f32 || py >= GUIDE_H as f32 {
                continue;
            }
            let mut best_d2 = 25.0f32; // 5 px snap radius
            let mut lx = px;
            let mut ly = py;
            let mut matched = false;
            for lkp in live_kps {
                let d2 = (lkp.x - px) * (lkp.x - px) + (lkp.y - py) * (lkp.y - py);
                if d2 < best_d2 {
                    best_d2 = d2;
                    lx = lkp.x;
                    ly = lkp.y;
                    matched = true;
                }
            }
            landmarks.push(LandmarkPoint {
                ref_x: (kp.x * inv_w).clamp(0.0, 1.0),
                ref_y: (kp.y * inv_h).clamp(0.0, 1.0),
                live_x: (lx * inv_w).clamp(0.0, 1.0),
                live_y: (ly * inv_h).clamp(0.0, 1.0),
                matched,
            });
        }

        AlignmentEstimate {
            matched_scan_id: r.scan_id.clone(),
            matched_label: r.label.clone(),
            state: state.to_string(),
            dx_mm,
            dy_mm,
            dtheta_deg,
            dx_px: sdx,
            dy_px: sdy,
            ncc,
            inliers,
            confidence,
            overlap_pct: overlap,
            sharpness,
            method: method.to_string(),
            elapsed_ms: t0.elapsed().as_secs_f32() * 1000.0,
            landmarks,
        }
    }
}

/// One-shot SE(2) alignment between two equal-sized RGBA8 images.
pub fn align_rgba_se2(
    ref_rgba: &[u8],
    live_rgba: &[u8],
    w: usize,
    h: usize,
) -> AlignmentEstimate {
    let mut tracker = GuidanceTracker::new();
    let fp = ReferenceFingerprint::from_rgba("baseline", "Baseline", None, ref_rgba, w, h);
    tracker.set_references(vec![fp]);
    tracker
        .update_rgba(live_rgba, w, h)
        .unwrap_or_else(|| AlignmentEstimate::searching("baseline", "Baseline", 0.0, 0.0))
}

/// Warp a `live` RGBA8 image back onto `reference` coordinates using `(dx_px, dy_px, dtheta_rad)`
/// defined at `GUIDE_W × GUIDE_H` scale.
pub fn warp_rgba_se2_to_ref(
    live_rgba: &[u8],
    w: usize,
    h: usize,
    dx_guide_px: f32,
    dy_guide_px: f32,
    dtheta_rad: f32,
) -> Vec<u8> {
    let sx = w as f32 / GUIDE_W as f32;
    let sy = h as f32 / GUIDE_H as f32;
    let dx = dx_guide_px * sx;
    let dy = dy_guide_px * sy;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let c = dtheta_rad.cos();
    let s = dtheta_rad.sin();

    let mut out = vec![0u8; w * h * 4];
    for yr in 0..h {
        let yc = yr as f32 - cy;
        for xr in 0..w {
            let xc = xr as f32 - cx;
            let xl = cx + c * xc - s * yc + dx;
            let yl = cy + s * xc + c * yc + dy;
            let o = (yr * w + xr) * 4;
            if xl < 0.0 || yl < 0.0 || xl > (w as f32 - 1.001) || yl > (h as f32 - 1.001) {
                out[o + 3] = 255;
                continue;
            }
            let x0 = xl.floor() as usize;
            let y0 = yl.floor() as usize;
            let x1 = (x0 + 1).min(w - 1);
            let y1 = (y0 + 1).min(h - 1);
            let fx = xl - x0 as f32;
            let fy = yl - y0 as f32;
            let i00 = (y0 * w + x0) * 4;
            let i10 = (y0 * w + x1) * 4;
            let i01 = (y1 * w + x0) * 4;
            let i11 = (y1 * w + x1) * 4;
            for ch in 0..3 {
                let top = live_rgba[i00 + ch] as f32
                    + (live_rgba[i10 + ch] as f32 - live_rgba[i00 + ch] as f32) * fx;
                let bot = live_rgba[i01 + ch] as f32
                    + (live_rgba[i11 + ch] as f32 - live_rgba[i01 + ch] as f32) * fx;
                out[o + ch] = (top + (bot - top) * fy).clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = 255;
        }
    }
    out
}
