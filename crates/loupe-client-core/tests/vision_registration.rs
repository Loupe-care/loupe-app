use loupe_client_core::vision::{
    GuidanceTracker, ReferenceFingerprint, GUIDE_H, GUIDE_W,
};

fn synth_textured_skin(seed: u64, with_cone_overlay: bool) -> Vec<u8> {
    let mut s = seed;
    let mut next_f = || -> f32 {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        ((s & 0xFFFF) as f32) / 65535.0
    };

    // Place 45 deterministic skin spots/pores (pigment + bright micro-highlights)
    let mut spots = Vec::new();
    for _ in 0..45 {
        let sx = 40.0 + next_f() * (GUIDE_W as f32 - 80.0);
        let sy = 50.0 + next_f() * (GUIDE_H as f32 - 100.0);
        let rad = 2.0 + next_f() * 4.5;
        let amp = (next_f() * 2.0 - 1.0) * 65.0;
        spots.push((sx, sy, rad, amp));
    }

    let mut rgba = vec![0u8; GUIDE_W * GUIDE_H * 4];
    for y in 0..GUIDE_H {
        for x in 0..GUIDE_W {
            let mut val = 148.0 + 18.0 * ((x as f32 * 0.045).sin() * (y as f32 * 0.032).cos());
            for &(sx, sy, rad, amp) in &spots {
                let dx = x as f32 - sx;
                let dy = y as f32 - sy;
                let d2 = dx * dx + dy * dy;
                if d2 < rad * rad * 9.0 {
                    val += amp * (-d2 / (2.0 * rad * rad)).exp();
                }
            }
            let r = (val * 1.08).clamp(0.0, 255.0) as u8;
            let g = (val * 0.96).clamp(0.0, 255.0) as u8;
            let b = (val * 0.84).clamp(0.0, 255.0) as u8;
            let o = (y * GUIDE_W + x) * 4;
            rgba[o] = r;
            rgba[o + 1] = g;
            rgba[o + 2] = b;
            rgba[o + 3] = 255;
        }
    }

    if with_cone_overlay {
        overlay_stationary_cone(&mut rgba);
    }
    rgba
}

fn overlay_stationary_cone(rgba: &mut [u8]) {
    let cx = GUIDE_W as f32 * 0.5;
    let cy = GUIDE_H as f32 * 0.5;
    let r = (GUIDE_W.min(GUIDE_H) as f32) * 0.47;
    for y in 0..GUIDE_H {
        for x in 0..GUIDE_W {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            if dx * dx + dy * dy > r * r {
                let o = (y * GUIDE_W + x) * 4;
                rgba[o] = 10;
                rgba[o + 1] = 10;
                rgba[o + 2] = 12;
                rgba[o + 3] = 255;
            }
        }
    }
    // Stationary PTFE white chip in corner
    for y in 12..34 {
        for x in (GUIDE_W - 36)..(GUIDE_W - 14) {
            let o = (y * GUIDE_W + x) * 4;
            rgba[o] = 248;
            rgba[o + 1] = 248;
            rgba[o + 2] = 248;
        }
    }
    // Stationary Ruby chip in opposite corner
    for y in (GUIDE_H - 34)..(GUIDE_H - 12) {
        for x in 14..36 {
            let o = (y * GUIDE_W + x) * 4;
            rgba[o] = 240;
            rgba[o + 1] = 20;
            rgba[o + 2] = 20;
        }
    }
}

/// Forward-warp reference image into live image by `(dx, dy, dtheta)` around center,
/// simulating a user shifting/rotating the hand-held Loupe over the same skin patch.
fn forward_warp_to_live(ref_rgba: &[u8], dx: f32, dy: f32, dtheta_deg: f32) -> Vec<u8> {
    let cx = GUIDE_W as f32 * 0.5;
    let cy = GUIDE_H as f32 * 0.5;
    let th = dtheta_deg.to_radians();
    let c = th.cos();
    let s = th.sin();
    let mut live = vec![120u8; GUIDE_W * GUIDE_H * 4];

    for yl in 0..GUIDE_H {
        let tx = -(dx);
        let ty = -(dy);
        for xl in 0..GUIDE_W {
            let vx = xl as f32 - cx + tx;
            let vy = yl as f32 - cy + ty;
            let xr = cx + c * vx + s * vy;
            let yr = cy - s * vx + c * vy;
            let o = (yl * GUIDE_W + xl) * 4;
            if xr >= 0.0 && yr >= 0.0 && xr < (GUIDE_W - 1) as f32 && yr < (GUIDE_H - 1) as f32 {
                let x0 = xr.floor() as usize;
                let y0 = yr.floor() as usize;
                let fx = xr - x0 as f32;
                let fy = yr - y0 as f32;
                for ch in 0..3 {
                    let v00 = ref_rgba[(y0 * GUIDE_W + x0) * 4 + ch] as f32;
                    let v10 = ref_rgba[(y0 * GUIDE_W + x0 + 1) * 4 + ch] as f32;
                    let v01 = ref_rgba[((y0 + 1) * GUIDE_W + x0) * 4 + ch] as f32;
                    let v11 = ref_rgba[((y0 + 1) * GUIDE_W + x0 + 1) * 4 + ch] as f32;
                    let top = v00 + (v10 - v00) * fx;
                    let bot = v01 + (v11 - v01) * fx;
                    live[o + ch] = (top + (bot - top) * fy).clamp(0.0, 255.0) as u8;
                }
            }
            live[o + 3] = 255;
        }
    }
    overlay_stationary_cone(&mut live);
    live
}

