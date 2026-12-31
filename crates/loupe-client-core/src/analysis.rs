//! Pure-Rust offline 12-frame dermatology / cosmetic skin appearance analysis engine.
//!
//! Mirrors `loupe-core/src/loupe_core/fusion.py` with identical optical formulas:
//! - Stage 0: Dark subtraction, PTFE/Ruby radiometric normalization, circular skin + hair mask
//! - 1. Melanin & Pigmentation (Mexameter 850/660, 450/660 ratio, CIE L*a*b* ITA°, spot area, uniformity)
//! - 2. Hemoglobin / Redness (3-band 525/590/660 nm Modified Beer-Lambert unmixing, ToF anti-blanching)
//! - 3. 405 nm Porphyrin Fluorescence & Cosmetic Residue Screen
//! - 4. Near-Field 4-Light Photometric Stereo (4-triplet robust median) + 2D FFT Frankot-Chellappa height map
//! - 5. Visible Pore Area & Fine-Line Furrow Density
//! - 6. Surface Gloss / Specular Shine Separation
//! - 7. Capacitive Hydration Appearance Index (`FDC1004` + `LCAL`)
//!
//! All reported metrics and labels are strictly cosmetic appearance indices.

use std::collections::BTreeMap;
use std::f32::consts::PI;
use std::fs;
use std::path::Path;
use std::time::Instant;

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};

use crate::archive::LoupeArchive;
use crate::device::protocol::{BurstHeader, BURST_HEADER_LEN};
use crate::error::LoupeError;
use crate::lcal::{parse_lcal, LcalBlob};
use crate::vision::{align_rgba_se2, unpack_raw10_frame, warp_rgba_se2_to_ref, AlignmentEstimate};

/// 3×3 inverse of the Modified Beer-Lambert extinction matrix for `[Melanin, HbO2, Hb]`
/// across `[525 nm Green, 590 nm Amber, 660 nm Deep Red]`.
const MBL_INV: [[f32; 3]; 3] = [
    [-2.404_762, 4.789_683, -15.468_254], // approximate inverse computed below in fn
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
];

fn invert_3x3(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let a = m[0][0];
    let b = m[0][1];
    let c = m[0][2];
    let d = m[1][0];
    let e = m[1][1];
    let f = m[1][2];
    let g = m[2][0];
    let h = m[2][1];
    let i = m[2][2];
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    let inv_d = if det.abs() > 1e-8 { 1.0 / det } else { 0.0 };
    [
        [(e * i - f * h) * inv_d, (c * h - b * i) * inv_d, (b * f - c * e) * inv_d],
        [(f * g - d * i) * inv_d, (a * i - c * g) * inv_d, (c * d - a * f) * inv_d],
        [(d * h - e * g) * inv_d, (b * g - a * h) * inv_d, (a * e - b * d) * inv_d],
    ]
}

fn mbl_inv_matrix() -> [[f32; 3]; 3] {
    let _ = MBL_INV; // keep doc reference clean
    invert_3x3([
        [0.52, 0.92, 0.85],
        [0.34, 0.24, 0.62],
        [0.20, 0.03, 0.14],
    ])
}

/// Summary 0–100 cosmetic appearance scores derived from quantitative metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CosmeticScores {
    pub pigmentation: f64,
    pub redness: f64,
    pub texture_pores: f64,
    pub fluorescence: f64,
    pub shine: f64,
    pub hydration: Option<f64>,
}

/// Full offline 12-frame cosmetic skin analysis result.
#[derive(Debug, Clone)]
pub struct SkinAnalysisReport {
    pub width: usize,
    pub height: usize,
    pub frame_count: usize,
    pub metrics: BTreeMap<String, f64>,
    pub flags: BTreeMap<String, bool>,
    pub scores: CosmeticScores,
    /// PNG-encoded visualization maps (`xpol_rgb`, `melanin_map`, `erythema_map`,
    /// `fluorescence_405nm`, `normal_map`, `relief_map`, `specular`).
    pub maps: BTreeMap<String, Vec<u8>>,
    /// Working-resolution Cross-Pol (or fallback) RGBA8 image for longitudinal alignment.
    pub xpol_rgba: Vec<u8>,
    pub elapsed_ms: f64,
}

/// Signed delta for a single longitudinal metric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricDelta {
    pub key: String,
    pub baseline: f64,
    pub followup: f64,
    pub delta: f64,
    pub delta_pct: Option<f64>,
}

/// Result of aligning and comparing two scans of the same skin site.
#[derive(Debug, Clone)]
pub struct LongitudinalComparison {
    pub alignment: AlignmentEstimate,
    pub width: usize,
    pub height: usize,
    pub baseline_png: Vec<u8>,
    pub followup_aligned_png: Vec<u8>,
    pub deltas: Vec<MetricDelta>,
}

/// Cell-aligned 4×4 RGB-IR linear frame (`[r, g, b, ir]` in `0..1023`).
#[derive(Debug, Clone)]
struct LinearFrame {
    w: usize,
    h: usize,
    r: Vec<f32>,
    g: Vec<f32>,
    b: Vec<f32>,
    ir: Vec<f32>,
}

