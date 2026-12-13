// Pure-Rust analytical SDF icon renderer, unified two-tone palettes, and multi-size `.ico` encoder.
//
// This module has zero external crate or Win32 dependencies so it can be used both by `wincommon`
// at runtime and `include!`d by `build_version.rs` at build time.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppIcon {
    DisplayController,
    LightSwitcher,
    SpecialCharsComposer,
    NoRoundedCorners,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconGlyph {
    Sliders,
    Sun,
    Moon,
    Compose,
    ComposeActive,
    ComposeDisabled,
    SharpCorners,
    SharpCornersDisabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSurface {
    DarkTaskbar,
    LightTaskbar,
    AppExecutable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconColors {
    pub primary: (u8, u8, u8),
    pub accent: (u8, u8, u8),
}

pub const EXE_ICON_SIZES: &[u32] = &[16, 24, 32, 48, 64, 128];

pub const fn app_icon_glyph(app: AppIcon) -> IconGlyph {
    match app {
        AppIcon::DisplayController => IconGlyph::Sliders,
        AppIcon::LightSwitcher => IconGlyph::Sun,
        AppIcon::SpecialCharsComposer => IconGlyph::Compose,
        AppIcon::NoRoundedCorners => IconGlyph::SharpCorners,
    }
}

pub const fn palette_for(glyph: IconGlyph, surface: IconSurface) -> IconColors {
    match glyph {
        IconGlyph::Sliders => match surface {
            IconSurface::DarkTaskbar => IconColors {
                primary: (236, 240, 246),
                accent: (245, 184, 65),
            },
            IconSurface::LightTaskbar => IconColors {
                primary: (36, 42, 52),
                accent: (214, 134, 0),
            },
            IconSurface::AppExecutable => IconColors {
                primary: (104, 118, 140),
                accent: (235, 162, 24),
            },
        },
        IconGlyph::Sun => match surface {
            IconSurface::DarkTaskbar => IconColors {
                primary: (236, 240, 246),
                accent: (245, 184, 65),
            },
            IconSurface::LightTaskbar => IconColors {
                primary: (36, 42, 52),
                accent: (214, 134, 0),
            },
            IconSurface::AppExecutable => IconColors {
                primary: (104, 118, 140),
                accent: (235, 162, 24),
            },
        },
        IconGlyph::Moon => match surface {
            IconSurface::DarkTaskbar => IconColors {
                primary: (236, 240, 246),
                accent: (112, 168, 255),
            },
            IconSurface::LightTaskbar => IconColors {
                primary: (36, 42, 52),
                accent: (42, 112, 224),
            },
            IconSurface::AppExecutable => IconColors {
                primary: (104, 118, 140),
                accent: (64, 142, 240),
            },
        },
        IconGlyph::Compose => match surface {
            IconSurface::DarkTaskbar => IconColors {
                primary: (236, 240, 246),
                accent: (72, 206, 178),
            },
            IconSurface::LightTaskbar => IconColors {
                primary: (36, 42, 52),
                accent: (16, 148, 124),
            },
            IconSurface::AppExecutable => IconColors {
                primary: (104, 118, 140),
                accent: (32, 174, 148),
            },
        },
        IconGlyph::ComposeActive => match surface {
            IconSurface::DarkTaskbar => IconColors {
                primary: (245, 184, 65),
                accent: (255, 228, 136),
            },
            IconSurface::LightTaskbar => IconColors {
                primary: (214, 134, 0),
                accent: (242, 166, 20),
            },
            IconSurface::AppExecutable => IconColors {
                primary: (235, 162, 24),
                accent: (252, 208, 92),
            },
        },
        IconGlyph::ComposeDisabled | IconGlyph::SharpCornersDisabled => match surface {
            IconSurface::DarkTaskbar => IconColors {
                primary: (128, 134, 146),
                accent: (100, 106, 116),
            },
            IconSurface::LightTaskbar => IconColors {
                primary: (138, 144, 156),
                accent: (158, 164, 174),
            },
            IconSurface::AppExecutable => IconColors {
                primary: (104, 118, 140),
                accent: (124, 130, 140),
            },
        },
        IconGlyph::SharpCorners => match surface {
            IconSurface::DarkTaskbar => IconColors {
                primary: (236, 240, 246),
                accent: (92, 168, 255),
            },
            IconSurface::LightTaskbar => IconColors {
                primary: (36, 42, 52),
                accent: (28, 118, 224),
            },
            IconSurface::AppExecutable => IconColors {
                primary: (104, 118, 140),
                accent: (56, 142, 242),
            },
        },
    }
}

#[inline]
fn aa_cov(d: f32, pixel_unit: f32) -> f32 {
    let t = (0.5 - d / pixel_unit).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn over(dst: &mut [f32; 4], rgb: (u8, u8, u8), cov: f32) {
    let sa = cov.clamp(0.0, 1.0);
    if sa <= 0.0 {
        return;
    }
    let da = dst[3];
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        *dst = [0.0; 4];
        return;
    }
    let sr = rgb.0 as f32 / 255.0;
    let sg = rgb.1 as f32 / 255.0;
    let sb = rgb.2 as f32 / 255.0;
    let inv = 1.0 - sa;
    dst[0] = (sr * sa + dst[0] * da * inv) / out_a;
    dst[1] = (sg * sa + dst[1] * da * inv) / out_a;
    dst[2] = (sb * sa + dst[2] * da * inv) / out_a;
    dst[3] = out_a;
}

#[inline]
fn erase(dst: &mut [f32; 4], cov: f32) {
    let ea = cov.clamp(0.0, 1.0);
    dst[3] *= 1.0 - ea;
    if dst[3] <= 0.0 {
        *dst = [0.0; 4];
    }
}

#[inline]
fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    (px - cx).hypot(py - cy) - r
}

#[inline]
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pax - bax * h).hypot(pay - bay * h) - r
}