#[test]
fn textured_skin_with_stationary_cone_recovers_se2() {
    let ref_clean = synth_textured_skin(0x1234_5678_9ABC_DEF1, false);
    let mut ref_with_cone = ref_clean.clone();
    overlay_stationary_cone(&mut ref_with_cone);

    let live = forward_warp_to_live(&ref_clean, 16.0, -12.0, 22.0);
    let fp = ReferenceFingerprint::from_rgba("scan-1", "Left Cheek Day 1", None, &ref_with_cone, GUIDE_W, GUIDE_H);

    let mut tracker = GuidanceTracker::new();
    tracker.set_references(vec![fp]);
    let est = tracker.update_rgba(&live, GUIDE_W, GUIDE_H).expect("estimate");

    assert!(
        (est.dx_px - 16.0).abs() < 2.0,
        "dx mismatch: expected 16.0, got {} (ncc={}, method={}, inliers={})",
        est.dx_px,
        est.ncc,
        est.method,
        est.inliers
    );
    assert!(
        (est.dy_px - (-12.0)).abs() < 2.0,
        "dy mismatch: expected -12.0, got {} (ncc={})",
        est.dy_px,
        est.ncc
    );
    assert!(
        (est.dtheta_deg - 22.0).abs() < 2.5,
        "dtheta mismatch: expected 22.0, got {} (ncc={})",
        est.dtheta_deg,
        est.ncc
    );
    assert!(est.ncc > 0.65, "expected high NCC, got {}", est.ncc);
}

#[test]
fn smooth_skin_uses_phase_correlation_fallback() {
    let mut ref_clean = vec![0u8; GUIDE_W * GUIDE_H * 4];
    for y in 0..GUIDE_H {
        for x in 0..GUIDE_W {
            let v = 140.0
                + 20.0 * ((x as f32 * 0.11 + y as f32 * 0.04).sin())
                + 15.0 * ((y as f32 * 0.09 - x as f32 * 0.05).cos());
            let o = (y * GUIDE_W + x) * 4;
            ref_clean[o] = v as u8;
            ref_clean[o + 1] = v as u8;
            ref_clean[o + 2] = v as u8;
            ref_clean[o + 3] = 255;
        }
    }
    let mut ref_with_cone = ref_clean.clone();
    overlay_stationary_cone(&mut ref_with_cone);
    let live = forward_warp_to_live(&ref_clean, -10.0, 8.0, 15.0);

    let fp = ReferenceFingerprint::from_rgba("smooth", "Smooth Cheek", None, &ref_with_cone, GUIDE_W, GUIDE_H);
    let mut tracker = GuidanceTracker::new();
    tracker.set_references(vec![fp]);
    let est = tracker.update_rgba(&live, GUIDE_W, GUIDE_H).expect("estimate");

    assert!(
        (est.dx_px - (-10.0)).abs() < 2.5 && (est.dy_px - 8.0).abs() < 2.5,
        "translation mismatch: ({}, {}), dt={}, ncc={}, method={}",
        est.dx_px,
        est.dy_px,
        est.dtheta_deg,
        est.ncc,
        est.method
    );
    assert!(
        (est.dtheta_deg - 15.0).abs() < 3.5,
        "angle mismatch: expected 15.0, got {} (ncc={})",
        est.dtheta_deg,
        est.ncc
    );
}

#[test]
fn unrelated_skin_stays_searching() {
    let ref_img = synth_textured_skin(0xAAAA_BBBB_CCCC_DDDD, true);
    let live_img = synth_textured_skin(0x1111_2222_3333_4444, true);

    let fp = ReferenceFingerprint::from_rgba("scan-a", "Site A", None, &ref_img, GUIDE_W, GUIDE_H);
    let mut tracker = GuidanceTracker::new();
    tracker.set_references(vec![fp]);
    let est = tracker.update_rgba(&live_img, GUIDE_W, GUIDE_H).expect("estimate");

    assert_ne!(est.state, "locked", "unrelated skin must not lock: {:?}", est);
    assert!(est.confidence < 0.45, "confidence too high: {:?}", est);
}

#[test]
fn multi_reference_selects_correct_scan() {
    let ref_a = synth_textured_skin(0x0102_0304_0506_0708, true);
    let ref_b_clean = synth_textured_skin(0x0F0E_0D0C_0B0A_0908, false);
    let mut ref_b = ref_b_clean.clone();
    overlay_stationary_cone(&mut ref_b);
    let live = forward_warp_to_live(&ref_b_clean, 3.0, -2.0, 2.0);

    let fp_a = ReferenceFingerprint::from_rgba("scan-a", "Forehead", None, &ref_a, GUIDE_W, GUIDE_H);
    let fp_b = ReferenceFingerprint::from_rgba("scan-b", "Left Cheek", None, &ref_b, GUIDE_W, GUIDE_H);

    let mut tracker = GuidanceTracker::new();
    tracker.set_references(vec![fp_a, fp_b]);
    let est = tracker.update_rgba(&live, GUIDE_W, GUIDE_H).expect("estimate");

    assert_eq!(est.matched_scan_id, "scan-b", "picked wrong scan: {:?}", est);
    assert_eq!(est.state, "locked", "expected locked on near-aligned match: {:?}", est);
}
