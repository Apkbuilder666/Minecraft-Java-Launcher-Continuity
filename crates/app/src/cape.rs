//! Capes: the 64×32 cape texture, ten ready-made designs drawn in code
//! (originals, no copied art), and filling in the elytra part of the
//! texture from the cape's design.
//!
//! Cape texture layout (the standard one): the cape is a 10×16×1 box at
//! 0,0, so its outer side (seen from behind the player) is the 10×16 area
//! at 1,1 and the side against the back is at 12,1. The elytra is a
//! 10×20×2 box at 22,0.

use crate::skin::{self, FaceRect, SkinImage, CAPE_INNER, CAPE_OUTER};

type Rgba = [u8; 4];

const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    [r, g, b, 255]
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2]), 255]
}

fn shade(c: Rgba, f: f32) -> Rgba {
    let s = |x: u8| (x as f32 * f).clamp(0.0, 255.0) as u8;
    [s(c[0]), s(c[1]), s(c[2]), 255]
}

/// A small fixed hash for "random" speckles that look the same every time.
fn hash(x: usize, y: usize, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

fn face_fill(img: &mut SkinImage, f: FaceRect, c: Rgba) {
    img.fill_rect(f.u, f.v, f.w, f.h, c);
}

/// Build a cape from a design function for the 10×16 outer side
/// (`x` 0..10 left to right as seen from behind, `y` 0..16 top to bottom).
/// The edges and the inner side get darker colours of the design.
pub fn from_design(design: impl Fn(usize, usize) -> Rgba) -> SkinImage {
    let mut img = skin::cape_image();
    for y in 0..CAPE_OUTER.h {
        for x in 0..CAPE_OUTER.w {
            img.set(CAPE_OUTER.u + x, CAPE_OUTER.v + y, design(x, y));
        }
    }
    finish_edges(&mut img);
    fill_elytra(&mut img);
    img
}

/// Inner side, edges, top and bottom from the outer side's colours.
pub fn finish_edges(img: &mut SkinImage) {
    let o = CAPE_OUTER;
    let mut inner = [0u32; 3];
    for y in 0..o.h {
        for x in 0..o.w {
            let c = img.get(o.u + x, o.v + y);
            for i in 0..3 {
                inner[i] += c[i] as u32;
            }
        }
    }
    let n = (o.w * o.h) as u32;
    let avg = rgb((inner[0] / n) as u8, (inner[1] / n) as u8, (inner[2] / n) as u8);
    face_fill(img, CAPE_INNER, shade(avg, 0.55));
    for y in 0..o.h {
        // sides: the outer edge column, a bit darker
        let l = img.get(o.u, o.v + y);
        let r = img.get(o.u + o.w - 1, o.v + y);
        img.set(0, o.v + y, shade(l, 0.8));
        img.set(o.u + o.w, o.v + y, shade(r, 0.8));
    }
    for x in 0..o.w {
        img.set(o.u + x, 0, shade(img.get(o.u + x, o.v), 0.85)); // top
        img.set(11 + x, 0, shade(img.get(o.u + x, o.v + o.h - 1), 0.7)); // bottom
    }
}

/// Elytra faces in the cape texture: (front, back, right, left, top, bottom).
const ELYTRA_FRONT: FaceRect = FaceRect { u: 24, v: 2, w: 10, h: 20 };
const ELYTRA_BACK: FaceRect = FaceRect { u: 36, v: 2, w: 10, h: 20 };
const ELYTRA_EDGES: [FaceRect; 4] = [
    FaceRect { u: 22, v: 2, w: 2, h: 20 },
    FaceRect { u: 34, v: 2, w: 2, h: 20 },
    FaceRect { u: 24, v: 0, w: 10, h: 2 },
    FaceRect { u: 34, v: 0, w: 10, h: 2 },
];

/// Paint the elytra part of the texture with the cape's design (stretched
/// to the wing's 10×20), as the game shows elytra in the cape's colours.
pub fn fill_elytra(img: &mut SkinImage) {
    let o = CAPE_OUTER;
    let src = |x: usize, y: usize| img.get(o.u + x, o.v + (y * o.h / ELYTRA_FRONT.h).min(o.h - 1));
    let mut px = Vec::new();
    for y in 0..ELYTRA_FRONT.h {
        for x in 0..ELYTRA_FRONT.w {
            px.push((x, y, src(x, y), src(ELYTRA_FRONT.w - 1 - x, y)));
        }
    }
    let edge = shade(img.get(o.u, o.v + o.h / 2), 0.7);
    for (x, y, front, back) in px {
        img.set(ELYTRA_FRONT.u + x, ELYTRA_FRONT.v + y, front);
        img.set(ELYTRA_BACK.u + x, ELYTRA_BACK.v + y, shade(back, 0.85));
    }
    for f in ELYTRA_EDGES {
        face_fill(img, f, edge);
    }
}

/// A plain cape to start painting on.
pub fn blank() -> SkinImage {
    from_design(|_, _| rgb(200, 200, 200))
}

/// The ten built-in designs: `(name, texture)`.
pub fn templates() -> Vec<(&'static str, SkinImage)> {
    let gold = rgb(240, 190, 50);
    vec![
        ("Crimson", from_design(|x, y| {
            let red = rgb(170, 25, 35);
            if y == 0 {
                gold
            } else if x == 0 || x == 9 || y == 15 {
                shade(red, 0.7)
            } else {
                shade(red, 1.0 - y as f32 * 0.015)
            }
        })),
        ("Ocean Waves", from_design(|x, y| {
            let deep = rgb(15, 50, 120);
            let light = rgb(60, 150, 220);
            let base = mix(light, deep, y as f32 / 15.0);
            let wave = ((x as f32 * 0.9 + y as f32 * 1.7).sin() * 1.5).round() as i32;
            if (y as i32 + wave) % 4 == 0 {
                mix(base, rgb(220, 240, 255), 0.55)
            } else {
                base
            }
        })),
        ("Creeper", from_design(|x, y| {
            let greens = [rgb(80, 170, 70), rgb(95, 190, 80), rgb(65, 145, 60), rgb(110, 200, 95)];
            let face = [
                (2, 4), (3, 4), (6, 4), (7, 4),
                (2, 5), (3, 5), (6, 5), (7, 5),
                (4, 7), (5, 7),
                (3, 8), (4, 8), (5, 8), (6, 8),
                (3, 9), (4, 9), (5, 9), (6, 9),
                (3, 10), (6, 10),
            ];
            if face.contains(&(x, y)) {
                rgb(20, 30, 20)
            } else {
                greens[(hash(x, y, 1) % 4) as usize]
            }
        })),
        ("Royal", from_design(|x, y| {
            let purple = rgb(90, 30, 140);
            // a small crown, three points on a band
            let crown = (y == 5 && matches!(x, 2 | 4 | 5 | 7)) || ((6..=7).contains(&y) && (2..=7).contains(&x));
            if x == 0 || x == 9 || y == 0 || y == 15 || crown {
                gold
            } else if (x + y) % 5 == 0 && y > 9 {
                shade(purple, 1.25)
            } else {
                purple
            }
        })),
        ("Starry Night", from_design(|x, y| {
            let sky = mix(rgb(10, 15, 45), rgb(35, 30, 90), y as f32 / 15.0);
            match hash(x, y, 7) % 23 {
                0 => rgb(255, 250, 210),
                1 => rgb(170, 190, 255),
                _ => sky,
            }
        })),
        ("Flame", from_design(|x, y| {
            let tongue = (hash(x, 0, 3) % 5) as usize + 5; // flame top per column
            let t = y as f32 / 15.0;
            if y + 1 < 16 - tongue {
                mix(rgb(40, 10, 10), rgb(90, 20, 15), t)
            } else {
                let heat = (y + tongue) as f32 / 26.0;
                mix(rgb(220, 60, 20), rgb(255, 220, 60), heat)
            }
        })),
        ("Checkerboard", from_design(|x, y| {
            if (x / 2 + y / 2) % 2 == 0 {
                rgb(240, 240, 240)
            } else {
                rgb(25, 25, 25)
            }
        })),
        ("Rainbow", from_design(|_, y| {
            const BANDS: [Rgba; 6] = [
                rgb(220, 40, 40),
                rgb(245, 140, 30),
                rgb(245, 220, 50),
                rgb(70, 180, 70),
                rgb(50, 110, 220),
                rgb(130, 60, 190),
            ];
            BANDS[(y * BANDS.len() / 16).min(BANDS.len() - 1)]
        })),
        ("Ender", from_design(|x, y| {
            let black = rgb(18, 12, 24);
            if (y == 5) && (x == 2 || x == 3 || x == 6 || x == 7) {
                rgb(220, 120, 250)
            } else {
                match hash(x, y, 11) % 13 {
                    0 => rgb(150, 60, 200),
                    1 => rgb(90, 30, 130),
                    _ => black,
                }
            }
        })),
        ("Emerald", from_design(|x, y| {
            let dark = rgb(20, 110, 60);
            let dx = (x as f32 - 4.5).abs();
            let dy = (y as f32 - 7.5).abs();
            let d = dx / 4.5 + dy / 6.5;
            if d < 0.55 {
                rgb(120, 240, 160)
            } else if d < 1.0 {
                rgb(40, 190, 100)
            } else if x == 0 || x == 9 {
                shade(dark, 0.8)
            } else {
                dark
            }
        })),
    ]
}

/// Read a cape PNG: 64×32 (current) or 22×17 (old capes, placed at 0,0).
pub fn decode(bytes: &[u8]) -> Result<SkinImage, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("not a PNG image: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if (w, h) != (64, 32) && (w, h) != (22, 17) {
        return Err(format!("capes are 64×32 pixels (this image is {w}×{h})"));
    }
    let mut out = skin::cape_image();
    for y in 0..h as usize {
        for x in 0..w as usize {
            out.set(x, y, rgba.get_pixel(x as u32, y as u32).0);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_distinct_templates() {
        let t = templates();
        assert_eq!(t.len(), 10);
        let names: std::collections::HashSet<_> = t.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), 10);
        for (name, img) in &t {
            assert!(img.is_legacy(), "{name}: 64×32");
            let o = CAPE_OUTER;
            for y in 0..o.h {
                for x in 0..o.w {
                    assert_eq!(img.get(o.u + x, o.v + y)[3], 255, "{name}: outer side is opaque");
                }
            }
            assert_eq!(img.get(CAPE_INNER.u, CAPE_INNER.v)[3], 255, "{name}: inner side");
            assert_eq!(img.get(ELYTRA_FRONT.u, ELYTRA_FRONT.v)[3], 255, "{name}: elytra");
        }
        for (i, (a, ia)) in t.iter().enumerate() {
            for (b, ib) in &t[i + 1..] {
                assert_ne!(ia, ib, "{a} and {b} look the same");
            }
        }
    }

    #[test]
    fn png_round_trip_and_old_size() {
        let (_, img) = templates().remove(2);
        let png = img.encode_png();
        assert_eq!(decode(&png).unwrap(), img);
        let mut old = image::RgbaImage::new(22, 17);
        old.put_pixel(1, 1, image::Rgba([10, 20, 30, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(old)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(decode(&bytes).unwrap().get(1, 1), [10, 20, 30, 255]);
        let skin64 = skin::starter(false, skin::ArmModel::Classic).encode_png();
        assert!(decode(&skin64).is_err(), "a 64×64 skin is not a cape");
    }

    #[test]
    fn poses_move_the_right_parts() {
        use skin::{pose_turns, BodyPart, ModelKind, Pose};
        let apply = |p: [f32; 3], turns: &[([f32; 3], f32, f32, f32)]| {
            let mut v = p;
            for (pivot, rx, ry, rz) in turns {
                let d = [v[0] - pivot[0], v[1] - pivot[1], v[2] - pivot[2]];
                let (sx, cx) = rx.sin_cos();
                let d = [d[0], d[1] * cx - d[2] * sx, d[1] * sx + d[2] * cx];
                let (sy, cy) = ry.sin_cos();
                let d = [d[0] * cy + d[2] * sy, d[1], -d[0] * sy + d[2] * cy];
                let (sz, cz) = rz.sin_cos();
                let d = [d[0] * cz - d[1] * sz, d[0] * sz + d[1] * cz, d[2]];
                v = [d[0] + pivot[0], d[1] + pivot[1], d[2] + pivot[2]];
            }
            v
        };
        // Still: nothing moves.
        assert!(pose_turns(ModelKind::Player, BodyPart::RightLeg, Pose::Still, 1.0).is_empty());
        // Sit: the foot (bottom of the leg) ends up in front, near hip height.
        let foot = apply([-2.0, 0.0, 0.0], &pose_turns(ModelKind::Player, BodyPart::RightLeg, Pose::Sit, 0.0));
        assert!(foot[2] > 10.0 && foot[1] > 8.0, "{foot:?}");
        // Wave: the right hand goes above the head, on the right (-x).
        let hand = apply([-6.0, 12.0, 0.0], &pose_turns(ModelKind::Player, BodyPart::RightArm, Pose::Wave, 0.0));
        assert!(hand[1] > 28.0 && hand[0] < -6.0, "{hand:?}");
        // Walk: the legs swing opposite ways.
        let t = 0.26; // sin(6t) > 0
        let r = apply([-2.0, 0.0, 0.0], &pose_turns(ModelKind::Player, BodyPart::RightLeg, Pose::Walk, t));
        let l = apply([2.0, 0.0, 0.0], &pose_turns(ModelKind::Player, BodyPart::LeftLeg, Pose::Walk, t));
        assert!(r[2] > 1.0 && l[2] < -1.0, "{r:?} {l:?}");
        // Run: the cape's bottom lifts out behind.
        let hem = apply([0.0, 8.0, -3.0], &pose_turns(ModelKind::Cape, BodyPart::Body, Pose::Run, 0.0));
        assert!(hem[2] < -8.0 && hem[1] > 8.0, "{hem:?}");
    }

    #[test]
    fn elytra_model_uses_the_elytra_texture() {
        let m = skin::Model::elytra();
        // two wings, each a 10×20×2 box
        assert_eq!(m.quads.len(), 2 * 2 * (10 * 20 + 10 * 2 + 20 * 2));
        assert!(m.quads.iter().all(|q| q.u >= 22 && q.u < 46 && q.v < 22));
        // behind the player, hanging from the shoulders
        let front = m.quads.iter().map(|q| q.center[2]).fold(f32::MIN, f32::max);
        assert!(front < -1.0, "{front}");
        let top = m.quads.iter().map(|q| q.center[1]).fold(f32::MIN, f32::max);
        assert!((22.0..=27.0).contains(&top), "{top}");
    }

    #[test]
    fn cape_model_hangs_behind_the_body() {
        let m = skin::Model::cape();
        assert_eq!(m.quads.len(), 2 * (10 * 16 + 10 + 16), "10×16×1 box");
        // The design side faces backwards (-z) and sits behind the body (z < -2).
        let outer: Vec<_> = m.quads.iter().filter(|q| CAPE_OUTER.contains(q.u, q.v) && q.face == CAPE_OUTER).collect();
        assert_eq!(outer.len(), 160);
        assert!(outer.iter().all(|q| q.normal[2] < 0.0 && q.center[2] < -2.0));
        // Top edge at the shoulders.
        let top = m.quads.iter().map(|q| q.center[1]).fold(f32::MIN, f32::max);
        assert!((23.0..=24.5).contains(&top), "{top}");
    }
}