#[inline]
fn sd_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32) -> f32 {
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0)
}

#[inline]
fn sd_arc_c(
    px: f32,
    py: f32,
    cx: f32,
    cy: f32,
    radius: f32,
    half_thick: f32,
    gap_half_angle: f32,
) -> f32 {
    let dx = px - cx;
    let ay = (py - cy).abs();
    let angle = ay.atan2(dx);
    if angle >= gap_half_angle {
        (dx.hypot(ay) - radius).abs() - half_thick
    } else {
        let ex = radius * gap_half_angle.cos();
        let ey = radius * gap_half_angle.sin();
        (dx - ex).hypot(ay - ey) - half_thick
    }
}

#[inline]
fn apply_disabled_slash(
    dst: &mut [f32; 4],
    px: f32,
    py: f32,
    pixel_unit: f32,
    color: (u8, u8, u8),
) {
    let d_cut = sd_segment(px, py, 2.2, 13.8, 13.8, 2.2, 1.50);
    erase(dst, aa_cov(d_cut, pixel_unit));
    let d_line = sd_segment(px, py, 2.2, 13.8, 13.8, 2.2, 0.78);
    over(dst, color, aa_cov(d_line, pixel_unit));
}

fn sample_glyph_pixel(
    glyph: IconGlyph,
    colors: IconColors,
    px: f32,
    py: f32,
    pixel_unit: f32,
) -> [f32; 4] {
    let mut dst = [0.0f32; 4];

    match glyph {
        IconGlyph::Sliders => {
            let d_t1 = sd_segment(px, py, 2.0, 3.5, 14.0, 3.5, 0.78);
            let d_t2 = sd_segment(px, py, 2.0, 8.0, 14.0, 8.0, 0.78);
            let d_t3 = sd_segment(px, py, 2.0, 12.5, 14.0, 12.5, 0.78);
            let d_tracks = d_t1.min(d_t2).min(d_t3);
            over(&mut dst, colors.primary, aa_cov(d_tracks, pixel_unit));

            let d_k1_cut = sd_circle(px, py, 5.4, 3.5, 2.40);
            let d_k2_cut = sd_circle(px, py, 10.8, 8.0, 2.40);
            let d_k3_cut = sd_circle(px, py, 6.6, 12.5, 2.40);
            let d_cut = d_k1_cut.min(d_k2_cut).min(d_k3_cut);
            erase(&mut dst, aa_cov(d_cut, pixel_unit));

            let d_k1 = sd_circle(px, py, 5.4, 3.5, 1.85);
            let d_k2 = sd_circle(px, py, 10.8, 8.0, 1.85);
            let d_k3 = sd_circle(px, py, 6.6, 12.5, 1.85);
            let d_knobs = d_k1.min(d_k2).min(d_k3);
            over(&mut dst, colors.accent, aa_cov(d_knobs, pixel_unit));
        }
        IconGlyph::Sun => {
            let mut d_rays = f32::INFINITY;
            for k in 0..8 {
                let angle = (k as f32) * std::f32::consts::FRAC_PI_4;
                let (sin_a, cos_a) = angle.sin_cos();
                let ax = 8.0 + 4.95 * cos_a;
                let ay = 8.0 + 4.95 * sin_a;
                let bx = 8.0 + 6.00 * cos_a;
                let by = 8.0 + 6.00 * sin_a;
                d_rays = d_rays.min(sd_segment(px, py, ax, ay, bx, by, 0.76));
            }
            over(&mut dst, colors.primary, aa_cov(d_rays, pixel_unit));

            let d_core = sd_circle(px, py, 8.0, 8.0, 3.35);
            over(&mut dst, colors.accent, aa_cov(d_core, pixel_unit));
        }
        IconGlyph::Moon => {
            let d_outer = sd_circle(px, py, 7.4, 8.2, 5.8);
            let d_inner = sd_circle(px, py, 10.3, 5.9, 4.7);
            let d_crescent = d_outer.max(-d_inner);
            over(&mut dst, colors.primary, aa_cov(d_crescent, pixel_unit));

            let d_star_h = sd_segment(px, py, 10.7, 4.3, 12.9, 4.3, 0.52);
            let d_star_v = sd_segment(px, py, 11.8, 3.2, 11.8, 5.4, 0.52);
            let d_dot = sd_circle(px, py, 13.3, 7.6, 0.85);
            let d_accent = d_star_h.min(d_star_v).min(d_dot);
            over(&mut dst, colors.accent, aa_cov(d_accent, pixel_unit));
        }
        IconGlyph::Compose | IconGlyph::ComposeActive | IconGlyph::ComposeDisabled => {
            let d_c = sd_arc_c(px, py, 8.1, 9.7, 4.0, 0.88, 44.0_f32.to_radians());
            over(&mut dst, colors.primary, aa_cov(d_c, pixel_unit));

            let d_d1 = sd_circle(px, py, 5.8, 2.75, 1.25);
            let d_d2 = sd_circle(px, py, 10.4, 2.75, 1.25);
            over(&mut dst, colors.accent, aa_cov(d_d1.min(d_d2), pixel_unit));

            if glyph == IconGlyph::ComposeDisabled {
                apply_disabled_slash(&mut dst, px, py, pixel_unit, colors.primary);
            }
        }
        IconGlyph::SharpCorners | IconGlyph::SharpCornersDisabled => {
            // 4 crisp 90-degree L-brackets around [1.5, 14.5] x [1.5, 14.5],
            // arm length 4.3, stroke thickness 1.70.
            let t = 1.70_f32;
            let len = 4.30_f32;
            let min_edge = 1.50_f32;
            let max_edge = 14.50_f32;
            let hx = len * 0.5;
            let hy = t * 0.5;

            let d_tl = sd_box(px, py, min_edge + hx, min_edge + hy, hx, hy).min(sd_box(
                px,
                py,
                min_edge + hy,
                min_edge + hx,
                hy,
                hx,
            ));
            let d_tr = sd_box(px, py, max_edge - hx, min_edge + hy, hx, hy).min(sd_box(
                px,
                py,
                max_edge - hy,
                min_edge + hx,
                hy,
                hx,
            ));
            let d_bl = sd_box(px, py, min_edge + hx, max_edge - hy, hx, hy).min(sd_box(
                px,
                py,
                min_edge + hy,
                max_edge - hx,
                hy,
                hx,
            ));
            let d_br = sd_box(px, py, max_edge - hx, max_edge - hy, hx, hy).min(sd_box(
                px,
                py,
                max_edge - hy,
                max_edge - hx,
                hy,
                hx,
            ));
            let d_brackets = d_tl.min(d_tr).min(d_bl).min(d_br);
            over(&mut dst, colors.primary, aa_cov(d_brackets, pixel_unit));

            let d_center = sd_box(px, py, 8.0, 8.0, 2.2, 2.2);
            over(&mut dst, colors.accent, aa_cov(d_center, pixel_unit));

            if glyph == IconGlyph::SharpCornersDisabled {
                apply_disabled_slash(&mut dst, px, py, pixel_unit, colors.primary);
            }
        }
    }

    dst
}

