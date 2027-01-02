//! Pure-Rust Strategy B 4x4 `VD16GZ` RGB-IR CFA demosaic pipeline.
//!
//! Decodes Strategy B raw-CFA grayscale-Y JPEGs (`PKT_FLAG_RAW_CFA`, `1120x1360`,
//! encoded by STM32N657 VENC with flat `0x80` Cb/Cr and `y_offset = 2` center crop)
//! into full-resolution RGB8/RGBA8 images or 4x4 binned previews.
//!
//! ## Sensor CFA Layout (`VD16GZ`, DS14163 Fig. 22, verified live on STM32N6570-DK)
//! Full sensor (`1120x1364`, `CfaOrigin::VD16GZ_FULL_SENSOR`, `x_offset=0, y_offset=0`):
//! - `sy % 4 == 0`: `G,  IR, G,  IR`
//! - `sy % 4 == 1`: `B,  G,  R,  G`
//! - `sy % 4 == 2`: `G,  IR, G,  IR`
//! - `sy % 4 == 3`: `R,  G,  B,  G`
//!
//! VENC Strategy B preview (`1120x1360`, `CfaOrigin::VD16GZ_VENC_PREVIEW`, `x_offset=0, y_offset=2`):
//! - `y % 4 == 0` (`sy=2`): `G,  IR, G,  IR`
//! - `y % 4 == 1` (`sy=3`): `R,  G,  B,  G`  (R/B swapped vs `y_offset = 0`!)
//! - `y % 4 == 2` (`sy=0`): `G,  IR, G,  IR`
//! - `y % 4 == 3` (`sy=1`): `B,  G,  R,  G`

use jpeg_decoder::{Decoder, PixelFormat};
use serde::{Deserialize, Serialize};

use crate::device::PreviewFrame;
use crate::error::LoupeError;

/// Default IR subtraction factor (`3 / 8 = 0.375`), matching firmware `loupe_jpeg.c`.
pub const DEFAULT_IR_SUBTRACT_WEIGHT: f32 = 0.375;

/// Color Filter Array channel at a given sensor pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CfaChannel {
    R,
    G,
    B,
    Ir,
}

/// Top-left sensor offset of a cropped mosaic buffer relative to the full `VD16GZ` array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CfaOrigin {
    pub x_offset: usize,
    pub y_offset: usize,
}

impl CfaOrigin {
    /// Full uncropped `VD16GZ` sensor readout (`1120x1364`).
    pub const VD16GZ_FULL_SENSOR: Self = Self {
        x_offset: 0,
        y_offset: 0,
    };

    /// Center-cropped `VENC` Strategy B preview (`1120x1360`, skips 2 top rows).
    pub const VD16GZ_VENC_PREVIEW: Self = Self {
        x_offset: 0,
        y_offset: 2,
    };

    /// Returns the native `VD16GZ` CFA channel at image coordinate `(x, y)`.
    #[inline]
    pub const fn channel_at(&self, x: usize, y: usize) -> CfaChannel {
        let sy = y.wrapping_add(self.y_offset) & 3;
        let sx = x.wrapping_add(self.x_offset) & 3;
        match ((sy & 1) == 0, (sx & 1) == 0) {
            (true, true) => CfaChannel::G,
            (true, false) => CfaChannel::Ir,
            (false, false) => CfaChannel::G,
            (false, true) => {
                if (sy ^ sx) == 3 {
                    CfaChannel::R
                } else {
                    CfaChannel::B
                }
            }
        }
    }
}

impl Default for CfaOrigin {
    fn default() -> Self {
        Self::VD16GZ_VENC_PREVIEW
    }
}

/// Output tone-mapping curve applied after IR subtraction and RGB gains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GammaMode {
    /// Integer square-root (`floor(sqrt(i * 255))`), matching firmware `loupe_jpeg.c`.
    Sqrt,
    /// Standard IEC 61966-2-1 sRGB transfer curve.
    Srgb,
    /// Identity curve (no gamma applied).
    Linear,
}

impl Default for GammaMode {
    fn default() -> Self {
        Self::Sqrt
    }
}

/// Interleaved output pixel format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelLayout {
    Rgb8,
    Rgba8,
}

impl PixelLayout {
    #[inline]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb8 => 3,
            Self::Rgba8 => 4,
        }
    }
}

