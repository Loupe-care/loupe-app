#!/usr/bin/env python3
"""
Generate brand-compliant Loupe app icons and splash screens from the official
brand SVGs in `01_Proof-of-Skincare_Loupe/brand/` following `BRAND_GUIDELINES.md`.

Uses macOS CoreGraphics (via `swift -`) for razor-sharp anti-aliased rendering
of the exact SVG circles & cubic Bézier paths, Pillow for compositing/ICO/text,
and `iconutil` for macOS `.icns`.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

# ---------------------------------------------------------------------------
# Brand Paths & Tokens (01_Proof-of-Skincare_Loupe/brand/BRAND_GUIDELINES.md)
# ---------------------------------------------------------------------------
SCRIPT_DIR = Path(__file__).resolve().parent
APP_DIR = SCRIPT_DIR.parent
REPO_ROOT = APP_DIR.parents[1]
BRAND_DIR = REPO_ROOT / "01_Proof-of-Skincare_Loupe" / "brand"

SVG_PRIMARY = BRAND_DIR / "loupe_logo.svg"
SVG_DOUBLE_RING = BRAND_DIR / "loupe_logo_double_ring.svg"

ICONS_DIR = APP_DIR / "src-tauri" / "icons"
IOS_ICONS_DIR = ICONS_DIR / "ios"
ANDROID_ICONS_DIR = ICONS_DIR / "android"
SPLASH_DIR = APP_DIR / "src-tauri" / "splash"
PUBLIC_DIR = APP_DIR / "public"

# Core Neutrals & Brand Accents
OBSIDIAN = "#161615"
PORCELAIN = "#F5F4F0"
ALUMINUM = "#E3E1DC"
GRAPHITE = "#6B6A66"
GRAPHITE_DARK_BG = "#9A9892"
DERMAL_CLAY = "#C46D53"

INTER_VAR_FONT = Path("/Users/stan/Library/Fonts/Inter-VariableFont_opsz,wght.ttf")
MENLO_FONT = Path("/System/Library/Fonts/Menlo.ttc")


def hex_to_rgba(color: str, alpha: int = 255) -> tuple[int, int, int, int]:
    h = color.lstrip("#")
    return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), alpha)


def hex_to_rgb(color: str) -> tuple[int, int, int]:
    h = color.lstrip("#")
    return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16))


# ---------------------------------------------------------------------------
# SVG Geometry Extraction (single source of truth from brand SVGs)
# ---------------------------------------------------------------------------
def parse_svg_primitives(svg_path: Path) -> dict:
    tree = ET.parse(svg_path)
    root = tree.getroot()
    ns = {"svg": "http://www.w3.org/2000/svg"}
    vb = [float(x) for x in root.attrib["viewBox"].split()]
    group = root.find("svg:g", ns)
    if group is None:
        raise ValueError(f"No <g> element found in {svg_path}")
    default_sw = float(group.attrib.get("stroke-width", "16.16"))

    circles = []
    for c in group.findall("svg:circle", ns):
        circles.append(
            {
                "cx": float(c.attrib["cx"]),
                "cy": float(c.attrib["cy"]),
                "r": float(c.attrib["r"]),
                "sw": float(c.attrib.get("stroke-width", default_sw)),
            }
        )

    paths = []
    for p in group.findall("svg:path", ns):
        d = p.attrib["d"]
        sw = float(p.attrib.get("stroke-width", default_sw))
        tokens = re.findall(r"[MCLZ]|-?\d+(?:\.\d+)?", d)
        cmds = []
        i = 0
        while i < len(tokens):
            tok = tokens[i]
            if tok == "M":
                cmds.append(["M", float(tokens[i + 1]), float(tokens[i + 2])])
                i += 3
            elif tok == "C":
                cmds.append(
                    [
                        "C",
                        float(tokens[i + 1]),
                        float(tokens[i + 2]),
                        float(tokens[i + 3]),
                        float(tokens[i + 4]),
                        float(tokens[i + 5]),
                        float(tokens[i + 6]),
                    ]
                )
                i += 7
            elif tok == "L":
                cmds.append(["L", float(tokens[i + 1]), float(tokens[i + 2])])
                i += 3
            elif tok == "Z":
                cmds.append(["Z"])
                i += 1
            else:
                raise ValueError(f"Unexpected SVG token {tok!r} in {svg_path}")
        paths.append({"sw": sw, "cmds": cmds})

    return {"viewBox": vb, "circles": circles, "paths": paths}


# ---------------------------------------------------------------------------
# CoreGraphics Vector Rasterizer (native macOS Quartz 2D quality)
# ---------------------------------------------------------------------------
SWIFT_RENDERER = r"""
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

