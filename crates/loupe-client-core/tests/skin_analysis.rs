use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use loupe_client_core::analysis::{analyze_burst_file, compare_captures_longitudinal};
use loupe_client_core::device::protocol::BurstHeader;

fn pack_const_raw10(w: usize, h: usize, val: u16) -> Vec<u8> {
    let n = w * h;
    let mut out = Vec::with_capacity((n * 5) / 4);
    for _ in 0..(n / 4) {
        let v = val.min(1023);
        let b_hi = (v >> 2) as u8;
        let b_lo = (v & 3) as u8;
        let lsb = b_lo | (b_lo << 2) | (b_lo << 4) | (b_lo << 6);
        out.extend_from_slice(&[b_hi, b_hi, b_hi, b_hi, lsb]);
    }
    out
}

fn write_test_burst(tag: &str, w: usize, h: usize, xpol_val: u16, red_val: u16) -> std::path::PathBuf {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("loupe_test_burst_{tag}_{ts}.bin"));
    let frame_sz = (w * h * 5) / 4;
    let hdr = BurstHeader {
        burst_id: 1,
        num_frames: 12,
        width: w as u16,
        height: h as u16,
        bpp_code: 10,
        payload_sz: (frame_sz * 12) as u32,
        led_temp_c: 28.5,
        tof_mm: 39.2,
        crc32: 0,
    };
    let mut bytes = Vec::with_capacity(32 + frame_sz * 12);
    bytes.extend_from_slice(&hdr.encode());
    let recipe_vals = [
        64u16,    // 00_DARK_REF
        520,      // 01_WHITE_N
        540,      // 02_WHITE_E
        500,      // 03_WHITE_S
        510,      // 04_WHITE_W
        xpol_val, // 05_CROSS_POL
        200,      // 06_UV_405NM
        220,      // 07_BLUE_450NM
        310,      // 08_GREEN_525NM
        red_val,  // 09_DEEP_RED_660NM
        690,      // 10_NIR_850NM
        430,      // 11_AMBER_590NM
    ];
    for &v in &recipe_vals {
        bytes.extend_from_slice(&pack_const_raw10(w, h, v));
    }
    fs::write(&path, &bytes).unwrap();
    path
}

#[test]
fn analyzes_12_frame_lpb1_burst_and_emits_png_maps() {
    let p = write_test_burst("a", 128, 128, 410, 560);
    let report = analyze_burst_file(&p, None).expect("analyze_burst_file");
    let _ = fs::remove_file(&p);

    assert_eq!(report.frame_count, 12);
    assert!(report.metrics.contains_key("mexameter_melanin_index"));
    assert!(report.metrics.contains_key("hb_oxy_index"));
    assert!(report.metrics.contains_key("roughness_rq_um"));
    assert!(report.metrics.contains_key("pore_area_pct"));
    assert!(report.metrics.contains_key("specular_ratio"));
    assert_eq!(report.flags.get("dark_seal_ok"), Some(&true));
    assert_eq!(report.flags.get("blanching_warning"), Some(&false));

    for map_name in [
        "xpol_rgb",
        "melanin_map",
        "erythema_map",
        "fluorescence_405nm",
        "normal_map",
        "relief_map",
        "specular",
    ] {
        let png = report.maps.get(map_name).expect(map_name);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "{map_name} missing PNG header");
    }
}

#[test]
fn longitudinal_comparison_computes_signed_deltas() {
    let p1 = write_test_burst("b1", 128, 128, 380, 500);
    let p2 = write_test_burst("b2", 128, 128, 460, 620);
    let r1 = analyze_burst_file(&p1, None).unwrap();
    let r2 = analyze_burst_file(&p2, None).unwrap();
    let _ = fs::remove_file(&p1);
    let _ = fs::remove_file(&p2);

    let cmp = compare_captures_longitudinal(&r1, &r2).expect("compare_captures_longitudinal");
    assert!(cmp.baseline_png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(cmp.followup_aligned_png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let mel = cmp.deltas.iter().find(|d| d.key == "melanin_index").unwrap();
    // Brighter follow-up cross-pol reflectance => lower melanin_index
    assert!(mel.delta < 0.0, "expected negative melanin delta, got {:?}", mel);
}