impl Default for PixelLayout {
    fn default() -> Self {
        Self::Rgb8
    }
}

/// Configuration for Strategy B RGB-IR demosaic, IR subtraction, gain, and gamma.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DemosaicConfig {
    pub origin: CfaOrigin,
    /// Fraction of reconstructed IR subtracted from R, G, and B (default `0.375` = `3/8`).
    pub ir_subtract_weight: f32,
    pub gamma: GammaMode,
    /// Optional per-channel linear white-balance gains `[R, G, B]` before IR subtraction.
    pub rgb_gain: [f32; 3],
    pub output_layout: PixelLayout,
}

impl DemosaicConfig {
    /// Default config for `1120x1360` Strategy B `VENC` preview frames (`y_offset = 2`).
    pub fn strategy_b_preview() -> Self {
        Self {
            origin: CfaOrigin::VD16GZ_VENC_PREVIEW,
            ir_subtract_weight: DEFAULT_IR_SUBTRACT_WEIGHT,
            gamma: GammaMode::Sqrt,
            rgb_gain: [1.0, 1.0, 1.0],
            output_layout: PixelLayout::Rgb8,
        }
    }

    /// Default config for full-sensor `1120x1364` RAW8 frames (`y_offset = 0`).
    pub fn full_sensor_raw8() -> Self {
        Self {
            origin: CfaOrigin::VD16GZ_FULL_SENSOR,
            ir_subtract_weight: DEFAULT_IR_SUBTRACT_WEIGHT,
            gamma: GammaMode::Sqrt,
            rgb_gain: [1.0, 1.0, 1.0],
            output_layout: PixelLayout::Rgb8,
        }
    }
}

impl Default for DemosaicConfig {
    fn default() -> Self {
        Self::strategy_b_preview()
    }
}

/// Decoded / demosaiced preview image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemosaicedImage {
    pub width: usize,
    pub height: usize,
    pub layout: PixelLayout,
    pub is_raw_cfa: bool,
    pub data: Vec<u8>,
}

/// Reusable demosaic state with precomputed branchless 512-byte clamped gamma LUT.
#[derive(Debug, Clone)]
pub struct DemosaicContext {
    config: DemosaicConfig,
    /// `[0..256]` are zero; `[256..512]` hold `gamma(0..=255)`.
    gamma_clamped: [u8; 512],
    /// IR subtraction factor in Q8 fixed point (`0..=256`, default `96` = `3/8`).
    ir_scale_q8: u32,
    /// Per-channel `[R, G, B]` gains in Q8 fixed point (`256` = `1.0`).
    gain_q8: [u32; 3],
}