let specPath = CommandLine.arguments[1]
let data = try Data(contentsOf: URL(fileURLWithPath: specPath))
let jobs = try JSONSerialization.jsonObject(with: data) as! [[String: Any]]

func rgba(_ hex: String, _ alpha: CGFloat = 1.0) -> CGColor {
    let clean = hex.trimmingCharacters(in: CharacterSet(charactersIn: "#"))
    var val: UInt64 = 0
    Scanner(string: clean).scanHexInt64(&val)
    let r = CGFloat((val >> 16) & 0xFF) / 255.0
    let g = CGFloat((val >> 8) & 0xFF) / 255.0
    let b = CGFloat(val & 0xFF) / 255.0
    return CGColor(srgbRed: r, green: g, blue: b, alpha: alpha)
}

let cs = CGColorSpace(name: CGColorSpace.sRGB)!

for job in jobs {
    let outPath = job["out"] as! String
    let size = job["size"] as! Int
    let markFraction = job["markFraction"] as! Double
    let strokeScale = job["strokeScale"] as! Double
    let bgHex = job["bg"] as? String
    let strokeHex = job["stroke"] as! String
    let geom = job["geom"] as! [String: Any]
    let vb = geom["viewBox"] as! [Double]
    let vbW = vb[2]
    let vbH = vb[3]
    let circles = geom["circles"] as! [[String: Any]]
    let paths = geom["paths"] as! [[String: Any]]

    let ctx = CGContext(
        data: nil,
        width: size,
        height: size,
        bitsPerComponent: 8,
        bytesPerRow: size * 4,
        space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )!

    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)
    ctx.interpolationQuality = .high

    if let bg = bgHex {
        ctx.setFillColor(rgba(bg))
        ctx.fill(CGRect(x: 0, y: 0, width: size, height: size))
    }

    // Flip to top-down SVG coordinates
    ctx.translateBy(x: 0, y: CGFloat(size))
    ctx.scaleBy(x: 1, y: -1)

    let drawSize = Double(size) * markFraction
    let scale = drawSize / max(vbW, vbH)
    let offsetX = (Double(size) - vbW * scale) * 0.5
    let offsetY = (Double(size) - vbH * scale) * 0.5

    ctx.translateBy(x: CGFloat(offsetX), y: CGFloat(offsetY))
    ctx.scaleBy(x: CGFloat(scale), y: CGFloat(scale))

    ctx.setStrokeColor(rgba(strokeHex))
    ctx.setLineCap(.round)
    ctx.setLineJoin(.round)

    for c in circles {
        let cx = c["cx"] as! Double
        let cy = c["cy"] as! Double
        let r = c["r"] as! Double
        let sw = (c["sw"] as! Double) * strokeScale
        ctx.setLineWidth(CGFloat(sw))
        ctx.strokeEllipse(in: CGRect(x: cx - r, y: cy - r, width: r * 2.0, height: r * 2.0))
    }

    for p in paths {
        let sw = (p["sw"] as! Double) * strokeScale
        let cmds = p["cmds"] as! [[Any]]
        let path = CGMutablePath()
        for cmd in cmds {
            let op = cmd[0] as! String
            if op == "M" {
                path.move(to: CGPoint(x: cmd[1] as! Double, y: cmd[2] as! Double))
            } else if op == "L" {
                path.addLine(to: CGPoint(x: cmd[1] as! Double, y: cmd[2] as! Double))
            } else if op == "C" {
                path.addCurve(
                    to: CGPoint(x: cmd[5] as! Double, y: cmd[6] as! Double),
                    control1: CGPoint(x: cmd[1] as! Double, y: cmd[2] as! Double),
                    control2: CGPoint(x: cmd[3] as! Double, y: cmd[4] as! Double)
                )
            } else if op == "Z" {
                path.closeSubpath()
            }
        }
        ctx.setLineWidth(CGFloat(sw))
        ctx.addPath(path)
        ctx.strokePath()
    }

    let img = ctx.makeImage()!
    let url = URL(fileURLWithPath: outPath) as CFURL
    let dest = CGImageDestinationCreateWithURL(url, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, img, nil)
    if !CGImageDestinationFinalize(dest) {
        fputs("Failed to write \(outPath)\n", stderr)
        exit(1)
    }
}
"""


def render_mark_batch(jobs: list[dict], tmp_dir: Path) -> None:
    spec_path = tmp_dir / "render_jobs.json"
    swift_path = tmp_dir / "render_svg.swift"
    spec_path.write_text(json.dumps(jobs))
    swift_path.write_text(SWIFT_RENDERER)
    subprocess.run(["swift", str(swift_path), str(spec_path)], check=True)


def stroke_boost_for_size(size: int) -> float:
    """Gentle optical weight compensation at small launcher/favicon sizes."""
    if size <= 16:
        return 1.55
    if size <= 24:
        return 1.38
    if size <= 32:
        return 1.25
    if size <= 48:
        return 1.12
    return 1.0


def build_desktop_squircle(mark_rgba: Image.Image, canvas_size: int) -> Image.Image:
    """macOS Big Sur–Sequoia HIG continuous squircle icon (light Porcelain default)."""
    work = max(canvas_size, 1024)
    scale = work / 1024.0
    box = int(round(824 * scale))
    pad = (work - box) // 2
    radius = int(round(185 * scale))

    canvas = Image.new("RGBA", (work, work), (0, 0, 0, 0))

    # Soft grounded shadow
    shadow = Image.new("RGBA", (work, work), (0, 0, 0, 0))
    s_draw = ImageDraw.Draw(shadow)
    s_off_y = int(round(12 * scale))
    s_draw.rounded_rectangle(
        [pad, pad + s_off_y, pad + box - 1, pad + box + s_off_y - 1],
        radius=radius,
        fill=(0, 0, 0, 56),
    )
    shadow = shadow.filter(ImageFilter.GaussianBlur(radius=18 * scale))
    canvas = Image.alpha_composite(canvas, shadow)

    # Subtle vertical tonal Ceramic Porcelain sheen (#F8F7F4 -> #EFECE6)
    grad = Image.new("RGBA", (box, box), hex_to_rgba(PORCELAIN))
    g_draw = ImageDraw.Draw(grad)
    top_rgb = (248, 247, 244)
    bot_rgb = (239, 236, 230)
    for y in range(box):
        t = y / max(box - 1, 1)
        r = int(round(top_rgb[0] + (bot_rgb[0] - top_rgb[0]) * t))
        g = int(round(top_rgb[1] + (bot_rgb[1] - top_rgb[1]) * t))
        b = int(round(top_rgb[2] + (bot_rgb[2] - top_rgb[2]) * t))
        g_draw.line([(0, y), (box - 1, y)], fill=(r, g, b, 255))

    mask = Image.new("L", (box, box), 0)
    m_draw = ImageDraw.Draw(mask)
    m_draw.rounded_rectangle([0, 0, box - 1, box - 1], radius=radius, fill=255)

    # Place Ceramic Porcelain tile
    tile = Image.new("RGBA", (box, box), (0, 0, 0, 0))
    tile.paste(grad, (0, 0), mask)

    # Subtle Obsidian hairline rim so the light icon stays crisp on both light & dark docks
    rim = Image.new("RGBA", (box, box), (0, 0, 0, 0))
    r_draw = ImageDraw.Draw(rim)
    rim_w = max(2, int(round(3 * scale)))
    r_draw.rounded_rectangle(
        [rim_w // 2, rim_w // 2, box - 1 - rim_w // 2, box - 1 - rim_w // 2],
        radius=max(1, radius - rim_w // 2),
        outline=(22, 22, 21, 34),
        width=rim_w,
    )
    tile = Image.alpha_composite(tile, rim)

    # Center double-ring mark inside tile (68% of squircle = 16% clear space per side)
    mark_dim = int(round(box * 0.68))
    mark_resized = mark_rgba.resize((mark_dim, mark_dim), Image.Resampling.LANCZOS)
    mx = (box - mark_dim) // 2
    my = (box - mark_dim) // 2
    tile.alpha_composite(mark_resized, (mx, my))

    canvas.alpha_composite(tile, (pad, pad))

    if canvas_size != work:
        canvas = canvas.resize((canvas_size, canvas_size), Image.Resampling.LANCZOS)
    return canvas


def build_rounded_tile(mark_rgba: Image.Image, size: int, radius_frac: float) -> Image.Image:
    """Crisp rounded-square or circular Ceramic Porcelain tile with Obsidian mark."""
    work = max(size, 512)
    mask = Image.new("L", (work, work), 0)
    m_draw = ImageDraw.Draw(mask)
    radius = int(round(work * radius_frac))
    m_draw.rounded_rectangle([0, 0, work - 1, work - 1], radius=radius, fill=255)

    out = Image.new("RGBA", (work, work), (0, 0, 0, 0))
    bg = Image.new("RGBA", (work, work), hex_to_rgba(PORCELAIN))
    out.paste(bg, (0, 0), mask)

    # Subtle edge outline for light-on-light contrast
    rim_w = max(2, int(round(work * 0.008)))
    rim = Image.new("RGBA", (work, work), (0, 0, 0, 0))
    r_draw = ImageDraw.Draw(rim)
    r_draw.rounded_rectangle(
        [rim_w // 2, rim_w // 2, work - 1 - rim_w // 2, work - 1 - rim_w // 2],
        radius=max(1, radius - rim_w // 2),
        outline=(22, 22, 21, 30),
        width=rim_w,
    )
    out = Image.alpha_composite(out, rim)

    mark_dim = int(round(work * 0.68))
    mark = mark_rgba.resize((mark_dim, mark_dim), Image.Resampling.LANCZOS)
    offset = (work - mark_dim) // 2
    out.alpha_composite(mark, (offset, offset))

    if size != work:
        out = out.resize((size, size), Image.Resampling.LANCZOS)
    return out


# ---------------------------------------------------------------------------
# Typography Helpers for Splash Screens
# ---------------------------------------------------------------------------
def load_inter_medium(size: int) -> ImageFont.FreeTypeFont:
    font = ImageFont.truetype(str(INTER_VAR_FONT), size=size)
    try:
        axes = font.get_variation_axes()
        # Inter variable axes are typically Optical Size (opsz) and Weight (wght)
        coords = []
        for ax in axes:
            name = ax.get("name", b"").decode("utf-8", "ignore").lower()
            if "weight" in name or name == "wght":
                coords.append(500)
            elif "optical" in name or name == "opsz":
                coords.append(max(ax["minimum"], min(ax["maximum"], 32)))
            else:
                coords.append(ax["default"])
        font.set_variation_by_axes(coords)
    except Exception:
        pass
    return font


def load_mono(size: int) -> ImageFont.FreeTypeFont:
    # Menlo.ttc index 0 = Regular, index 1 = Bold
    return ImageFont.truetype(str(MENLO_FONT), size=size, index=0)


def measure_tracked(draw: ImageDraw.ImageDraw, text: str, font: ImageFont.FreeTypeFont, tracking: float) -> tuple[float, float, float]:
    """Return (total_width, ascent_top, bottom) using per-glyph advance with tracking."""
    advances = [draw.textlength(ch, font=font) for ch in text]
    total_w = sum(advances) + tracking * max(len(text) - 1, 0)
    bbox = draw.textbbox((0, 0), text, font=font)
    return total_w, bbox[1], bbox[3]


def draw_tracked_centered(
    draw: ImageDraw.ImageDraw,
    center_x: float,
    top_y: float,
    text: str,
    font: ImageFont.FreeTypeFont,
    tracking: float,
    fill: tuple[int, int, int, int],
) -> float:
    total_w, bbox_top, bbox_bot = measure_tracked(draw, text, font, tracking)
    x = center_x - total_w * 0.5
    y = top_y - bbox_top
    for i, ch in enumerate(text):
        draw.text((x, y), ch, font=font, fill=fill)
        x += draw.textlength(ch, font=font) + (tracking if i < len(text) - 1 else 0.0)
    return top_y + (bbox_bot - bbox_top)


def build_splash(
    width: int,
    height: int,
    theme: str,
    mark_rgba: Image.Image,
    footer_margin_frac: float,
    out_path: Path,
) -> None:
    if theme == "dark":
        bg = OBSIDIAN
        fg = PORCELAIN
        muted = GRAPHITE_DARK_BG
    else:
        bg = PORCELAIN
        fg = OBSIDIAN
        muted = GRAPHITE

    # Render at 1x on RGB canvas with smooth alpha-composited mark & anti-aliased text
    canvas = Image.new("RGBA", (width, height), hex_to_rgba(bg))
    draw = ImageDraw.Draw(canvas)

    ref = min(width, height)
    is_portrait = height > width
    mark_sz = int(round(ref * (0.19 if is_portrait else 0.135)))
    word_sz = int(round(mark_sz * 0.50))
    foot_sz = max(11, int(round(ref * (0.0155 if is_portrait else 0.0105))))

    gap_mark_word = int(round(mark_sz * 0.26))
    gap_word_rule = int(round(mark_sz * 0.22))
    rule_w = max(28, int(round(mark_sz * 0.24)))
    rule_h = max(2, int(round(ref * 0.0018)))

    inter_font = load_inter_medium(word_sz)
    foot_font = load_mono(foot_sz)

    word_track = -0.035 * word_sz
    foot_track = 0.14 * foot_sz

    _, w_top, w_bot = measure_tracked(draw, "Loupe", inter_font, word_track)
    word_h = w_bot - w_top

    total_block_h = mark_sz + gap_mark_word + word_h + gap_word_rule + rule_h
    # Slight optical lift above mathematical center
    top_y = int(round((height - total_block_h) * 0.475))
    cx = width * 0.5

    # 1. Primary single-ring mark
    mark = mark_rgba.resize((mark_sz, mark_sz), Image.Resampling.LANCZOS)
    canvas.alpha_composite(mark, (int(round(cx - mark_sz * 0.5)), top_y))

    # 2. Wordmark ("Loupe", Inter Medium 500, -0.035em)
    y = top_y + mark_sz + gap_mark_word
    y = draw_tracked_centered(draw, cx, y, "Loupe", inter_font, word_track, hex_to_rgba(fg))

    # 3. Architectural Dermal Clay accent bar
    y += gap_word_rule
    x0 = int(round(cx - rule_w * 0.5))
    draw.rounded_rectangle(
        [x0, int(round(y)), x0 + rule_w, int(round(y + rule_h))],
        radius=max(1, rule_h // 2),
        fill=hex_to_rgba(DERMAL_CLAY),
    )

    # 4. Subtle bottom instrument caption
    footer_text = "OPTICAL SKIN INSTRUMENT"
    _, f_top, f_bot = measure_tracked(draw, footer_text, foot_font, foot_track)
    foot_y = height - int(round(height * footer_margin_frac)) - (f_bot - f_top)
    draw_tracked_centered(
        draw,
        cx,
        foot_y,
        footer_text,
        foot_font,
        foot_track,
        hex_to_rgba(muted, 200),
    )

    # Save opaque RGB PNG (no alpha channel for iOS/splash efficiency)
    canvas.convert("RGB").save(out_path, format="PNG", optimize=True)


def write_favicon_svg(geom_double: dict, out_path: Path) -> None:
    """Clean vector favicon using Obsidian double-ring badge on Ceramic Porcelain tile."""
    svg = """<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512" role="img" aria-label="Loupe">
  <rect x="8" y="8" width="496" height="496" rx="108" fill="#F5F4F0" stroke="#E3E1DC" stroke-width="16"/>
  <g transform="translate(76.8, 76.8) scale(0.70)" fill="none" stroke="#161615" stroke-width="19.5" stroke-linecap="round" stroke-linejoin="round">
    <circle cx="256" cy="256" r="240.00"/>
    <circle cx="256" cy="256" r="208.52" stroke-width="9.8"/>
    <circle cx="256" cy="256" r="39.71"/>
    <path d="M 256.00 122.62 C 318.43 122.62, 373.50 161.77, 392.53 199.45 C 333.13 210.76, 322.06 154.12, 256.00 154.12 C 189.94 154.12, 178.87 210.76, 119.47 199.45 C 138.50 161.77, 193.57 122.62, 256.00 122.62 Z"/>
    <path d="M 256.00 389.38 C 318.43 389.38, 373.50 350.23, 392.53 312.55 C 333.13 301.24, 322.06 357.88, 256.00 357.88 C 189.94 357.88, 178.87 301.24, 119.47 312.55 C 138.50 350.23, 193.57 389.38, 256.00 389.38 Z"/>
  </g>