/// Renders `glyph` on `surface` into a top-down `size x size` straight-alpha RGBA buffer.
pub fn render_rgba(glyph: IconGlyph, surface: IconSurface, size: u32) -> Vec<u8> {
    assert!(size > 0, "icon size must be positive");
    let colors = palette_for(glyph, surface);
    let pixel_unit = 16.0 / size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];

    for y in 0..size {
        let py = (y as f32 + 0.5) * pixel_unit;
        for x in 0..size {
            let px = (x as f32 + 0.5) * pixel_unit;
            let px_rgba = sample_glyph_pixel(glyph, colors, px, py, pixel_unit);
            let idx = ((y * size + x) * 4) as usize;
            out[idx] = (px_rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 1] = (px_rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 2] = (px_rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            out[idx + 3] = (px_rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    out
}

/// Encodes `glyph` at all requested `sizes` as a multi-resolution Windows `.ico` file
/// containing 32-bit BGRA DIB images and 1-bpp DWORD-aligned AND masks.
pub fn encode_ico(glyph: IconGlyph, surface: IconSurface, sizes: &[u32]) -> Vec<u8> {
    assert!(!sizes.is_empty(), "ICO requires at least one size");
    let count = sizes.len() as u16;
    let mut dibs: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

    for &s in sizes {
        let rgba = render_rgba(glyph, surface, s);
        let xor_bytes = (s * s * 4) as usize;
        let and_stride = (s.div_ceil(32) * 4) as usize;
        let and_bytes = and_stride * (s as usize);
        let mut dib = Vec::with_capacity(40 + xor_bytes + and_bytes);

        // BITMAPINFOHEADER (40 bytes)
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(s as i32).to_le_bytes());
        dib.extend_from_slice(&((s * 2) as i32).to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib.extend_from_slice(&((xor_bytes + and_bytes) as u32).to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());

        // Bottom-up XOR pixels (straight BGRA)
        for y in (0..s).rev() {
            for x in 0..s {
                let src = ((y * s + x) * 4) as usize;
                dib.push(rgba[src + 2]);
                dib.push(rgba[src + 1]);
                dib.push(rgba[src]);
                dib.push(rgba[src + 3]);
            }
        }

        // Bottom-up 1-bpp DWORD-aligned AND mask (1 = transparent where alpha == 0)
        for y in (0..s).rev() {
            let row_start = dib.len();
            dib.resize(row_start + and_stride, 0);
            for x in 0..s {
                let src = ((y * s + x) * 4) as usize;
                if rgba[src + 3] == 0 {
                    let byte_idx = row_start + (x / 8) as usize;
                    dib[byte_idx] |= 1u8 << (7 - (x % 8));
                }
            }
        }

        dibs.push((s, dib));
    }

    let header_size = 6usize + (sizes.len() * 16);
    let total_size = header_size + dibs.iter().map(|(_, d)| d.len()).sum::<usize>();
    let mut ico = Vec::with_capacity(total_size);

    // ICONDIR (6 bytes)
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    ico.extend_from_slice(&count.to_le_bytes());

    let mut offset = header_size as u32;
    for (s, dib) in &dibs {
        let dim = if *s >= 256 { 0u8 } else { *s as u8 };
        ico.push(dim); // bWidth
        ico.push(dim); // bHeight
        ico.push(0); // bColorCount
        ico.push(0); // bReserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        ico.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes()); // dwBytesInRes
        ico.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset
        offset += dib.len() as u32;
    }

    for (_, dib) in dibs {
        ico.extend_from_slice(&dib);
    }

    ico
}