impl DemosaicContext {
    pub fn new(config: DemosaicConfig) -> Self {
        let mut gamma_clamped = [0u8; 512];
        for i in 0..256usize {
            gamma_clamped[256 + i] = match config.gamma {
                GammaMode::Sqrt => isqrt_u32((i as u32) * 255),
                GammaMode::Srgb => srgb_encode_u8(i as u32),
                GammaMode::Linear => i as u8,
            };
        }

        let ir_w = if config.ir_subtract_weight.is_finite() {
            config.ir_subtract_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ir_scale_q8 = (ir_w * 256.0).round().clamp(0.0, 256.0) as u32;

        let gain_q8 = config.rgb_gain.map(|g| {
            let clamped = if g.is_finite() {
                g.clamp(0.0, 16.0)
            } else {
                1.0
            };
            (clamped * 256.0).round().clamp(0.0, 4096.0) as u32
        });

        Self {
            config,
            gamma_clamped,
            ir_scale_q8,
            gain_q8,
        }
    }

    pub fn config(&self) -> &DemosaicConfig {
        &self.config
    }

    /// Demosaic an 8-bit grayscale mosaic (`width * height`) into `out`, reusing its allocation.
    pub fn demosaic_luma_into(
        &self,
        luma: &[u8],
        width: usize,
        height: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), LoupeError> {
        validate_mosaic(luma, width, height)?;

        let bpp = self.config.output_layout.bytes_per_pixel();
        let out_len = width
            .checked_mul(height)
            .and_then(|px| px.checked_mul(bpp))
            .ok_or_else(|| LoupeError::ImageDecode("output buffer size overflow".into()))?;
        out.clear();
        out.resize(out_len, 0);

        let x_off = self.config.origin.x_offset & 3;
        let y_off = self.config.origin.y_offset & 3;
        let is_unit_gain = self.gain_q8 == [256, 256, 256];
        let ir_scale = self.ir_scale_q8;
        let glut = &self.gamma_clamped;

        for y in 0..height {
            let sy = (y + y_off) & 3;
            let row_out = &mut out[y * width * bpp..(y + 1) * width * bpp];
            let interior_y = y >= 2 && y + 2 < height;

            if interior_y && width > 4 {
                // Left border (x = 0, 1)
                for x in 0..2 {
                    let [r, g, b, ir] = demosaic_pixel_border(luma, width, height, x, y, x_off, y_off);
                    write_pixel(
                        &mut row_out[x * bpp..(x + 1) * bpp],
                        r,
                        g,
                        b,
                        ir,
                        ir_scale,
                        self.gain_q8,
                        is_unit_gain,
                        glut,
                        self.config.output_layout,
                    );
                }

                // Fast interior loop: zero bounds checks or coordinate wrapping
                let base = y * width;
                for x in 2..(width - 2) {
                    let idx = base + x;
                    let sx = (x + x_off) & 3;
                    let [r, g, b, ir] = demosaic_pixel_at(sy, sx, |dx, dy| {
                        let off = (idx as isize) + dy * (width as isize) + dx;
                        luma[off as usize] as u32
                    });
                    write_pixel(
                        &mut row_out[x * bpp..(x + 1) * bpp],
                        r,
                        g,
                        b,
                        ir,
                        ir_scale,
                        self.gain_q8,
                        is_unit_gain,
                        glut,
                        self.config.output_layout,
                    );
                }

                // Right border (x = width - 2, width - 1)
                for x in (width - 2)..width {
                    let [r, g, b, ir] = demosaic_pixel_border(luma, width, height, x, y, x_off, y_off);
                    write_pixel(
                        &mut row_out[x * bpp..(x + 1) * bpp],
                        r,
                        g,
                        b,
                        ir,
                        ir_scale,
                        self.gain_q8,
                        is_unit_gain,
                        glut,
                        self.config.output_layout,
                    );
                }
            } else {
                for x in 0..width {
                    let [r, g, b, ir] = demosaic_pixel_border(luma, width, height, x, y, x_off, y_off);
                    write_pixel(
                        &mut row_out[x * bpp..(x + 1) * bpp],
                        r,
                        g,
                        b,
                        ir,
                        ir_scale,
                        self.gain_q8,
                        is_unit_gain,
                        glut,
                        self.config.output_layout,
                    );
                }
            }
        }

        Ok(())
    }

    /// Demosaic an 8-bit grayscale mosaic into a newly allocated [`DemosaicedImage`].
    pub fn demosaic_luma(
        &self,
        luma: &[u8],
        width: usize,
        height: usize,
    ) -> Result<DemosaicedImage, LoupeError> {
        let mut data = Vec::new();
        self.demosaic_luma_into(luma, width, height, &mut data)?;
        Ok(DemosaicedImage {
            width,
            height,
            layout: self.config.output_layout,
            is_raw_cfa: true,
            data,
        })
    }

    /// Fast 4x4 superpixel binning (cell-aligned to sensor `(0, 0)` so R/B are never swapped).
    ///
    /// Returns `(out_width, out_height)` written into `out`.
    pub fn demosaic_luma_binned_into(
        &self,
        luma: &[u8],
        width: usize,
        height: usize,
        out: &mut Vec<u8>,
    ) -> Result<(usize, usize), LoupeError> {
        validate_mosaic(luma, width, height)?;

        let start_y = (4 - (self.config.origin.y_offset & 3)) & 3;
        let start_x = (4 - (self.config.origin.x_offset & 3)) & 3;
        let out_w = width.saturating_sub(start_x) / 4;
        let out_h = height.saturating_sub(start_y) / 4;
        if out_w == 0 || out_h == 0 {
            return Err(LoupeError::ImageDecode(format!(
                "frame {width}x{height} too small for cell-aligned 4x4 binning (start={start_x},{start_y})"
            )));
        }

        let bpp = self.config.output_layout.bytes_per_pixel();
        out.clear();
        out.resize(out_w * out_h * bpp, 0);

        let is_unit_gain = self.gain_q8 == [256, 256, 256];
        let ir_scale = self.ir_scale_q8;
        let glut = &self.gamma_clamped;

        for by in 0..out_h {
            let sy = start_y + by * 4;
            let r0 = &luma[sy * width..(sy + 1) * width];
            let r1 = &luma[(sy + 1) * width..(sy + 2) * width];
            let r2 = &luma[(sy + 2) * width..(sy + 3) * width];
            let r3 = &luma[(sy + 3) * width..(sy + 4) * width];
            let row_out = &mut out[by * out_w * bpp..(by + 1) * out_w * bpp];

            for bx in 0..out_w {
                let sx = start_x + bx * 4;
                // Aligned to sensor (0, 0):
                //   r0: G,  IR, G,  IR
                //   r1: B,  G,  R,  G
                //   r2: G,  IR, G,  IR
                //   r3: R,  G,  B,  G
                let g = (r0[sx] as u32
                    + r0[sx + 2] as u32
                    + r1[sx + 1] as u32
                    + r1[sx + 3] as u32
                    + r2[sx] as u32
                    + r2[sx + 2] as u32
                    + r3[sx + 1] as u32
                    + r3[sx + 3] as u32)
                    >> 3;
                let ir = (r0[sx + 1] as u32
                    + r0[sx + 3] as u32
                    + r2[sx + 1] as u32
                    + r2[sx + 3] as u32)
                    >> 2;
                let r = (r1[sx + 2] as u32 + r3[sx] as u32) >> 1;
                let b = (r1[sx] as u32 + r3[sx + 2] as u32) >> 1;

                write_pixel(
                    &mut row_out[bx * bpp..(bx + 1) * bpp],
                    r,
                    g,
                    b,
                    ir,
                    ir_scale,
                    self.gain_q8,
                    is_unit_gain,
                    glut,
                    self.config.output_layout,
                );
            }
        }

        Ok((out_w, out_h))
    }

    /// Decode a preview JPEG; when `is_raw_cfa` is `true`, extract the luma plane
    /// and run the Strategy B 4x4 `VD16GZ` RGB-IR demosaic.
    pub fn decode_preview_jpeg(
        &self,
        jpeg: &[u8],
        is_raw_cfa: bool,
    ) -> Result<DemosaicedImage, LoupeError> {
        let mut decoder = Decoder::new(jpeg);
        let pixels = decoder
            .decode()
            .map_err(|e| LoupeError::ImageDecode(format!("JPEG decode failed: {e}")))?;
        let info = decoder
            .info()
            .ok_or_else(|| LoupeError::ImageDecode("JPEG decoder returned no image info".into()))?;

        let width = info.width as usize;
        let height = info.height as usize;

        if is_raw_cfa {
            let luma: Vec<u8> = match info.pixel_format {
                PixelFormat::L8 => pixels,
                // VENC Strategy B encodes flat 0x80 chroma, so R == G == B == Y.
                PixelFormat::RGB24 => pixels.chunks_exact(3).map(|px| px[0]).collect(),
                other => {
                    return Err(LoupeError::ImageDecode(format!(
                        "unsupported raw-CFA JPEG pixel format: {other:?}"
                    )));
                }
            };
            self.demosaic_luma(&luma, width, height)
        } else {
            let data = match (info.pixel_format, self.config.output_layout) {
                (PixelFormat::RGB24, PixelLayout::Rgb8) => pixels,
                (PixelFormat::RGB24, PixelLayout::Rgba8) => {
                    let mut out = Vec::with_capacity(width * height * 4);
                    for px in pixels.chunks_exact(3) {
                        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                    out
                }
                (PixelFormat::L8, PixelLayout::Rgb8) => {
                    let mut out = Vec::with_capacity(width * height * 3);
                    for &y in &pixels {
                        out.extend_from_slice(&[y, y, y]);
                    }
                    out
                }
                (PixelFormat::L8, PixelLayout::Rgba8) => {
                    let mut out = Vec::with_capacity(width * height * 4);
                    for &y in &pixels {
                        out.extend_from_slice(&[y, y, y, 255]);
                    }
                    out
                }
                (other, _) => {
                    return Err(LoupeError::ImageDecode(format!(
                        "unsupported preview JPEG pixel format: {other:?}"
                    )));
                }
            };
            Ok(DemosaicedImage {
                width,
                height,
                layout: self.config.output_layout,
                is_raw_cfa: false,
                data,
            })
        }
    }

    /// Decode a [`PreviewFrame`], automatically checking `frame.is_raw8_uncompressed()`
    /// and `frame.is_raw_cfa()`.
    pub fn decode_preview_frame(&self, frame: &PreviewFrame) -> Result<DemosaicedImage, LoupeError> {
        if frame.is_raw8_lossless() {
            let (w, h, raw) = decode_lossless_raw8(&frame.jpeg)?;
            return self.demosaic_luma(&raw, w, h);
        }
        if frame.is_raw8_uncompressed() {
            return self.demosaic_luma(&frame.jpeg, 1120, 1360);
        }
        self.decode_preview_jpeg(&frame.jpeg, frame.is_raw_cfa())
    }
}

/// Bit-exact decoder for Cortex-M55 Helium MVE lossless-compressed RAW8 CFA frames
/// (`LOUPE_PKT_FLAG_RAW8_LOSSLESS`: stride-4 same-channel delta + adaptive 2/3/4/8-bit blocks).
pub fn decode_lossless_raw8(payload: &[u8]) -> Result<(usize, usize, Vec<u8>), LoupeError> {
    if payload.len() < 4 {
        return Err(LoupeError::ImageDecode(
            "lossless RAW8 payload too short for 4-byte header".into(),
        ));
    }
    let width = u16::from_le_bytes([payload[0], payload[1]]) as usize;
    let height = u16::from_le_bytes([payload[2], payload[3]]) as usize;
    if width == 0 || (width & 15) != 0 || height == 0 || width > 4096 || height > 4096 {
        return Err(LoupeError::ImageDecode(format!(
            "invalid lossless RAW8 dimensions: {width}x{height}"
        )));
    }

    let blocks_per_row = width >> 4;
    let tag_bytes = (blocks_per_row + 3) >> 2;
    let mut out = vec![0u8; width * height];
    let mut pos = 4usize;

    #[inline(always)]
    fn unzigzag(z: u8) -> u8 {
        (z >> 1) ^ (0u8.wrapping_sub(z & 1))
    }

    let mut zz = [0u8; 16];
    for y in 0..height {
        if pos + tag_bytes > payload.len() {
            return Err(LoupeError::ImageDecode(format!(
                "lossless RAW8 truncated at row {y} tags"
            )));
        }
        let tags = &payload[pos..pos + tag_bytes];
        pos += tag_bytes;
        let row_off = y * width;

        for b in 0..blocks_per_row {
            let tag = (tags[b >> 2] >> ((b & 3) * 2)) & 0x03;
            match tag {
                0 => {
                    if pos + 4 > payload.len() {
                        return Err(LoupeError::ImageDecode("lossless RAW8 truncated (2b)".into()));
                    }
                    let src = &payload[pos..pos + 4];
                    pos += 4;
                    for j in 0..4 {
                        let v = src[j];
                        zz[j * 4] = v & 0x03;
                        zz[j * 4 + 1] = (v >> 2) & 0x03;
                        zz[j * 4 + 2] = (v >> 4) & 0x03;
                        zz[j * 4 + 3] = (v >> 6) & 0x03;
                    }
                }
                1 => {
                    if pos + 6 > payload.len() {
                        return Err(LoupeError::ImageDecode("lossless RAW8 truncated (3b)".into()));
                    }
                    let w0 = (payload[pos] as u32)
                        | ((payload[pos + 1] as u32) << 8)
                        | ((payload[pos + 2] as u32) << 16);
                    let w1 = (payload[pos + 3] as u32)
                        | ((payload[pos + 4] as u32) << 8)
                        | ((payload[pos + 5] as u32) << 16);
                    pos += 6;
                    for j in 0..8 {
                        zz[j] = ((w0 >> (j * 3)) & 0x07) as u8;
                        zz[8 + j] = ((w1 >> (j * 3)) & 0x07) as u8;
                    }
                }
                2 => {
                    if pos + 8 > payload.len() {
                        return Err(LoupeError::ImageDecode("lossless RAW8 truncated (4b)".into()));
                    }
                    let src = &payload[pos..pos + 8];
                    pos += 8;
                    for j in 0..8 {
                        let v = src[j];
                        zz[j * 2] = v & 0x0F;
                        zz[j * 2 + 1] = v >> 4;
                    }
                }
                _ => {
                    if pos + 16 > payload.len() {
                        return Err(LoupeError::ImageDecode("lossless RAW8 truncated (8b)".into()));
                    }
                    zz.copy_from_slice(&payload[pos..pos + 16]);
                    pos += 16;
                }
            }

            let bx = b << 4;
            let has_up4 = y >= 4;
            let up4_row = if has_up4 { (y - 4) * width } else { 0 };
            if b == 0 {
                for i in 0..4 {
                    let pred = if has_up4 { out[up4_row + i] } else { 128u8 };
                    out[row_off + i] = pred.wrapping_add(unzigzag(zz[i]));
                }
                for i in 4..16 {
                    let left = out[row_off + i - 4];
                    let pred = if has_up4 {
                        ((left as u16 + out[up4_row + i] as u16) >> 1) as u8
                    } else {
                        left
                    };
                    out[row_off + i] = pred.wrapping_add(unzigzag(zz[i]));
                }
            } else {
                let dst = row_off + bx;
                if has_up4 {
                    let up = up4_row + bx;
                    for i in 0..16 {
                        let pred = ((out[dst + i - 4] as u16 + out[up + i] as u16) >> 1) as u8;
                        out[dst + i] = pred.wrapping_add(unzigzag(zz[i]));
                    }
                } else {
                    for i in 0..16 {
                        let pred = out[dst + i - 4];
                        out[dst + i] = pred.wrapping_add(unzigzag(zz[i]));
                    }
                }
            }
        }
    }

    Ok((width, height, out))
}

/// Demosaic a raw-CFA grayscale plane directly into linear interleaved `[R, G, B, IR]`
/// (4 bytes per pixel) without IR subtraction, gains, or gamma.
pub fn demosaic_raw_cfa_to_rgbir(
    luma: &[u8],
    width: usize,
    height: usize,
    origin: CfaOrigin,
) -> Result<Vec<u8>, LoupeError> {
    validate_mosaic(luma, width, height)?;

    let out_len = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| LoupeError::ImageDecode("output buffer size overflow".into()))?;
    let mut out = vec![0u8; out_len];

    let x_off = origin.x_offset & 3;
    let y_off = origin.y_offset & 3;

    for y in 0..height {
        let sy = (y + y_off) & 3;
        let row_out = &mut out[y * width * 4..(y + 1) * width * 4];
        let interior_y = y >= 2 && y + 2 < height;

        if interior_y && width > 4 {
            for x in 0..2 {
                let [r, g, b, ir] = demosaic_pixel_border(luma, width, height, x, y, x_off, y_off);
                let o = &mut row_out[x * 4..(x + 1) * 4];
                o[0] = r as u8;
                o[1] = g as u8;
                o[2] = b as u8;
                o[3] = ir as u8;
            }
            let base = y * width;
            for x in 2..(width - 2) {
                let idx = base + x;
                let sx = (x + x_off) & 3;
                let [r, g, b, ir] = demosaic_pixel_at(sy, sx, |dx, dy| {
                    let off = (idx as isize) + dy * (width as isize) + dx;
                    luma[off as usize] as u32
                });
                let o = &mut row_out[x * 4..(x + 1) * 4];
                o[0] = r as u8;
                o[1] = g as u8;
                o[2] = b as u8;
                o[3] = ir as u8;
            }
            for x in (width - 2)..width {
                let [r, g, b, ir] = demosaic_pixel_border(luma, width, height, x, y, x_off, y_off);
                let o = &mut row_out[x * 4..(x + 1) * 4];
                o[0] = r as u8;
                o[1] = g as u8;
                o[2] = b as u8;
                o[3] = ir as u8;
            }
        } else {
            for x in 0..width {
                let [r, g, b, ir] = demosaic_pixel_border(luma, width, height, x, y, x_off, y_off);
                let o = &mut row_out[x * 4..(x + 1) * 4];
                o[0] = r as u8;
                o[1] = g as u8;
                o[2] = b as u8;
                o[3] = ir as u8;
            }
        }
    }

    Ok(out)
}

/// Convenience helper: demosaic a raw-CFA grayscale plane to `RGB8`.
pub fn demosaic_raw_cfa_to_rgb(
    luma: &[u8],
    width: usize,
    height: usize,
    config: DemosaicConfig,
) -> Result<Vec<u8>, LoupeError> {
    let mut cfg = config;
    cfg.output_layout = PixelLayout::Rgb8;
    Ok(DemosaicContext::new(cfg)
        .demosaic_luma(luma, width, height)?
        .data)
}

/// Convenience helper: demosaic a raw-CFA grayscale plane to `RGBA8` (alpha = 255).
pub fn demosaic_raw_cfa_to_rgba(
    luma: &[u8],
    width: usize,
    height: usize,
    config: DemosaicConfig,
) -> Result<Vec<u8>, LoupeError> {
    let mut cfg = config;
    cfg.output_layout = PixelLayout::Rgba8;
    Ok(DemosaicContext::new(cfg)
        .demosaic_luma(luma, width, height)?
        .data)
}

/// Convenience helper: cell-aligned 4x4 binned demosaic of a raw-CFA grayscale plane.
pub fn demosaic_raw_cfa_binned(
    luma: &[u8],
    width: usize,
    height: usize,
    config: DemosaicConfig,
) -> Result<DemosaicedImage, LoupeError> {
    let ctx = DemosaicContext::new(config);
    let mut data = Vec::new();
    let (out_w, out_h) = ctx.demosaic_luma_binned_into(luma, width, height, &mut data)?;
    Ok(DemosaicedImage {
        width: out_w,
        height: out_h,
        layout: config.output_layout,
        is_raw_cfa: true,
        data,
    })
}

/// Convenience helper: decode a preview JPEG with the supplied [`DemosaicConfig`].
pub fn decode_preview_jpeg(
    jpeg: &[u8],
    is_raw_cfa: bool,
    config: DemosaicConfig,
) -> Result<DemosaicedImage, LoupeError> {
    DemosaicContext::new(config).decode_preview_jpeg(jpeg, is_raw_cfa)
}

/// Convenience helper: decode a [`PreviewFrame`] with the supplied [`DemosaicConfig`].
pub fn decode_preview_frame(
    frame: &PreviewFrame,
    config: DemosaicConfig,
) -> Result<DemosaicedImage, LoupeError> {
    DemosaicContext::new(config).decode_preview_frame(frame)
}

fn validate_mosaic(luma: &[u8], width: usize, height: usize) -> Result<(), LoupeError> {
    if width < 4 || height < 4 {
        return Err(LoupeError::ImageDecode(format!(
            "raw-CFA mosaic must be at least 4x4, got {width}x{height}"
        )));
    }
    let expected = width
        .checked_mul(height)
        .ok_or_else(|| LoupeError::ImageDecode("mosaic dimensions overflow".into()))?;
    if luma.len() != expected {
        return Err(LoupeError::ImageDecode(format!(
            "raw-CFA luma length mismatch: expected {expected} bytes for {width}x{height}, got {}",
            luma.len()
        )));
    }
    Ok(())
}

/// Phase-preserving border coordinate reflection (shifts out-of-range coords by ±4
/// so the sampled pixel keeps the exact same `VD16GZ` 4x4 CFA channel).
#[inline]
fn mirror_cfa_coord(coord: isize, len: usize) -> usize {
    if coord < 0 {
        ((coord + 4) as usize).min(len - 1)
    } else if coord >= len as isize {
        coord.saturating_sub(4).max(0) as usize
    } else {
        coord as usize
    }
}

#[inline]
fn demosaic_pixel_border(
    luma: &[u8],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    x_off: usize,
    y_off: usize,
) -> [u32; 4] {
    let sy = (y + y_off) & 3;
    let sx = (x + x_off) & 3;
    demosaic_pixel_at(sy, sx, |dx, dy| {
        let nx = mirror_cfa_coord(x as isize + dx, width);
        let ny = mirror_cfa_coord(y as isize + dy, height);
        luma[ny * width + nx] as u32
    })
}

/// 5-case zero-shift integer bilinear `VD16GZ` 4x4 RGB-IR demosaic.
/// Every reconstructed kernel has exact centroid `(0, 0)` and zero error on linear 2D gradients.
#[inline(always)]
fn demosaic_pixel_at<F>(sy: usize, sx: usize, sample: F) -> [u32; 4]
where
    F: Fn(isize, isize) -> u32,
{
    let c = sample(0, 0);
    let sy_even = (sy & 1) == 0;
    let sx_even = (sx & 1) == 0;

    match (sy_even, sx_even) {
        // Case A: sy even, sx even -> G native
        (true, true) => {
            let g = c;
            let ir = (sample(-1, 0) + sample(1, 0) + 1) >> 1;
            let r_up = (2 * sample(0, -1) + sample(-2, 1) + sample(2, 1) + 2) >> 2;
            let r_dn = (2 * sample(0, 1) + sample(-2, -1) + sample(2, -1) + 2) >> 2;
            if sy == sx {
                [r_up, g, r_dn, ir]
            } else {
                [r_dn, g, r_up, ir]
            }
        }
        // Case B: sy even, sx odd -> IR native
        (true, false) => {
            let ir = c;
            let g = (sample(-1, 0) + sample(1, 0) + sample(0, -1) + sample(0, 1) + 2) >> 2;
            let d_main = (sample(-1, -1) + sample(1, 1) + 1) >> 1;
            let d_anti = (sample(1, -1) + sample(-1, 1) + 1) >> 1;
            if (sy ^ sx) == 1 {
                [d_main, g, d_anti, ir]
            } else {
                [d_anti, g, d_main, ir]
            }
        }
        // Case C: sy odd, sx odd -> G native
        (false, false) => {
            let g = c;
            let ir = (sample(0, -1) + sample(0, 1) + 1) >> 1;
            let r_lt = (2 * sample(-1, 0) + sample(1, -2) + sample(1, 2) + 2) >> 2;
            let r_rt = (2 * sample(1, 0) + sample(-1, -2) + sample(-1, 2) + 2) >> 2;
            if sy != sx {
                [r_lt, g, r_rt, ir]
            } else {
                [r_rt, g, r_lt, ir]
            }
        }
        // Cases D & E: sy odd, sx even -> R native ((sy ^ sx) == 3) or B native ((sy ^ sx) == 1)
        (false, true) => {
            let g = (sample(-1, 0) + sample(1, 0) + sample(0, -1) + sample(0, 1) + 2) >> 2;
            let ir = (sample(-1, -1) + sample(1, -1) + sample(-1, 1) + sample(1, 1) + 2) >> 2;
            let opp = (sample(-2, 0) + sample(2, 0) + sample(0, -2) + sample(0, 2) + 2) >> 2;
            if (sy ^ sx) == 3 {
                [c, g, opp, ir]
            } else {
                [opp, g, c, ir]
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn write_pixel(
    dst: &mut [u8],
    r: u32,
    g: u32,
    b: u32,
    ir: u32,
    ir_scale_q8: u32,
    gain_q8: [u32; 3],
    is_unit_gain: bool,
    gamma_clamped: &[u8; 512],
    layout: PixelLayout,
) {
    let (rg, gg, bg) = if is_unit_gain {
        (r.min(255), g.min(255), b.min(255))
    } else {
        (
            ((r * gain_q8[0] + 128) >> 8).min(255),
            ((g * gain_q8[1] + 128) >> 8).min(255),
            ((b * gain_q8[2] + 128) >> 8).min(255),
        )
    };
    let ir_sub = ((ir.min(255) * ir_scale_q8) >> 8).min(255) as usize;
    let base = 256 - ir_sub;
    dst[0] = gamma_clamped[base + rg as usize];
    dst[1] = gamma_clamped[base + gg as usize];
    dst[2] = gamma_clamped[base + bg as usize];
    if layout == PixelLayout::Rgba8 {
        dst[3] = 255;
    }
}

/// Bit-exact mirror of firmware `loupe_jpeg.c` `init_gamma_lut()` integer square root.
fn isqrt_u32(mut val: u32) -> u8 {
    let mut root: u32 = 0;
    let mut bit: u32 = 1 << 14;
    while bit > val {
        bit >>= 2;
    }
    while bit != 0 {
        if val >= root + bit {
            val -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root >>= 1;
        }
        bit >>= 2;
    }
    root.min(255) as u8
}

/// Standard IEC 61966-2-1 sRGB transfer function.
fn srgb_encode_u8(v: u32) -> u8 {
    let x = (v as f32) / 255.0;
    let y = if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (y * 255.0).round().clamp(0.0, 255.0) as u8
}
