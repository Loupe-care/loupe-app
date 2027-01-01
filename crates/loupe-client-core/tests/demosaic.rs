use loupe_client_core::demosaic::{
    decode_preview_jpeg, demosaic_raw_cfa_binned, demosaic_raw_cfa_to_rgb,
    demosaic_raw_cfa_to_rgba, demosaic_raw_cfa_to_rgbir, CfaChannel, CfaOrigin, DemosaicConfig,
    DemosaicContext, GammaMode, PixelLayout,
};

fn build_mosaic(
    width: usize,
    height: usize,
    origin: CfaOrigin,
    mut pixel_fn: impl FnMut(usize, usize, CfaChannel) -> u8,
) -> Vec<u8> {
    let mut out = vec![0u8; width * height];
    for y in 0..height {
        for x in 0..width {
            let ch = origin.channel_at(x, y);
            out[y * width + x] = pixel_fn(x, y, ch);
        }
    }
    out
}

#[test]
fn cfa_origin_layouts_match_vd16gz_and_venc_crop() {
    use CfaChannel::{B, G, Ir, R};

    let full_expected = [
        [G, Ir, G, Ir],
        [B, G, R, G],
        [G, Ir, G, Ir],
        [R, G, B, G],
    ];
    for (y, row) in full_expected.iter().enumerate() {
        for (x, &expected) in row.iter().enumerate() {
            assert_eq!(
                CfaOrigin::VD16GZ_FULL_SENSOR.channel_at(x, y),
                expected,
                "full sensor mismatch at ({x}, {y})"
            );
        }
    }

    // VENC skips 2 top rows (y_offset = 2), swapping R and B rows relative to y_offset = 0.
    let venc_expected = [
        [G, Ir, G, Ir],
        [R, G, B, G],
        [G, Ir, G, Ir],
        [B, G, R, G],
    ];
    for (y, row) in venc_expected.iter().enumerate() {
        for (x, &expected) in row.iter().enumerate() {
            assert_eq!(
                CfaOrigin::VD16GZ_VENC_PREVIEW.channel_at(x, y),
                expected,
                "VENC preview mismatch at ({x}, {y})"
            );
        }
    }
}

#[test]
fn constant_color_field_reconstructs_exactly_including_borders() {
    let (w, h) = (16, 16);
    for origin in [
        CfaOrigin::VD16GZ_FULL_SENSOR,
        CfaOrigin::VD16GZ_VENC_PREVIEW,
    ] {
        let mosaic = build_mosaic(w, h, origin, |_x, _y, ch| match ch {
            CfaChannel::R => 200,
            CfaChannel::G => 120,
            CfaChannel::B => 60,
            CfaChannel::Ir => 40,
        });
        let rgbir = demosaic_raw_cfa_to_rgbir(&mosaic, w, h, origin).unwrap();
        assert_eq!(rgbir.len(), w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let p = &rgbir[(y * w + x) * 4..(y * w + x + 1) * 4];
                assert_eq!(p, &[200, 120, 60, 40], "origin={origin:?} at ({x}, {y})");
            }
        }
    }
}