</svg>
"""
    _ = geom_double  # geometry matches BRAND_DIR/loupe_logo_double_ring.svg
    out_path.write_text(svg, encoding="utf-8")


# ---------------------------------------------------------------------------
# Main Pipeline
# ---------------------------------------------------------------------------
def main() -> int:
    if not SVG_PRIMARY.exists() or not SVG_DOUBLE_RING.exists():
        print(f"ERROR: brand SVGs not found in {BRAND_DIR}", file=sys.stderr)
        return 1

    geom_single = parse_svg_primitives(SVG_PRIMARY)
    geom_double = parse_svg_primitives(SVG_DOUBLE_RING)

    ICONS_DIR.mkdir(parents=True, exist_ok=True)
    IOS_ICONS_DIR.mkdir(parents=True, exist_ok=True)
    ANDROID_ICONS_DIR.mkdir(parents=True, exist_ok=True)
    SPLASH_DIR.mkdir(parents=True, exist_ok=True)
    PUBLIC_DIR.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="loupe_brand_") as tmp:
        tmp_dir = Path(tmp)

        # 1. Batch-render razor-sharp vector masters via CoreGraphics
        jobs = [
            # Double-ring badge masters (app icons & favicons — light theme default: Obsidian on Porcelain)
            {
                "out": str(tmp_dir / "badge_1024_obsidian.png"),
                "size": 1024,
                "markFraction": 1.0,
                "strokeScale": 1.0,
                "bg": None,
                "stroke": OBSIDIAN,
                "geom": geom_double,
            },
            {
                "out": str(tmp_dir / "badge_small_32_obsidian.png"),
                "size": 256,
                "markFraction": 1.0,
                "strokeScale": 1.25,
                "bg": None,
                "stroke": OBSIDIAN,
                "geom": geom_double,
            },
            {
                "out": str(tmp_dir / "badge_small_16_obsidian.png"),
                "size": 256,
                "markFraction": 1.0,
                "strokeScale": 1.55,
                "bg": None,
                "stroke": OBSIDIAN,
                "geom": geom_double,
            },
            # Full-bleed opaque 1024 master (iOS, Windows Store, Tauri default icon.png)
            {
                "out": str(ICONS_DIR / "icon.png"),
                "size": 1024,
                "markFraction": 0.72,
                "strokeScale": 1.0,
                "bg": PORCELAIN,
                "stroke": OBSIDIAN,
                "geom": geom_double,
            },
            # Primary single-ring masters (splash screens & Android 12+ splash icon)
            {
                "out": str(tmp_dir / "single_1024_porcelain.png"),
                "size": 1024,
                "markFraction": 1.0,
                "strokeScale": 1.0,
                "bg": None,
                "stroke": PORCELAIN,
                "geom": geom_single,
            },
            {
                "out": str(tmp_dir / "single_1024_obsidian.png"),
                "size": 1024,
                "markFraction": 1.0,
                "strokeScale": 1.0,
                "bg": None,
                "stroke": OBSIDIAN,
                "geom": geom_single,
            },
            # Android 12+ splash screen icons (1152x1152, mark inside 768px inner circle)
            {
                "out": str(SPLASH_DIR / "android12-splash-icon-dark.png"),
                "size": 1152,
                "markFraction": 0.42,
                "strokeScale": 1.0,
                "bg": None,
                "stroke": PORCELAIN,
                "geom": geom_single,
            },
            {
                "out": str(SPLASH_DIR / "android12-splash-icon-light.png"),
                "size": 1152,
                "markFraction": 0.42,
                "strokeScale": 1.0,
                "bg": None,
                "stroke": OBSIDIAN,
                "geom": geom_single,
            },
        ]

        # Windows Store / MSIX opaque full-bleed square logos
        win_store_sizes = {
            "Square30x30Logo.png": 30,
            "Square44x44Logo.png": 44,
            "Square71x71Logo.png": 71,
            "Square89x89Logo.png": 89,
            "Square107x107Logo.png": 107,
            "Square142x142Logo.png": 142,
            "Square150x150Logo.png": 150,
            "Square284x284Logo.png": 284,
            "Square310x310Logo.png": 310,
            "StoreLogo.png": 50,
        }
        for name, sz in win_store_sizes.items():
            jobs.append(
                {
                    "out": str(ICONS_DIR / name),
                    "size": sz,
                    "markFraction": 0.72,
                    "strokeScale": stroke_boost_for_size(sz),
                    "bg": PORCELAIN,
                    "stroke": OBSIDIAN,
                    "geom": geom_double,
                }
            )

        print(f"Rendering {len(jobs)} CoreGraphics vector assets...")
        render_mark_batch(jobs, tmp_dir)

        badge_1024 = Image.open(tmp_dir / "badge_1024_obsidian.png").convert("RGBA")
        badge_32 = Image.open(tmp_dir / "badge_small_32_obsidian.png").convert("RGBA")
        badge_16 = Image.open(tmp_dir / "badge_small_16_obsidian.png").convert("RGBA")
        single_porcelain = Image.open(tmp_dir / "single_1024_porcelain.png").convert("RGBA")
        single_obsidian = Image.open(tmp_dir / "single_1024_obsidian.png").convert("RGBA")

        # Ensure icon.png is opaque RGB (zero alpha warnings anywhere)
        Image.open(ICONS_DIR / "icon.png").convert("RGB").save(
            ICONS_DIR / "icon.png", format="PNG", optimize=True
        )

        # 2. Desktop squircle PNGs + macOS icon.icns + Windows icon.ico
        squircle_1024 = build_desktop_squircle(badge_1024, 1024)
        for name, sz in [
            ("32x32.png", 32),
            ("64x64.png", 64),
            ("128x128.png", 128),
            ("128x128@2x.png", 256),
            ("512x512.png", 512),
        ]:
            src = badge_32 if sz <= 32 else badge_1024
            img = build_desktop_squircle(src, sz)
            img.save(ICONS_DIR / name, format="PNG", optimize=True)

        # macOS .iconset -> .icns
        iconset_dir = tmp_dir / "Loupe.iconset"
        iconset_dir.mkdir()
        mac_entries = [
            ("icon_16x16.png", 16, badge_16),
            ("icon_16x16@2x.png", 32, badge_32),
            ("icon_32x32.png", 32, badge_32),
            ("icon_32x32@2x.png", 64, badge_1024),
            ("icon_128x128.png", 128, badge_1024),
            ("icon_128x128@2x.png", 256, badge_1024),
            ("icon_256x256.png", 256, badge_1024),
            ("icon_256x256@2x.png", 512, badge_1024),
            ("icon_512x512.png", 512, badge_1024),
            ("icon_512x512@2x.png", 1024, badge_1024),
        ]
        for fname, sz, src_mark in mac_entries:
            out_img = squircle_1024 if sz == 1024 else build_desktop_squircle(src_mark, sz)
            out_img.save(iconset_dir / fname, format="PNG")
        icns_path = ICONS_DIR / "icon.icns"
        if icns_path.exists():
            icns_path.unlink()
        subprocess.run(["iconutil", "-c", "icns", str(iconset_dir), "-o", str(icns_path)], check=True)

        # Windows multi-size .ico
        ico_sizes = [16, 24, 32, 48, 64, 128, 256]
        ico_frames = []
        for sz in ico_sizes:
            src = badge_16 if sz <= 24 else (badge_32 if sz <= 32 else badge_1024)
            ico_frames.append(build_desktop_squircle(src, sz))
        ico_frames[-1].save(
            ICONS_DIR / "icon.ico",
            format="ICO",
            sizes=[(s, s) for s in ico_sizes],
            append_images=ico_frames[:-1],
        )

        # 3. iOS App Icons (opaque RGB, NO alpha channel per App Store requirement)
        ios_master = Image.open(ICONS_DIR / "icon.png").convert("RGB")
        ios_specs = [
            ("AppIcon-20x20@1x.png", 20),
            ("AppIcon-20x20@2x.png", 40),
            ("AppIcon-20x20@3x.png", 60),
            ("AppIcon-29x29@1x.png", 29),
            ("AppIcon-29x29@2x.png", 58),
            ("AppIcon-29x29@3x.png", 87),
            ("AppIcon-40x40@1x.png", 40),
            ("AppIcon-40x40@2x.png", 80),
            ("AppIcon-40x40@3x.png", 120),
            ("AppIcon-60x60@2x.png", 120),
            ("AppIcon-60x60@3x.png", 180),
            ("AppIcon-76x76@1x.png", 76),
            ("AppIcon-76x76@2x.png", 152),
            ("AppIcon-83.5x83.5@2x.png", 167),
            ("AppIcon-512@2x.png", 1024),
        ]
        for fname, sz in ios_specs:
            if sz == 1024:
                img = ios_master
            else:
                img = ios_master.resize((sz, sz), Image.Resampling.LANCZOS)
            img.save(IOS_ICONS_DIR / fname, format="PNG", optimize=True)

        # Keep the generated Xcode Asset Catalog in sync if `tauri ios init` has been run
        xcode_appicon = APP_DIR / "src-tauri" / "gen" / "apple" / "Assets.xcassets" / "AppIcon.appiconset"
        if xcode_appicon.is_dir():
            for fname, _ in ios_specs:
                shutil.copy2(IOS_ICONS_DIR / fname, xcode_appicon / fname)
            for base in ("AppIcon-20x20@2x", "AppIcon-29x29@2x", "AppIcon-40x40@2x"):
                if (xcode_appicon / f"{base}-1.png").exists():
                    shutil.copy2(IOS_ICONS_DIR / f"{base}.png", xcode_appicon / f"{base}-1.png")

        # 4. Android Launcher + Adaptive Icons
        android_densities = {
            "mipmap-mdpi": (48, 108),
            "mipmap-hdpi": (72, 162),
            "mipmap-xhdpi": (96, 216),
            "mipmap-xxhdpi": (144, 324),
            "mipmap-xxxhdpi": (192, 432),
        }
        for folder, (legacy_sz, adaptive_sz) in android_densities.items():
            d = ANDROID_ICONS_DIR / folder
            d.mkdir(parents=True, exist_ok=True)
            src = badge_32 if legacy_sz <= 48 else badge_1024

            build_rounded_tile(src, legacy_sz, 0.22).save(d / "ic_launcher.png", format="PNG", optimize=True)
            build_rounded_tile(src, legacy_sz, 0.50).save(d / "ic_launcher_round.png", format="PNG", optimize=True)

            # Adaptive foreground: 56% mark centered on transparent 108dp canvas (safe zone is 66/108 = 61%)
            fg = Image.new("RGBA", (adaptive_sz, adaptive_sz), (0, 0, 0, 0))
            fg_mark_sz = int(round(adaptive_sz * 0.54))
            fg_mark = badge_1024.resize((fg_mark_sz, fg_mark_sz), Image.Resampling.LANCZOS)
            off = (adaptive_sz - fg_mark_sz) // 2
            fg.alpha_composite(fg_mark, (off, off))
            fg.save(d / "ic_launcher_foreground.png", format="PNG", optimize=True)

            # Adaptive background: solid Ceramic Porcelain (light theme default)
            Image.new("RGB", (adaptive_sz, adaptive_sz), hex_to_rgb(PORCELAIN)).save(
                d / "ic_launcher_background.png", format="PNG", optimize=True
            )

        # 5. Web / WebView Public Icons
        write_favicon_svg(geom_double, PUBLIC_DIR / "favicon.svg")
        ios_master.resize((180, 180), Image.Resampling.LANCZOS).save(
            PUBLIC_DIR / "apple-touch-icon.png", format="PNG", optimize=True
        )

        # 6. Splash Screens (Dark = Optical Obsidian, Light = Ceramic Porcelain)
        splash_specs = [
            ("splash-desktop-dark.png", 1920, 1200, "dark", 0.055),
            ("splash-desktop-light.png", 1920, 1200, "light", 0.055),
            ("splash-ios-dark.png", 1290, 2796, "dark", 0.085),
            ("splash-ios-light.png", 1290, 2796, "light", 0.085),
            ("splash-ipad-dark.png", 2048, 2732, "dark", 0.065),
            ("splash-ipad-light.png", 2048, 2732, "light", 0.065),
            ("splash-android-dark.png", 1440, 3120, "dark", 0.085),
            ("splash-android-light.png", 1440, 3120, "light", 0.085),
        ]
        for fname, w, h, theme, foot_margin in splash_specs:
            mark = single_porcelain if theme == "dark" else single_obsidian
            build_splash(w, h, theme, mark, foot_margin, SPLASH_DIR / fname)

    print("Done! Generated:")
    print(f"  Desktop / Windows / macOS icons: {ICONS_DIR}")
    print(f"  iOS App Icons ({len(ios_specs)}):          {IOS_ICONS_DIR}")
    print(f"  Android Icons ({len(android_densities)} densities):    {ANDROID_ICONS_DIR}")
    print(f"  Splash Screens (10):             {SPLASH_DIR}")
    print(f"  Web/WebView icons (2):           {PUBLIC_DIR}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