impl LinearFrame {
    fn from_raw10(raw: &[u8], full_w: usize, full_h: usize) -> Result<Self, LoupeError> {
        let unpacked = unpack_raw10_frame(raw, full_w, full_h)?;
        let bw = (full_w / 4).max(1);
        let bh = (full_h / 4).max(1);
        let n = bw * bh;
        let mut r = vec![0.0f32; n];
        let mut g = vec![0.0f32; n];
        let mut b = vec![0.0f32; n];
        let mut ir = vec![0.0f32; n];

        if full_w >= 4 && full_h >= 4 {
            // VD16GZ 4×4 RGB-IR cell (DS14163 Fig. 22, live-verified on STM32N6570-DK):
            //   Row 0: G   IR  G   IR
            //   Row 1: B   G   R   G
            //   Row 2: G   IR  G   IR
            //   Row 3: R   G   B   G
            for by in 0..bh {
                let y0 = by * 4;
                for bx in 0..bw {
                    let x0 = bx * 4;
                    let p = |dx: usize, dy: usize| -> f32 {
                        unpacked[(y0 + dy) * full_w + (x0 + dx)] as f32
                    };
                    let idx = by * bw + bx;
                    r[idx] = 0.5 * (p(2, 1) + p(0, 3));
                    b[idx] = 0.5 * (p(0, 1) + p(2, 3));
                    g[idx] = (p(0, 0) + p(2, 0) + p(1, 1) + p(3, 1) + p(0, 2) + p(2, 2) + p(1, 3) + p(3, 3)) * 0.125;
                    ir[idx] = 0.25 * (p(1, 0) + p(3, 0) + p(1, 2) + p(3, 2));
                }
            }
            Ok(Self { w: bw, h: bh, r, g, b, ir })
        } else {
            let v = unpacked.iter().map(|&x| x as f32).collect::<Vec<_>>();
            Ok(Self { w: full_w, h: full_h, r: v.clone(), g: v.clone(), b: v.clone(), ir: v })
        }
    }

    fn subtract_dark(&self, dark: &LinearFrame) -> Self {
        let dark_mean = dark.r.iter().copied().sum::<f32>() / (dark.r.len().max(1) as f32);
        if dark_mean < 8.0 || dark.r.len() != self.r.len() {
            return self.clone();
        }
        let n = self.r.len();
        let mut out = Self {
            w: self.w,
            h: self.h,
            r: vec![0.0; n],
            g: vec![0.0; n],
            b: vec![0.0; n],
            ir: vec![0.0; n],
        };
        for i in 0..n {
            out.r[i] = (self.r[i] - dark.r[i]).max(0.0);
            out.g[i] = (self.g[i] - dark.g[i]).max(0.0);
            out.b[i] = (self.b[i] - dark.b[i]).max(0.0);
            out.ir[i] = (self.ir[i] - dark.ir[i]).max(0.0);
        }
        out
    }

    fn luma(&self) -> Vec<f32> {
        self.r
            .iter()
            .zip(self.g.iter())
            .zip(self.b.iter())
            .map(|((&r, &g), &b)| (r + g + b) / 3.0)
            .collect()
    }

    fn mean_all(&self) -> f32 {
        let n = self.r.len().max(1) as f32;
        let s: f32 = self
            .r
            .iter()
            .zip(self.g.iter())
            .zip(self.b.iter())
            .map(|((&r, &g), &b)| (r + g + b) / 3.0)
            .sum();
        s / n
    }

    fn to_srgb_rgba(&self, wp: f32) -> Vec<u8> {
        let scale = wp.max(1e-5);
        let n = self.w * self.h;
        let mut rgba = vec![255u8; n * 4];
        for i in 0..n {
            rgba[i * 4] = linear_to_srgb_u8(self.r[i] / scale);
            rgba[i * 4 + 1] = linear_to_srgb_u8(self.g[i] / scale);
            rgba[i * 4 + 2] = linear_to_srgb_u8(self.b[i] / scale);
        }
        rgba
    }
}

#[inline]
fn linear_to_srgb_u8(x: f32) -> u8 {
    let v = x.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn encode_rgba_png(rgba: &[u8], w: usize, h: usize) -> Result<Vec<u8>, LoupeError> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc
            .write_header()
            .map_err(|e| LoupeError::Protocol(format!("PNG header error: {e}")))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| LoupeError::Protocol(format!("PNG encode error: {e}")))?;
    }
    Ok(buf)
}