#[test]
fn linear_2d_gradient_has_zero_interior_error() {
    let (w, h) = (24, 24);
    for origin in [
        CfaOrigin::VD16GZ_FULL_SENSOR,
        CfaOrigin::VD16GZ_VENC_PREVIEW,
    ] {
        let r_fn = |x: usize, y: usize| (40 + 2 * x + 3 * y) as u8;
        let g_fn = |x: usize, y: usize| (60 + x + 2 * y) as u8;
        let b_fn = |x: usize, y: usize| (50 + 3 * x + y) as u8;
        let ir_fn = |x: usize, y: usize| (20 + x + y) as u8;

        let mosaic = build_mosaic(w, h, origin, |x, y, ch| match ch {
            CfaChannel::R => r_fn(x, y),
            CfaChannel::G => g_fn(x, y),
            CfaChannel::B => b_fn(x, y),
            CfaChannel::Ir => ir_fn(x, y),
        });

        let rgbir = demosaic_raw_cfa_to_rgbir(&mosaic, w, h, origin).unwrap();
        for y in 2..(h - 2) {
            for x in 2..(w - 2) {
                let p = &rgbir[(y * w + x) * 4..(y * w + x + 1) * 4];
                assert_eq!(
                    p,
                    &[r_fn(x, y), g_fn(x, y), b_fn(x, y), ir_fn(x, y)],
                    "gradient error for origin={origin:?} at ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn ir_subtraction_gamma_modes_and_layouts() {
    let (w, h) = (8, 8);
    let mosaic = build_mosaic(w, h, CfaOrigin::VD16GZ_VENC_PREVIEW, |_x, _y, ch| match ch {
        CfaChannel::R => 100,
        CfaChannel::G => 20,
        CfaChannel::B => 200,
        CfaChannel::Ir => 80,
    });

    // Linear + default 3/8 IR subtraction: ir_sub = (80 * 96) >> 8 = 30
    // R: 100 - 30 = 70, G: max(0, 20 - 30) = 0, B: 200 - 30 = 170
    let linear_cfg = DemosaicConfig {
        gamma: GammaMode::Linear,
        ..DemosaicConfig::strategy_b_preview()
    };
    let rgb = demosaic_raw_cfa_to_rgb(&mosaic, w, h, linear_cfg).unwrap();
    assert_eq!(rgb.len(), w * h * 3);
    assert_eq!(&rgb[0..3], &[70, 0, 170]);

    let rgba = demosaic_raw_cfa_to_rgba(&mosaic, w, h, linear_cfg).unwrap();
    assert_eq!(rgba.len(), w * h * 4);
    assert_eq!(&rgba[0..4], &[70, 0, 170, 255]);

    // Firmware integer sqrt LUT exact spot checks (no IR subtraction)
    let sqrt_cfg = DemosaicConfig {
        ir_subtract_weight: 0.0,
        gamma: GammaMode::Sqrt,
        ..DemosaicConfig::strategy_b_preview()
    };
    let sqrt_mosaic = build_mosaic(w, h, CfaOrigin::VD16GZ_VENC_PREVIEW, |_x, _y, ch| match ch {
        CfaChannel::R => 0,
        CfaChannel::G => 64,
        CfaChannel::B => 255,
        CfaChannel::Ir => 0,
    });
    let sqrt_rgb = demosaic_raw_cfa_to_rgb(&sqrt_mosaic, w, h, sqrt_cfg).unwrap();
    // floor(sqrt(0*255))=0, floor(sqrt(64*255))=127, floor(sqrt(255*255))=255
    assert_eq!(&sqrt_rgb[0..3], &[0, 127, 255]);

    // sRGB curve monotonicity and endpoints
    let srgb_cfg = DemosaicConfig {
        ir_subtract_weight: 0.0,
        gamma: GammaMode::Srgb,
        output_layout: PixelLayout::Rgb8,
        ..DemosaicConfig::strategy_b_preview()
    };
    let srgb_rgb = demosaic_raw_cfa_to_rgb(&sqrt_mosaic, w, h, srgb_cfg).unwrap();
    assert_eq!(srgb_rgb[0], 0);
    assert!(srgb_rgb[1] > 64 && srgb_rgb[1] < 255);
    assert_eq!(srgb_rgb[2], 255);
}

#[test]
fn cell_aligned_4x4_binning_preserves_rb_for_y_offset_2() {
    let (w, h) = (16, 18);
    let mosaic = build_mosaic(w, h, CfaOrigin::VD16GZ_VENC_PREVIEW, |_x, _y, ch| match ch {
        CfaChannel::R => 220,
        CfaChannel::G => 110,
        CfaChannel::B => 30,
        CfaChannel::Ir => 0,
    });
    let cfg = DemosaicConfig {
        ir_subtract_weight: 0.0,
        gamma: GammaMode::Linear,
        ..DemosaicConfig::strategy_b_preview()
    };
    let binned = demosaic_raw_cfa_binned(&mosaic, w, h, cfg).unwrap();
    // start_y = 2, start_x = 0 -> (18 - 2) / 4 = 4 rows, 16 / 4 = 4 cols
    assert_eq!(binned.width, 4);
    assert_eq!(binned.height, 4);
    assert!(binned.is_raw_cfa);
    for px in binned.data.chunks_exact(3) {
        assert_eq!(px, &[220, 110, 30]);
    }
}

#[test]
fn rejects_invalid_inputs() {
    let ctx = DemosaicContext::new(DemosaicConfig::strategy_b_preview());
    assert!(ctx.demosaic_luma(&[0u8; 9], 3, 3).is_err());
    assert!(ctx.demosaic_luma(&[0u8; 10], 4, 4).is_err());
    assert!(decode_preview_jpeg(b"not a jpeg", true, DemosaicConfig::default()).is_err());
    assert!(decode_preview_jpeg(b"not a jpeg", false, DemosaicConfig::default()).is_err());
}

#[test]
fn decode_preview_frame_handles_uncompressed_raw8() {
    use loupe_client_core::device::{PKT_FLAG_RAW8_UNCOMP, PKT_FLAG_RAW_CFA, PreviewFrame};

    let (w, h) = (1120usize, 1360usize);
    let mosaic = build_mosaic(w, h, CfaOrigin::VD16GZ_VENC_PREVIEW, |_x, _y, ch| match ch {
        CfaChannel::R => 180,
        CfaChannel::G => 120,
        CfaChannel::B => 60,
        CfaChannel::Ir => 0,
    });
    let frame = PreviewFrame::new(7, PKT_FLAG_RAW_CFA | PKT_FLAG_RAW8_UNCOMP, mosaic);
    assert!(frame.is_raw_cfa());
    assert!(frame.is_raw8_uncompressed());

    let ctx = DemosaicContext::new(DemosaicConfig {
        ir_subtract_weight: 0.0,
        gamma: GammaMode::Linear,
        output_layout: PixelLayout::Rgba8,
        ..DemosaicConfig::strategy_b_preview()
    });
    let img = ctx.decode_preview_frame(&frame).unwrap();
    assert_eq!(img.width, w);
    assert_eq!(img.height, h);
    assert!(img.is_raw_cfa);
    assert_eq!(img.data.len(), w * h * 4);
    let center = ((h / 2) * w + (w / 2)) * 4;
    assert_eq!(&img.data[center..center + 4], &[180, 120, 60, 255]);
}