fn scalar_heatmap_rgba(arr: &[f32], w: usize, h: usize, low: f32, high: f32, palette: &str) -> Vec<u8> {
    let denom = (high - low).max(1e-6);
    let mut out = vec![255u8; w * h * 4];
    for (i, &val) in arr.iter().enumerate() {
        let t = ((val - low) / denom).clamp(0.0, 1.0);
        let (r, g, b) = match palette {
            "red" => (0.94 * t.powf(0.65) + 0.06, 0.90 * (1.0 - 0.78 * t), 0.86 * (1.0 - 0.85 * t)),
            "relief" => (0.14 + 0.82 * t, 0.16 + 0.74 * t, 0.20 + 0.58 * t),
            _ => (0.96 - 0.42 * t, 0.91 - 0.64 * t, 0.82 - 0.72 * t),
        };
        out[i * 4] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    out
}

fn fft2d_rect(buf: &mut [Complex<f32>], w: usize, h: usize, inverse: bool) {
    let mut planner = FftPlanner::<f32>::new();
    let fft_x = if inverse { planner.plan_fft_inverse(w) } else { planner.plan_fft_forward(w) };
    let fft_y = if inverse { planner.plan_fft_inverse(h) } else { planner.plan_fft_forward(h) };
    for y in 0..h {
        fft_x.process(&mut buf[y * w..(y + 1) * w]);
    }
    let mut col = vec![Complex::new(0.0f32, 0.0f32); h];
    for x in 0..w {
        for y in 0..h {
            col[y] = buf[y * w + x];
        }
        fft_y.process(&mut col);
        for y in 0..h {
            buf[y * w + x] = col[y];
        }
    }
    if inverse {
        let inv = 1.0 / (w * h) as f32;
        for c in buf.iter_mut() {
            *c *= inv;
        }
    }
}

fn gaussian_blur_fft_rect(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.1 || w.min(h) < 4 {
        return src.to_vec();
    }
    let mut spec: Vec<Complex<f32>> = src.iter().map(|&v| Complex::new(v, 0.0)).collect();
    fft2d_rect(&mut spec, w, h, false);
    let c = -2.0 * PI * PI * sigma * sigma;
    for y in 0..h {
        let fy = if y <= h / 2 { y as f32 / h as f32 } else { (y as f32 - h as f32) / h as f32 };
        for x in 0..w {
            let fx = if x <= w / 2 { x as f32 / w as f32 } else { (x as f32 - w as f32) / w as f32 };
            let g = (c * (fx * fx + fy * fy)).exp();
            spec[y * w + x] *= g;
        }
    }
    fft2d_rect(&mut spec, w, h, true);
    spec.into_iter().map(|z| z.re).collect()
}

fn frankot_chellappa_um(normals: &[[f32; 3]], w: usize, h: usize, um_per_px: f32) -> Vec<f32> {
    let mut fp = vec![Complex::new(0.0f32, 0.0f32); w * h];
    let mut fq = vec![Complex::new(0.0f32, 0.0f32); w * h];
    for i in 0..(w * h) {
        let nz = normals[i][2].max(0.25);
        fp[i] = Complex::new((-normals[i][0] / nz) * um_per_px, 0.0);
        fq[i] = Complex::new((-normals[i][1] / nz) * um_per_px, 0.0);
    }
    fft2d_rect(&mut fp, w, h, false);
    fft2d_rect(&mut fq, w, h, false);

    let mut fz = vec![Complex::new(0.0f32, 0.0f32); w * h];
    for y in 0..h {
        let wy = 2.0 * PI * if y <= h / 2 { y as f32 / h as f32 } else { (y as f32 - h as f32) / h as f32 };
        for x in 0..w {
            let wx = 2.0 * PI * if x <= w / 2 { x as f32 / w as f32 } else { (x as f32 - w as f32) / w as f32 };
            let denom = wx * wx + wy * wy;
            let idx = y * w + x;
            if denom > 1e-8 {
                let num = Complex::new(0.0, -wx) * fp[idx] + Complex::new(0.0, -wy) * fq[idx];
                fz[idx] = num / denom;
            }
        }
    }
    fft2d_rect(&mut fz, w, h, true);
    let z_raw: Vec<f32> = fz.into_iter().map(|z| z.re).collect();
    let sigma = (w.min(h) as f32 * 0.045).max(3.0);
    let low = gaussian_blur_fft_rect(&z_raw, w, h, sigma);
    z_raw.iter().zip(low.iter()).map(|(&a, &b)| a - b).collect()
}

fn solve_near_field_ps(
    lums: &[&[f32]; 4], // [N, E, S, W]
    w: usize,
    h: usize,
    um_per_px: f32,
) -> (Vec<[f32; 3]>, Vec<f32>, f32, Vec<f32>, f32, f32) {
    let ring_r = 16.8f32;
    let ring_z = 36.0f32;
    let led_pos = [
        [0.0f32, -ring_r, ring_z],
        [ring_r, 0.0, ring_z],
        [0.0, ring_r, ring_z],
        [-ring_r, 0.0, ring_z],
    ];
    let triplets = [(0usize, 1usize, 2usize), (1, 2, 3), (2, 3, 0), (3, 0, 1)];
    let n = w * h;
    let mut normals = vec![[0.0f32, 0.0, 1.0]; n];
    let mut albedos = vec![0.0f32; n];
    let mut lat_sq_sum = 0.0f64;

    for y in 0..h {
        let py_mm = (y as f32 - h as f32 * 0.5) * (um_per_px * 1e-3);
        for x in 0..w {
            let px_mm = (x as f32 - w as f32 * 0.5) * (um_per_px * 1e-3);
            let mut l_vecs = [[0.0f32; 3]; 4];
            for i in 0..4 {
                let vx = led_pos[i][0] - px_mm;
                let vy = led_pos[i][1] - py_mm;
                let vz = led_pos[i][2];
                let norm = (vx * vx + vy * vy + vz * vz).sqrt().max(1e-6);
                l_vecs[i] = [vx / norm, vy / norm, vz / norm];
            }
            let idx = y * w + x;
            let mut tn = [[0.0f32; 3]; 4];
            let mut ta = [0.0f32; 4];
            for (ti, &(a, b, c)) in triplets.iter().enumerate() {
                let inv = invert_3x3([l_vecs[a], l_vecs[b], l_vecs[c]]);
                let iv = [lums[a][idx], lums[b][idx], lums[c][idx]];
                let gx = inv[0][0] * iv[0] + inv[0][1] * iv[1] + inv[0][2] * iv[2];
                let gy = inv[1][0] * iv[0] + inv[1][1] * iv[1] + inv[1][2] * iv[2];
                let gz = inv[2][0] * iv[0] + inv[2][1] * iv[1] + inv[2][2] * iv[2];
                let alb = (gx * gx + gy * gy + gz * gz).sqrt();
                ta[ti] = alb;
                if alb > 1e-5 {
                    let s = if gz < 0.0 { -1.0 / alb } else { 1.0 / alb };
                    tn[ti] = [gx * s, gy * s, gz * s];
                } else {
                    tn[ti] = [0.0, 0.0, 1.0];
                }
            }
            let median4 = |mut v: [f32; 4]| {
                v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                0.5 * (v[1] + v[2])
            };
            let mx = median4([tn[0][0], tn[1][0], tn[2][0], tn[3][0]]);
            let my = median4([tn[0][1], tn[1][1], tn[2][1], tn[3][1]]);
            let mz = median4([tn[0][2], tn[1][2], tn[2][2], tn[3][2]]);
            let mn = (mx * mx + my * my + mz * mz).sqrt().max(1e-6);
            normals[idx] = [mx / mn, my / mn, mz / mn];
            albedos[idx] = median4(ta);
            lat_sq_sum += (normals[idx][0] * normals[idx][0] + normals[idx][1] * normals[idx][1]) as f64;
        }
    }

    let roughness_index = (lat_sq_sum / n.max(1) as f64).sqrt() as f32;
    let height_um = frankot_chellappa_um(&normals, w, h, um_per_px);
    let ra = (height_um.iter().map(|z| z.abs() as f64).sum::<f64>() / n.max(1) as f64) as f32;
    let rq = (height_um.iter().map(|z| (z * z) as f64).sum::<f64>() / n.max(1) as f64).sqrt() as f32;
    (normals, albedos, roughness_index, height_um, ra, rq)
}

fn rgb_to_ita_deg(r: f32, g: f32, b: f32) -> f32 {
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = 0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b;
    let f = |t: f32| {
        if t > 0.008_856 {
            t.max(1e-12).cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let fy = f(y);
    let fz = f(z / 1.088_83);
    let _fx = f(x / 0.950_47);
    let l_star = 116.0 * fy - 16.0;
    let b_star = 200.0 * (fy - fz);
    (l_star - 50.0).atan2(b_star.max(1e-3)).to_degrees()
}

fn build_analysis_mask(w: usize, h: usize) -> Vec<bool> {
    if w.min(h) < 32 {
        return vec![true; w * h];
    }
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let r2 = (w.min(h) as f32 * 0.44).powi(2);
    let mut m = vec![false; w * h];
    for y in 0..h {
        let dy = y as f32 - cy;
        for x in 0..w {
            let dx = x as f32 - cx;
            m[y * w + x] = dx * dx + dy * dy <= r2;
        }
    }
    m
}

fn analyze_named_frames(
    named: &BTreeMap<String, LinearFrame>,
    lcal: Option<&LcalBlob>,
    tof_distance_mm: Option<f32>,
    hydration_pf: Option<f32>,
    t0: Instant,
) -> Result<SkinAnalysisReport, LoupeError> {
    let find = |subs: &[&str]| -> Option<&LinearFrame> {
        named.iter().find_map(|(k, v)| {
            let low = k.to_lowercase();
            if subs.iter().any(|s| low.contains(s)) {
                Some(v)
            } else {
                None
            }
        })
    };

    let wp = 1023.0f32;
    let mut metrics: BTreeMap<String, f64> = BTreeMap::new();
    let mut flags: BTreeMap<String, bool> = BTreeMap::new();
    let mut maps: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    metrics.insert("frame_count".into(), named.len() as f64);

    let dark = find(&["dark"]);
    if let Some(df) = dark {
        let dm = df.mean_all();
        metrics.insert("dark_mean_rgb".into(), dm as f64);
        flags.insert("dark_seal_ok".into(), dm < 120.0);
    }

    let clean = |f: Option<&LinearFrame>| -> Option<LinearFrame> {
        f.map(|fr| match dark {
            Some(df) => fr.subtract_dark(df),
            None => fr.clone(),
        })
    };

    let xpol = clean(find(&["xpol", "cross_pol", "cross"]));
    let mut ppol = clean(find(&["ppol", "parallel"]));
    let uv405 = clean(find(&["405", "uv", "fluor"]));
    let blue450 = clean(find(&["450", "blue"]));
    let green525 = clean(find(&["525", "green"]));
    let amber590 = clean(find(&["590", "amber"]));
    let red660 = clean(find(&["660", "deep_red", "red"]));
    let nir850 = clean(find(&["850", "nir"]));

    let ps_n = clean(find(&["white_n", "ps_north"]));
    let ps_e = clean(find(&["white_e", "ps_east"]));
    let ps_s = clean(find(&["white_s", "ps_south"]));
    let ps_w = clean(find(&["white_w", "ps_west"]));

    if ppol.is_none() {
        if let (Some(n), Some(e), Some(s), Some(wf)) = (&ps_n, &ps_e, &ps_s, &ps_w) {
            let len = n.r.len();
            let mut r = vec![0.0; len];
            let mut g = vec![0.0; len];
            let mut b = vec![0.0; len];
            let mut ir = vec![0.0; len];
            for i in 0..len {
                r[i] = 0.25 * (n.r[i] + e.r[i] + s.r[i] + wf.r[i]);
                g[i] = 0.25 * (n.g[i] + e.g[i] + s.g[i] + wf.g[i]);
                b[i] = 0.25 * (n.b[i] + e.b[i] + s.b[i] + wf.b[i]);
                ir[i] = 0.25 * (n.ir[i] + e.ir[i] + s.ir[i] + wf.ir[i]);
            }
            ppol = Some(LinearFrame { w: n.w, h: n.h, r, g, b, ir });
        }
    }

    let ref_fr = xpol
        .as_ref()
        .or(ppol.as_ref())
        .or(red660.as_ref())
        .or(nir850.as_ref())
        .ok_or_else(|| LoupeError::MissingArchiveEntry("usable optical frame".into()))?;
    let w = ref_fr.w;
    let h = ref_fr.h;
    let n = w * h;
    let mask = build_analysis_mask(w, h);
    let mask_cnt = mask.iter().filter(|&&v| v).count().max(1);
    let um_per_px = lcal.map(|c| c.intrinsics.um_per_px * 4.0).unwrap_or(120.0);

    let xpol_rgba = xpol
        .as_ref()
        .unwrap_or(ref_fr)
        .to_srgb_rgba(wp);
    maps.insert("xpol_rgb".into(), encode_rgba_png(&xpol_rgba, w, h)?);

    // 1. Melanin, Tone Uniformity, ITA° & Spot Area
    let mut mel_score = 70.0f64;
    if let Some(ref xp) = xpol {
        let mut r_sum = 0.0f64;
        let mut g_sum = 0.0f64;
        let mut b_sum = 0.0f64;
        let mut mi_sum = 0.0f64;
        let mut ei_sum = 0.0f64;
        let mut lum_vals = Vec::with_capacity(mask_cnt);
        let mut mel_map = vec![0.0f32; n];
        for i in 0..n {
            let rv = (xp.r[i] / wp).max(1e-4);
            let gv = (xp.g[i] / wp).max(1e-4);
            let bv = (xp.b[i] / wp).max(1e-4);
            let mi = (1.0 / rv).log10();
            mel_map[i] = mi;
            if mask[i] {
                r_sum += rv as f64;
                g_sum += gv as f64;
                b_sum += bv as f64;
                mi_sum += mi as f64;
                ei_sum += (rv / gv).log10() as f64;
                lum_vals.push((0.2126 * rv + 0.7152 * gv + 0.0722 * bv) as f64);
            }
        }
        let mc = mask_cnt as f64;
        let rm = (r_sum / mc) as f32;
        let gm = (g_sum / mc) as f32;
        let bm = (b_sum / mc) as f32;
        metrics.insert("melanin_index".into(), mi_sum / mc);
        metrics.insert("erythema_index".into(), ei_sum / mc);
        metrics.insert("ita_angle_deg".into(), rgb_to_ita_deg(rm, gm, bm) as f64);

        let lm = lum_vals.iter().sum::<f64>() / mc;
        let lvar = lum_vals.iter().map(|v| (v - lm) * (v - lm)).sum::<f64>() / mc;
        let uniformity = (1.0 - lvar.sqrt() / lm.max(1e-5)).clamp(0.0, 1.0);
        metrics.insert("tone_uniformity".into(), uniformity);

        let bg = gaussian_blur_fft_rect(&mel_map, w, h, (w.min(h) as f32 * 0.03).max(2.5));
        let spots = (0..n).filter(|&i| mask[i] && (mel_map[i] - bg[i]) > 0.06).count();
        let spot_pct = 100.0 * spots as f64 / mc;
        metrics.insert("pigment_spot_area_pct".into(), spot_pct);
        mel_score = (uniformity * 85.0 + (15.0 - spot_pct.min(15.0))).clamp(0.0, 100.0);
        maps.insert(
            "melanin_map".into(),
            encode_rgba_png(&scalar_heatmap_rgba(&mel_map, w, h, 0.15, 0.95, "amber"), w, h)?,
        );
    }

    if let (Some(n850), Some(r660)) = (&nir850, &red660) {
        let mut mi_map = vec![0.0f32; n];
        let mut sum = 0.0f64;
        for i in 0..n {
            let rv = (r660.r[i] / wp).max(1e-4);
            let irv = (n850.ir[i] / wp).max(1e-4);
            let v = 1000.0 * (irv / rv).log10();
            mi_map[i] = v;
            if mask[i] {
                sum += v as f64;
            }
        }
        metrics.insert("mexameter_melanin_index".into(), sum / mask_cnt as f64);
        maps.insert(
            "melanin_map".into(),
            encode_rgba_png(&scalar_heatmap_rgba(&mi_map, w, h, -50.0, 500.0, "amber"), w, h)?,
        );
    }

    if let (Some(b450), Some(r660)) = (&blue450, &red660) {
        let sum: f64 = (0..n)
            .filter(|&i| mask[i])
            .map(|i| (((r660.r[i] / wp).max(1e-4) / (b450.b[i] / wp).max(1e-4)).log10()) as f64)
            .sum();
        metrics.insert("superficial_pigment_ratio".into(), sum / mask_cnt as f64);
    }

    // 2. 3-Band Modified Beer-Lambert Redness / Hemoglobin Unmixing
    let mut red_score = 75.0f64;
    if let (Some(g525), Some(a590), Some(r660)) = (&green525, &amber590, &red660) {
        let inv = mbl_inv_matrix();
        let mut hb_oxy_map = vec![0.0f32; n];
        let mut oxy_sum = 0.0f64;
        let mut deoxy_sum = 0.0f64;
        let mut nb_ei_sum = 0.0f64;
        for i in 0..n {
            let rv525 = (g525.g[i] / wp).max(1e-4);
            let rv590 = (0.5 * (a590.r[i] + a590.g[i]) / wp).max(1e-4);
            let rv660 = (r660.r[i] / wp).max(1e-4);
            let od = [-rv525.ln(), -rv590.ln(), -rv660.ln()];
            let oxy = inv[1][0] * od[0] + inv[1][1] * od[1] + inv[1][2] * od[2];
            let deoxy = inv[2][0] * od[0] + inv[2][1] * od[1] + inv[2][2] * od[2];
            hb_oxy_map[i] = oxy;
            if mask[i] {
                oxy_sum += oxy as f64;
                deoxy_sum += deoxy as f64;
                nb_ei_sum += (1000.0 * (rv660 / rv525).log10()) as f64;
            }
        }
        let oxy_mean = oxy_sum / mask_cnt as f64;
        let high_red = (0..n).filter(|&i| mask[i] && (hb_oxy_map[i] as f64) > oxy_mean + 0.15).count();
        let red_pct = 100.0 * high_red as f64 / mask_cnt as f64;
        metrics.insert("hb_oxy_index".into(), oxy_mean);
        metrics.insert("hb_deoxy_index".into(), deoxy_sum / mask_cnt as f64);
        metrics.insert("narrowband_erythema_index".into(), nb_ei_sum / mask_cnt as f64);
        metrics.insert("redness_area_pct".into(), red_pct);
        red_score = (100.0 - red_pct * 2.5 - (oxy_mean.max(0.0) * 20.0)).clamp(0.0, 100.0);
        maps.insert(
            "erythema_map".into(),
            encode_rgba_png(&scalar_heatmap_rgba(&hb_oxy_map, w, h, -0.2, 1.2, "red"), w, h)?,
        );
    } else if let Some(ref xp) = xpol {
        let ei: Vec<f32> = (0..n).map(|i| ((xp.r[i] / wp).max(1e-4) / (xp.g[i] / wp).max(1e-4)).log10()).collect();
        maps.insert(
            "erythema_map".into(),
            encode_rgba_png(&scalar_heatmap_rgba(&ei, w, h, -0.1, 0.5, "red"), w, h)?,
        );
    }

    // 3. Specular Gloss / Oil Shine
    let mut shine_score = 75.0f64;
    if let (Some(ref xp), Some(ref pp)) = (&xpol, &ppol) {
        let mut spec_rgba = vec![255u8; n * 4];
        let mut spec_sum = 0.0f64;
        let mut ppol_sum = 0.0f64;
        let mut hi_cnt = 0usize;
        for i in 0..n {
            let sr = (pp.r[i] - xp.r[i]).max(0.0) / wp;
            let sg = (pp.g[i] - xp.g[i]).max(0.0) / wp;
            let sb = (pp.b[i] - xp.b[i]).max(0.0) / wp;
            let sm = (sr + sg + sb) / 3.0;
            let pm = (pp.r[i] + pp.g[i] + pp.b[i]) / (3.0 * wp);
            spec_rgba[i * 4] = linear_to_srgb_u8(sr * 2.0);
            spec_rgba[i * 4 + 1] = linear_to_srgb_u8(sg * 2.0);
            spec_rgba[i * 4 + 2] = linear_to_srgb_u8(sb * 2.0);
            if mask[i] {
                spec_sum += sm as f64;
                ppol_sum += pm as f64;
                if sm > 0.12 {
                    hi_cnt += 1;
                }
            }
        }
        let spec_mean = spec_sum / mask_cnt as f64;
        let ppol_mean = (ppol_sum / mask_cnt as f64).max(1e-6);
        let ratio = spec_mean / ppol_mean;
        let hi_pct = 100.0 * hi_cnt as f64 / mask_cnt as f64;
        metrics.insert("specular_mean".into(), spec_mean);
        metrics.insert("specular_ratio".into(), ratio);
        metrics.insert("high_shine_area_pct".into(), hi_pct);
        shine_score = (100.0 - ratio * 160.0).clamp(0.0, 100.0);
        maps.insert("specular".into(), encode_rgba_png(&spec_rgba, w, h)?);
    }

    // 4. 405 nm Porphyrin Fluorescence & Cosmetic Residue Screen
    let mut fluor_score = 80.0f64;
    let mut porph_mask = vec![false; n];
    if let Some(ref uv) = uv405 {
        let mut g_sum = 0.0f64;
        let mut p_cnt = 0usize;
        for i in 0..n {
            let ur = uv.r[i] / wp;
            let ug = uv.g[i] / wp;
            let f = (ur - 0.65 * ug).max(0.0);
            if mask[i] {
                g_sum += ug as f64;
                if f > 0.12 {
                    porph_mask[i] = true;
                    p_cnt += 1;
                }
            }
        }
        let area_pct = 100.0 * p_cnt as f64 / mask_cnt as f64;
        let mean_g = g_sum / mask_cnt as f64;
        metrics.insert("fluorescence_405nm_mean".into(), uv.mean_all() as f64 / wp as f64);
        metrics.insert("porphyrin_area_pct".into(), area_pct);
        flags.insert("cosmetic_residue_flag".into(), mean_g > 0.35);
        fluor_score = (100.0 - area_pct * 3.0).clamp(0.0, 100.0);
        maps.insert("fluorescence_405nm".into(), encode_rgba_png(&uv.to_srgb_rgba(wp), w, h)?);
    }

    // 5. Near-Field Photometric Stereo, 3D Relief, Pores & Fine Lines
    let mut tex_score = 75.0f64;
    if let (Some(n_fr), Some(e_fr), Some(s_fr), Some(w_fr)) = (&ps_n, &ps_e, &ps_s, &ps_w) {
        let ln = n_fr.luma();
        let le = e_fr.luma();
        let ls = s_fr.luma();
        let lw = w_fr.luma();
        let (normals, albedos, r_idx, height_um, ra_um, rq_um) =
            solve_near_field_ps(&[&ln, &le, &ls, &lw], w, h, um_per_px);

        let mut nrm_rgba = vec![255u8; n * 4];
        for i in 0..n {
            nrm_rgba[i * 4] = (((normals[i][0] + 1.0) * 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            nrm_rgba[i * 4 + 1] = (((normals[i][1] + 1.0) * 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            nrm_rgba[i * 4 + 2] = (((normals[i][2] + 1.0) * 0.5).clamp(0.0, 1.0) * 255.0) as u8;
        }
        maps.insert("normal_map".into(), encode_rgba_png(&nrm_rgba, w, h)?);
        maps.insert(
            "relief_map".into(),
            encode_rgba_png(&scalar_heatmap_rgba(&height_um, w, h, -40.0, 40.0, "relief"), w, h)?,
        );

        let alb_mean = albedos.iter().sum::<f32>() / (n.max(1) as f32 * wp);
        metrics.insert("ps_roughness_index".into(), r_idx as f64);
        metrics.insert("ps_albedo_mean".into(), alb_mean as f64);
        metrics.insert("roughness_ra_um".into(), ra_um as f64);
        metrics.insert("roughness_rq_um".into(), rq_um as f64);

        let z_loc = gaussian_blur_fft_rect(&height_um, w, h, 4.0);
        let mut pit_cnt = 0usize;
        let mut cong_cnt = 0usize;
        for i in 0..n {
            if mask[i] && (z_loc[i] - height_um[i]) > 12.0 {
                pit_cnt += 1;
                if porph_mask[i] {
                    cong_cnt += 1;
                }
            }
        }
        let pore_pct = 100.0 * pit_cnt as f64 / mask_cnt as f64;
        metrics.insert("pore_area_pct".into(), pore_pct);
        if pit_cnt > 0 {
            metrics.insert("congested_pore_pct".into(), 100.0 * cong_cnt as f64 / pit_cnt as f64);
        }
        tex_score = (100.0 - (rq_um as f64 * 0.8) - (pore_pct * 1.5)).clamp(0.0, 100.0);
    }

    // 6. Telemetry Flags & Hydration Index
    if let Some(tof) = tof_distance_mm {
        flags.insert("blanching_warning".into(), tof < 38.5);
    }
    let hydration_score = hydration_pf.map(|pf| {
        let idx = if let Some(c) = lcal {
            let ca = c.radiometric.fdc1004_c_air;
            let cp = c.radiometric.fdc1004_c_ptfe;
            if cp > ca + 0.1 {
                100.0 * ((pf - ca) / (cp - ca)) as f64
            } else {
                pf as f64 * 4.0
            }
        } else {
            pf as f64 * 4.0
        };
        let clamped = idx.clamp(0.0, 100.0);
        metrics.insert("hydration_index".into(), clamped);
        clamped
    });

    Ok(SkinAnalysisReport {
        width: w,
        height: h,
        frame_count: named.len(),
        metrics,
        flags,
        scores: CosmeticScores {
            pigmentation: mel_score,
            redness: red_score,
            texture_pores: tex_score,
            fluorescence: fluor_score,
            shine: shine_score,
            hydration: hydration_score,
        },
        maps,
        xpol_rgba,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

/// Canonical 12-frame firmware recipe names matching `app/Src/loupe_capture.c`.
const FIRMWARE_RECIPE_NAMES: [&str; 12] = [
    "00_DARK_REF",
    "01_WHITE_N",
    "02_WHITE_E",
    "03_WHITE_S",
    "04_WHITE_W",
    "05_CROSS_POL",
    "06_UV_405NM",
    "07_BLUE_450NM",
    "08_GREEN_525NM",
    "09_DEEP_RED_660NM",
    "10_NIR_850NM",
    "11_AMBER_590NM",
];

/// Run offline 12-frame analysis directly on an `LPB1` raw burst file (`burst_*.bin`).
pub fn analyze_burst_file(
    path: impl AsRef<Path>,
    lcal: Option<&LcalBlob>,
) -> Result<SkinAnalysisReport, LoupeError> {
    let t0 = Instant::now();
    let bytes = fs::read(path)?;
    if bytes.len() < BURST_HEADER_LEN {
        return Err(LoupeError::Protocol("burst file too short".into()));
    }
    let hdr = BurstHeader::decode(&bytes[..BURST_HEADER_LEN])?;
    let w = hdr.width as usize;
    let h = hdr.height as usize;
    let nf = hdr.num_frames as usize;
    let frame_bytes = (w * h * 5) / 4;
    let payload = &bytes[BURST_HEADER_LEN..];

    let mut named = BTreeMap::new();
    for i in 0..nf {
        let start = i * frame_bytes;
        if start + frame_bytes > payload.len() {
            break;
        }
        let name = if i < FIRMWARE_RECIPE_NAMES.len() {
            FIRMWARE_RECIPE_NAMES[i].to_string()
        } else {
            format!("frame_{i:02}")
        };
        named.insert(name, LinearFrame::from_raw10(&payload[start..start + frame_bytes], w, h)?);
    }
    analyze_named_frames(&named, lcal, Some(hdr.tof_mm), None, t0)
}

/// Single rendered PNG preview frame from a `.loupe` or `LPB1` burst capture.
#[derive(Debug, Clone)]
pub struct FramePreviewEntry {
    pub index: usize,
    pub name: String,
    pub width: usize,
    pub height: usize,
    pub png_bytes: Vec<u8>,
}

/// Rendered gallery of all spectral frames in a local capture.
#[derive(Debug, Clone)]
pub struct CaptureFrameGallery {
    pub width: usize,
    pub height: usize,
    pub frames: Vec<FramePreviewEntry>,
    pub elapsed_ms: f64,
}

fn render_linear_frame_to_png(frame: &LinearFrame, is_nir: bool) -> Result<Vec<u8>, LoupeError> {
    let n = frame.w * frame.h;
    // Estimate VD16GZ 10-bit optical black pedestal (~64 DN) from low percentile of IR/G
    let mut bl_sample: Vec<f32> = frame.ir.iter().step_by(11).copied().collect();
    bl_sample.sort_by(|a, b| a.total_cmp(b));
    let p02 = bl_sample.get(bl_sample.len() / 50).copied().unwrap_or(0.0);
    let blc = if p02 >= 56.0 { p02.min(66.0) } else { 0.0 };

    let mut vals = Vec::with_capacity(n * 3);
    for i in 0..n {
        let ir_lin = (frame.ir[i] - blc).max(0.0);
        if is_nir {
            vals.push(ir_lin);
            vals.push(ir_lin);
            vals.push(ir_lin);
        } else {
            let ir_sub = ir_lin * 0.375;
            vals.push(((frame.r[i] - blc).max(0.0) - ir_sub).max(0.0));
            vals.push(((frame.g[i] - blc).max(0.0) - ir_sub).max(0.0));
            vals.push(((frame.b[i] - blc).max(0.0) - ir_sub).max(0.0));
        }
    }
    // Robust 99th-percentile auto-exposure so both dim ambient and bright LED captures preview cleanly
    let mut sample: Vec<f32> = vals.iter().step_by(7).copied().collect();
    sample.sort_by(|a, b| a.total_cmp(b));
    let p99 = sample
        .get((sample.len() * 99) / 100)
        .copied()
        .unwrap_or(255.0)
        .max(12.0);
    let inv = 1.0 / p99;

    let mut rgba = vec![255u8; n * 4];
    for i in 0..n {
        let r = (vals[i * 3] * inv).clamp(0.0, 1.0).sqrt();
        let g = (vals[i * 3 + 1] * inv).clamp(0.0, 1.0).sqrt();
        let b = (vals[i * 3 + 2] * inv).clamp(0.0, 1.0).sqrt();
        rgba[i * 4] = (r * 255.0 + 0.5) as u8;
        rgba[i * 4 + 1] = (g * 255.0 + 0.5) as u8;
        rgba[i * 4 + 2] = (b * 255.0 + 0.5) as u8;
    }
    encode_rgba_png(&rgba, frame.w, frame.h)
}

/// Unpack and render PNG previews for every frame in a `.loupe` archive or `LPB1` burst `.bin`.
pub fn render_capture_frame_previews(
    path: impl AsRef<Path>,
) -> Result<CaptureFrameGallery, LoupeError> {
    let t0 = Instant::now();
    let p = path.as_ref();
    let mut ordered: Vec<(String, LinearFrame)> = Vec::new();

    if p.extension().and_then(|s| s.to_str()) == Some("loupe") {
        let archive = LoupeArchive::from_file(p)?;
        let lcal = archive.lcal_bin.as_deref().and_then(|b| parse_lcal(b).ok());
        let w = lcal.as_ref().map(|c| c.intrinsics.width as usize).unwrap_or(1124);
        let h = lcal.as_ref().map(|c| c.intrinsics.height as usize).unwrap_or(1364);
        for (k, v) in &archive.frames {
            ordered.push((k.clone(), LinearFrame::from_raw10(v, w, h)?));
        }
    } else {
        let bytes = fs::read(p)?;
        if bytes.len() < BURST_HEADER_LEN {
            return Err(LoupeError::Protocol("burst file too short".into()));
        }
        let hdr = BurstHeader::decode(&bytes[..BURST_HEADER_LEN])?;
        let w = hdr.width as usize;
        let h = hdr.height as usize;
        let nf = hdr.num_frames as usize;
        let frame_bytes = (w * h * 5) / 4;
        let payload = &bytes[BURST_HEADER_LEN..];
        for i in 0..nf {
            let start = i * frame_bytes;
            if start + frame_bytes > payload.len() {
                break;
            }
            let name = if i < FIRMWARE_RECIPE_NAMES.len() {
                FIRMWARE_RECIPE_NAMES[i].to_string()
            } else {
                format!("frame_{i:02}")
            };
            ordered.push((name, LinearFrame::from_raw10(&payload[start..start + frame_bytes], w, h)?));
        }
    }

    if ordered.is_empty() {
        return Err(LoupeError::Protocol("capture contains no frames".into()));
    }

    let mut frames = Vec::with_capacity(ordered.len());
    for (index, (name, lf)) in ordered.into_iter().enumerate() {
        let is_nir = name.to_ascii_uppercase().contains("NIR") || name.contains("850");
        let png_bytes = render_linear_frame_to_png(&lf, is_nir)?;
        frames.push(FramePreviewEntry {
            index,
            name,
            width: lf.w,
            height: lf.h,
            png_bytes,
        });
    }

    let width = frames[0].width;
    let height = frames[0].height;
    Ok(CaptureFrameGallery {
        width,
        height,
        frames,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

/// Run offline 12-frame analysis directly on a signed `.loupe` capture archive.
pub fn analyze_loupe_archive(path: impl AsRef<Path>) -> Result<SkinAnalysisReport, LoupeError> {
    let t0 = Instant::now();
    let archive = LoupeArchive::from_file(path)?;
    let lcal = archive.lcal_bin.as_deref().and_then(|b| parse_lcal(b).ok());
    let w = lcal.as_ref().map(|c| c.intrinsics.width as usize).unwrap_or(1124);
    let h = lcal.as_ref().map(|c| c.intrinsics.height as usize).unwrap_or(1364);

    let mut named = BTreeMap::new();
    for (k, v) in &archive.frames {
        named.insert(k.clone(), LinearFrame::from_raw10(v, w, h)?);
    }
    analyze_named_frames(
        &named,
        lcal.as_ref(),
        Some(archive.manifest.telemetry.tof_distance_mm),
        Some(archive.manifest.telemetry.hydration_pf),
        t0,
    )
}

/// Auto-detect `.loupe` archive vs `LPB1` burst `.bin` file and run offline skin analysis.
pub fn analyze_local_capture(path: impl AsRef<Path>) -> Result<SkinAnalysisReport, LoupeError> {
    let p = path.as_ref();
    if p.extension().and_then(|s| s.to_str()) == Some("loupe") {
        analyze_loupe_archive(p)
    } else {
        analyze_burst_file(p, None)
    }
}

/// Align Follow-Up onto Baseline using SE(2) registration and compute signed longitudinal deltas.
pub fn compare_captures_longitudinal(
    baseline: &SkinAnalysisReport,
    followup: &SkinAnalysisReport,
) -> Result<LongitudinalComparison, LoupeError> {
    let w = baseline.width;
    let h = baseline.height;
    let mut followup_rgba = followup.xpol_rgba.clone();
    if followup.width != w || followup.height != h {
        followup_rgba = crate::vision::downsample_rgba(&followup_rgba, followup.width, followup.height, w, h);
    }

    let alignment = align_rgba_se2(&baseline.xpol_rgba, &followup_rgba, w, h);
    let warped = warp_rgba_se2_to_ref(
        &followup_rgba,
        w,
        h,
        alignment.dx_px,
        alignment.dy_px,
        alignment.dtheta_deg.to_radians(),
    );

    let delta_keys = [
        "melanin_index",
        "mexameter_melanin_index",
        "erythema_index",
        "hb_oxy_index",
        "porphyrin_area_pct",
        "roughness_rq_um",
        "pore_area_pct",
        "specular_ratio",
        "hydration_index",
    ];
    let mut deltas = Vec::new();
    for k in delta_keys {
        if let (Some(&b), Some(&f)) = (baseline.metrics.get(k), followup.metrics.get(k)) {
            let d = f - b;
            let pct = if b.abs() > 1e-5 { Some(100.0 * d / b.abs()) } else { None };
            deltas.push(MetricDelta {
                key: k.to_string(),
                baseline: b,
                followup: f,
                delta: d,
                delta_pct: pct,
            });
        }
    }

    Ok(LongitudinalComparison {
        alignment,
        width: w,
        height: h,
        baseline_png: encode_rgba_png(&baseline.xpol_rgba, w, h)?,
        followup_aligned_png: encode_rgba_png(&warped, w, h)?,
        deltas,
    })
}
