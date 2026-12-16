//! Minecraft player skins: the texture (64×64, or legacy 64×32), the 3D
//! player model built from it, and a small software renderer that draws the
//! model with egui meshes and maps the mouse back to skin pixels.
//!
//! Every skin pixel becomes one quad on the model, so painting happens
//! directly on the 3D model: no flat texture view is needed.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Pos2, Rect};
use serde::{Deserialize, Serialize};

pub const WIDTH: usize = 64;

// ------------------------------------------------------------------ image

/// RGBA skin pixels, 64 wide and 64 (modern) or 32 (legacy) high.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinImage {
    height: usize,
    px: Vec<[u8; 4]>,
}

impl SkinImage {
    pub fn new(legacy: bool) -> Self {
        let height = if legacy { 32 } else { 64 };
        Self {
            height,
            px: vec![[0, 0, 0, 0]; WIDTH * height],
        }
    }

    pub fn is_legacy(&self) -> bool {
        self.height == 32
    }

    pub fn in_bounds(&self, u: usize, v: usize) -> bool {
        u < WIDTH && v < self.height
    }

    pub fn get(&self, u: usize, v: usize) -> [u8; 4] {
        if self.in_bounds(u, v) {
            self.px[v * WIDTH + u]
        } else {
            [0, 0, 0, 0]
        }
    }

    pub fn set(&mut self, u: usize, v: usize, c: [u8; 4]) {
        if self.in_bounds(u, v) {
            self.px[v * WIDTH + u] = c;
        }
    }

    pub fn fill_rect(&mut self, u: usize, v: usize, w: usize, h: usize, c: [u8; 4]) {
        for y in v..v + h {
            for x in u..u + w {
                self.set(x, y, c);
            }
        }
    }

    pub fn decode_png(bytes: &[u8]) -> Result<Self, String> {
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .map_err(|e| format!("not a readable PNG: {e}"))?
            .to_rgba8();
        let (w, h) = img.dimensions();
        if w != 64 || (h != 64 && h != 32) {
            return Err(format!(
                "this image is {w}×{h}; skins must be 64×64 or legacy 64×32"
            ));
        }
        let px = img.pixels().map(|p| p.0).collect();
        Ok(Self {
            height: h as usize,
            px,
        })
    }

    pub fn encode_png(&self) -> Vec<u8> {
        let mut raw = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            raw.extend_from_slice(p);
        }
        let img = image::RgbaImage::from_raw(WIDTH as u32, self.height as u32, raw)
            .expect("buffer size matches");
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)
            .expect("PNG encoding to memory cannot fail");
        out.into_inner()
    }

    /// Legacy 64×32 → 64×64, the way Minecraft itself converts old skins:
    /// the left arm and leg get mirrored copies of the right ones and the
    /// new overlay areas stay empty.
    pub fn to_modern(&self) -> Self {
        if !self.is_legacy() {
            return self.clone();
        }
        let mut out = Self::new(false);
        out.px[..WIDTH * 32].copy_from_slice(&self.px);
        // (x, y, dx, dy, w, h), each row mirrored, as in Minecraft.
        const COPIES: [(usize, usize, isize, isize, usize, usize); 12] = [
            (4, 16, 16, 32, 4, 4),
            (8, 16, 16, 32, 4, 4),
            (0, 20, 24, 32, 4, 12),
            (4, 20, 16, 32, 4, 12),
            (8, 20, 8, 32, 4, 12),
            (12, 20, 16, 32, 4, 12),
            (44, 16, -8, 32, 4, 4),
            (48, 16, -8, 32, 4, 4),
            (40, 20, 0, 32, 4, 12),
            (44, 20, -8, 32, 4, 12),
            (48, 20, -16, 32, 4, 12),
            (52, 20, -8, 32, 4, 12),
        ];
        for (x, y, dx, dy, w, h) in COPIES {
            for j in 0..h {
                for i in 0..w {
                    let c = self.get(x + i, y + j);
                    let tx = (x as isize + dx) as usize + (w - 1 - i);
                    let ty = (y as isize + dy) as usize + j;
                    out.set(tx, ty, c);
                }
            }
        }
        out
    }

    /// 64×64 → legacy 64×32: keeps the top half. The left arm and leg, and
    /// the body/arm/leg overlays, are lost.
    pub fn to_legacy(&self) -> Self {
        if self.is_legacy() {
            return self.clone();
        }
        Self {
            height: 32,
            px: self.px[..WIDTH * 32].to_vec(),
        }
    }
}

/// Redraw the arms of a 64×64 skin for the other arm width (each face is
/// stretched or squeezed column by column). Everything else is copied.
pub fn convert_arms(img: &SkinImage, from: ArmModel, to: ArmModel) -> SkinImage {
    let img = img.to_modern();
    if from == to {
        return img;
    }
    let src = Model::new(false, from);
    let dst = Model::new(false, to);
    let is_arm = |p: BodyPart| matches!(p, BodyPart::RightArm | BodyPart::LeftArm);
    let mut out = img.clone();
    // clear the old arm areas first (both layouts share the same origins)
    for q in src.quads.iter().filter(|q| is_arm(q.part)) {
        out.set(q.u, q.v, [0, 0, 0, 0]);
    }
    for q in dst.quads.iter().filter(|q| is_arm(q.part)) {
        let Some(sf) = src
            .quads
            .iter()
            .find(|s| s.part == q.part && s.layer == q.layer && s.normal == q.normal)
            .map(|s| s.face)
        else {
            continue;
        };
        let i = q.u - q.face.u;
        let j = q.v - q.face.v;
        let si = (i * sf.w / q.face.w).min(sf.w - 1);
        let sj = (j * sf.h / q.face.h).min(sf.h - 1);
        out.set(q.u, q.v, img.get(sf.u + si, sf.v + sj));
    }
    out
}

// ------------------------------------------------------------------ model

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ArmModel {
    /// 4-pixel arms ("Steve" proportions).
    #[default]
    Classic,
    /// 3-pixel arms ("Alex" proportions). 64×64 skins only.
    Slim,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyPart {
    Head,
    Body,
    RightArm,
    LeftArm,
    RightLeg,
    LeftLeg,
}

impl BodyPart {
    pub const ALL: [BodyPart; 6] = [
        BodyPart::Head,
        BodyPart::Body,
        BodyPart::RightArm,
        BodyPart::LeftArm,
        BodyPart::RightLeg,
        BodyPart::LeftLeg,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BodyPart::Head => "Head",
            BodyPart::Body => "Body",
            BodyPart::RightArm => "Right arm",
            BodyPart::LeftArm => "Left arm",
            BodyPart::RightLeg => "Right leg",
            BodyPart::LeftLeg => "Left leg",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    Base,
    Overlay,
}

type V3 = [f32; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// A rectangle of the skin texture (one face of a box).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceRect {
    pub u: usize,
    pub v: usize,
    pub w: usize,
    pub h: usize,
}

impl FaceRect {
    pub fn contains(&self, u: usize, v: usize) -> bool {
        u >= self.u && u < self.u + self.w && v >= self.v && v < self.v + self.h
    }
}

/// One skin pixel on the model.
#[derive(Debug, Clone, Copy)]
pub struct Quad {
    /// Corners in model space (pixels; feet at y = 0, facing +z).
    pub corners: [V3; 4],
    pub normal: V3,
    pub center: V3,
    pub u: usize,
    pub v: usize,
    pub part: BodyPart,
    pub layer: Layer,
    pub face: FaceRect,
}

struct BoxDef {
    part: BodyPart,
    min: V3,
    size: [usize; 3],
    uv: (usize, usize),
    overlay_uv: Option<(usize, usize)>,
    inflate: f32,
    /// Mirror across x = 0 (legacy left limbs reuse the right-limb texture).
    mirror: bool,
    /// Cape: turned to face backwards and hanging a little away from the
    /// body at the bottom.
    cape: bool,
}

fn boxes(legacy: bool, arms: ArmModel) -> Vec<BoxDef> {
    let aw = if arms == ArmModel::Slim && !legacy { 3 } else { 4 };
    let awf = aw as f32;
    let mut v = vec![
        BoxDef {
            part: BodyPart::Head,
            min: [-4.0, 24.0, -4.0],
            size: [8, 8, 8],
            uv: (0, 0),
            overlay_uv: Some((32, 0)),
            inflate: 0.5,
            mirror: false,
            cape: false,
        },
        BoxDef {
            part: BodyPart::Body,
            min: [-4.0, 12.0, -2.0],
            size: [8, 12, 4],
            uv: (16, 16),
            overlay_uv: (!legacy).then_some((16, 32)),
            inflate: 0.25,
            mirror: false,
            cape: false,
        },
        BoxDef {
            part: BodyPart::RightArm,
            min: [-4.0 - awf, 12.0, -2.0],
            size: [aw, 12, 4],
            uv: (40, 16),
            overlay_uv: (!legacy).then_some((40, 32)),
            inflate: 0.25,
            mirror: false,
            cape: false,
        },
        BoxDef {
            part: BodyPart::RightLeg,
            min: [-4.0, 0.0, -2.0],
            size: [4, 12, 4],
            uv: (0, 16),
            overlay_uv: (!legacy).then_some((0, 32)),
            inflate: 0.25,
            mirror: false,
            cape: false,
        },
    ];
    if legacy {
        v.push(BoxDef {
            part: BodyPart::LeftArm,
            min: [-8.0, 12.0, -2.0],
            size: [4, 12, 4],
            uv: (40, 16),
            overlay_uv: None,
            inflate: 0.25,
            mirror: true,
            cape: false,
        });
        v.push(BoxDef {
            part: BodyPart::LeftLeg,
            min: [-4.0, 0.0, -2.0],
            size: [4, 12, 4],
            uv: (0, 16),
            overlay_uv: None,
            inflate: 0.25,
            mirror: true,
            cape: false,
        });
    } else {
        v.push(BoxDef {
            part: BodyPart::LeftArm,
            min: [4.0, 12.0, -2.0],
            size: [aw, 12, 4],
            uv: (32, 48),
            overlay_uv: Some((48, 48)),
            inflate: 0.25,
            mirror: false,
            cape: false,
        });
        v.push(BoxDef {
            part: BodyPart::LeftLeg,
            min: [0.0, 0.0, -2.0],
            size: [4, 12, 4],
            uv: (16, 48),
            overlay_uv: Some((0, 48)),
            inflate: 0.25,
            mirror: false,
            cape: false,
        });
    }
    v
}

/// Quads for one box with the standard Minecraft box unwrap.
fn box_quads(b: &BoxDef, uv: (usize, usize), layer: Layer, inflate: f32, out: &mut Vec<Quad>) {
    let [w, h, d] = b.size;
    let (u, v) = uv;
    let x0 = b.min[0] - inflate;
    let y0 = b.min[1] - inflate;
    let z0 = b.min[2] - inflate;
    let x1 = b.min[0] + w as f32 + inflate;
    let y1 = b.min[1] + h as f32 + inflate;
    let z1 = b.min[2] + d as f32 + inflate;
    let (dx, dy, dz) = (x1 - x0, y1 - y0, z1 - z0);
    // (origin = top-left as seen from outside, right span, down span, normal, rect)
    let faces: [(V3, V3, V3, V3, FaceRect); 6] = [
        // front (+z)
        ([x0, y1, z1], [dx, 0.0, 0.0], [0.0, -dy, 0.0], [0.0, 0.0, 1.0],
            FaceRect { u: u + d, v: v + d, w, h }),
        // back (-z)
        ([x1, y1, z0], [-dx, 0.0, 0.0], [0.0, -dy, 0.0], [0.0, 0.0, -1.0],
            FaceRect { u: u + 2 * d + w, v: v + d, w, h }),
        // right side of the character (-x)
        ([x0, y1, z0], [0.0, 0.0, dz], [0.0, -dy, 0.0], [-1.0, 0.0, 0.0],
            FaceRect { u, v: v + d, w: d, h }),
        // left side of the character (+x)
        ([x1, y1, z1], [0.0, 0.0, -dz], [0.0, -dy, 0.0], [1.0, 0.0, 0.0],
            FaceRect { u: u + d + w, v: v + d, w: d, h }),
        // top (+y)
        ([x0, y1, z0], [dx, 0.0, 0.0], [0.0, 0.0, dz], [0.0, 1.0, 0.0],
            FaceRect { u: u + d, v, w, h: d }),
        // bottom (-y)
        ([x0, y0, z1], [dx, 0.0, 0.0], [0.0, 0.0, -dz], [0.0, -1.0, 0.0],
            FaceRect { u: u + d + w, v, w, h: d }),
    ];
    for (origin, right, down, normal, rect) in faces {
        for j in 0..rect.h {
            for i in 0..rect.w {
                let at = |fi: f32, fj: f32| {
                    add(
                        origin,
                        add(scale(right, fi / rect.w as f32), scale(down, fj / rect.h as f32)),
                    )
                };
                let (fi, fj) = (i as f32, j as f32);
                let mut corners = [
                    at(fi, fj),
                    at(fi + 1.0, fj),
                    at(fi + 1.0, fj + 1.0),
                    at(fi, fj + 1.0),
                ];
                let mut n = normal;
                if b.mirror {
                    for c in &mut corners {
                        c[0] = -c[0];
                    }
                    n[0] = -n[0];
                }
                if b.cape {
                    // Turn 180° (the design side faces away from the back),
                    // then let the bottom swing out a little.
                    for c in &mut corners {
                        c[0] = -c[0];
                        c[2] = -c[2] - (CAPE_TOP - c[1]) * CAPE_SWING;
                    }
                    n[0] = -n[0];
                    n[2] = -n[2];
                }
                let center = scale(
                    add(add(corners[0], corners[1]), add(corners[2], corners[3])),
                    0.25,
                );
                out.push(Quad {
                    corners,
                    normal: n,
                    center,
                    u: rect.u + i,
                    v: rect.v + j,
                    part: b.part,
                    layer,
                    face: rect,
                });
            }
        }
    }
}

/// Height of the cape's top edge (the shoulders) in model pixels.
const CAPE_TOP: f32 = 24.0;
/// How far the cape leans back per pixel down.
const CAPE_SWING: f32 = 0.12;

/// Elytra: shoulder pivot (behind the back), droop and tilt, and how much
/// bigger than the texture the wings are drawn (the game uses 1).
const ELYTRA_PIVOT: V3 = [5.0, 24.0, -2.5];
const ELYTRA_SPREAD: f32 = 0.2618;
const ELYTRA_TILT: f32 = 0.2618;
const ELYTRA_INFLATE: f32 = 1.0;
const ELYTRA_LAYER_GAP: f32 = 2.6;

/// Cape texture size: 64×32 (the same as a legacy skin).
pub fn cape_image() -> SkinImage {
    SkinImage::new(true)
}

/// The cape's outer side (the design you see from behind) in the cape
/// texture.
pub const CAPE_OUTER: FaceRect = FaceRect { u: 1, v: 1, w: 10, h: 16 };
/// The side against the player's back.
pub const CAPE_INNER: FaceRect = FaceRect { u: 12, v: 1, w: 10, h: 16 };

/// Every skin pixel of the player model as a quad, plus a lookup for
/// left/right mirror painting.
pub struct Model {
    pub quads: Vec<Quad>,
    mirror: HashMap<(BodyPart, Layer, [i32; 3]), usize>,
    /// What the quads are (how poses move them).
    pub kind: ModelKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    Player,
    Cape,
    Elytra,
}

fn key(c: V3) -> [i32; 3] {
    [
        (c[0] * 8.0).round() as i32,
        (c[1] * 8.0).round() as i32,
        (c[2] * 8.0).round() as i32,
    ]
}

impl Model {
    pub fn new(legacy: bool, arms: ArmModel) -> Self {
        let mut quads = Vec::new();
        for b in boxes(legacy, arms) {
            box_quads(&b, b.uv, Layer::Base, 0.0, &mut quads);
            if let Some(ouv) = b.overlay_uv {
                box_quads(&b, ouv, Layer::Overlay, b.inflate, &mut quads);
            }
        }
        Self::from_quads(quads, ModelKind::Player)
    }

    fn from_quads(quads: Vec<Quad>, kind: ModelKind) -> Self {
        let mirror = quads
            .iter()
            .enumerate()
            .map(|(i, q)| ((q.part, q.layer, key(q.center)), i))
            .collect();
        Self { quads, mirror, kind }
    }

    /// Elytra (two 10×20×2 wings at texture 22,0) on the player's back,
    /// folded the way they hang when not gliding. Both wings use the same
    /// texture, the left one mirrored, as in game.
    pub fn elytra() -> Self {
        let b = BoxDef {
            part: BodyPart::Body,
            // local wing space: pivot at the origin, hanging down (-y),
            // reaching across the back (-x), thickness away from it (+z)
            min: [-10.0, -20.0, 0.0],
            size: [10, 20, 2],
            uv: (22, 0),
            overlay_uv: None,
            inflate: 0.0,
            mirror: false,
            cape: false,
        };
        let mut wing = Vec::new();
        box_quads(&b, b.uv, Layer::Base, ELYTRA_INFLATE, &mut wing);
        let (sz, cz) = ELYTRA_SPREAD.sin_cos();
        let (sx, cx) = ELYTRA_TILT.sin_cos();
        // Rotate around z (tips droop outward), then x (bottom away from
        // the back), then put the pivot on the shoulder, behind the body.
        let place = |p: V3, is_normal: bool| -> V3 {
            let (x, y) = (p[0] * cz - p[1] * sz, p[0] * sz + p[1] * cz);
            let (y, z) = (y * cx + p[2] * sx, -y * sx + p[2] * cx);
            if is_normal {
                [x, y, -z]
            } else {
                [x + ELYTRA_PIVOT[0], y + ELYTRA_PIVOT[1], ELYTRA_PIVOT[2] - z]
            }
        };
        let mut quads = Vec::with_capacity(wing.len() * 2);
        for q in &wing {
            let mut r = *q;
            r.corners = q.corners.map(|c| place(c, false));
            r.normal = place(q.normal, true);
            r.center = place(q.center, false);
            // the other wing: mirrored across x = 0, same texture
            // (a little further back, so the overlapping wings don't flicker)
            let mut l = r;
            for c in &mut l.corners {
                c[0] = -c[0];
                c[2] -= ELYTRA_LAYER_GAP;
            }
            l.normal[0] = -l.normal[0];
            l.center[0] = -l.center[0];
            l.center[2] -= ELYTRA_LAYER_GAP;
            quads.push(r);
            quads.push(l);
        }
        Self::from_quads(quads, ModelKind::Elytra)
    }

    /// A cape (10×16×1 at texture 0,0) hanging from the shoulders of the
    /// player model, behind the body.
    pub fn cape() -> Self {
        let b = BoxDef {
            part: BodyPart::Body,
            // before the 180° turn: x -5..5, z 2..3 -> after: z -3..-2
            min: [-5.0, CAPE_TOP - 16.0, 2.1],
            size: [10, 16, 1],
            uv: (0, 0),
            overlay_uv: None,
            inflate: 0.0,
            mirror: false,
            cape: true,
        };
        let mut quads = Vec::new();
        box_quads(&b, b.uv, Layer::Base, 0.0, &mut quads);
        Self::from_quads(quads, ModelKind::Cape)
    }

    /// The quad on the other side of the model (x mirrored), if any.
    pub fn mirrored(&self, q: &Quad) -> Option<&Quad> {
        let c = [-q.center[0], q.center[1], q.center[2]];
        let part = match q.part {
            BodyPart::RightArm => BodyPart::LeftArm,
            BodyPart::LeftArm => BodyPart::RightArm,
            BodyPart::RightLeg => BodyPart::LeftLeg,
            BodyPart::LeftLeg => BodyPart::RightLeg,
            p => p,
        };
        self.mirror
            .get(&(part, q.layer, key(c)))
            .map(|&i| &self.quads[i])
    }
}

/// Minecraft hides a legacy hat layer that has no transparent pixel at all
/// (old skins often filled it with solid colour).
pub fn legacy_hat_hidden(img: &SkinImage) -> bool {
    if !img.is_legacy() {
        return false;
    }
    for v in 0..16 {
        for u in 32..64 {
            if img.get(u, v)[3] < 128 {
                return false;
            }
        }
    }
    true
}

// ----------------------------------------------------------------- render

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    /// Rotation around the vertical axis, radians.
    pub yaw: f32,
    /// Tilt, radians (positive looks from above).
    pub pitch: f32,
    /// Distance from the model's centre, in model pixels.
    pub distance: f32,
    /// Vertical look-at point (model pixels).
    pub target_y: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.55,
            pitch: 0.25,
            distance: 58.0,
            target_y: 16.0,
        }
    }
}

pub struct RenderOptions {
    pub show_base: bool,
    pub show_overlay: bool,
    pub parts: [bool; 6],
    /// Push the parts apart (model pixels) to reach hidden sides.
    pub spread: f32,
    /// Draw invisible overlay pixels as a faint shell (overlay painting).
    pub ghost_overlay: bool,
    pub grid: bool,
    /// Texel to outline (u, v, layer).
    pub highlight: Vec<(usize, usize, Layer)>,
    pub background: Option<Color32>,
    /// Animation and its clock (seconds).
    pub pose: Pose,
    pub time: f32,
}

/// Preview animations for the player model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pose {
    #[default]
    Still,
    Walk,
    Run,
    Wave,
    Sit,
}

impl Pose {
    pub const ALL: [Pose; 5] = [Pose::Still, Pose::Walk, Pose::Run, Pose::Wave, Pose::Sit];

    pub fn label(self) -> &'static str {
        match self {
            Pose::Still => "Still",
            Pose::Walk => "Walk",
            Pose::Run => "Run",
            Pose::Wave => "Wave",
            Pose::Sit => "Sit",
        }
    }

    /// Does it move (needs repainting)?
    pub fn animated(self) -> bool {
        !matches!(self, Pose::Still | Pose::Sit)
    }
}

/// A turn of a body part around a joint: (pivot, x, y, z angles).
type Turn = (V3, f32, f32, f32);

fn turn(p: V3, (pivot, rx, ry, rz): Turn) -> V3 {
    let v = [p[0] - pivot[0], p[1] - pivot[1], p[2] - pivot[2]];
    add(turn_dir(v, rx, ry, rz), pivot)
}

/// Rotate a direction: around x, then y, then z.
fn turn_dir(v: V3, rx: f32, ry: f32, rz: f32) -> V3 {
    let (sx, cx) = rx.sin_cos();
    let v = [v[0], v[1] * cx - v[2] * sx, v[1] * sx + v[2] * cx];
    let (sy, cy) = ry.sin_cos();
    let v = [v[0] * cy + v[2] * sy, v[1], -v[0] * sy + v[2] * cy];
    let (sz, cz) = rz.sin_cos();
    [v[0] * cz - v[1] * sz, v[0] * sz + v[1] * cz, v[2]]
}

/// The turns that put `part` of a `kind` model in `pose` at time `t`, in
/// the order they apply (the part's own joint first, then the body's lean).
pub fn pose_turns(kind: ModelKind, part: BodyPart, pose: Pose, t: f32) -> Vec<Turn> {
    const HIP_R: V3 = [-2.0, 12.0, 0.0];
    const HIP_L: V3 = [2.0, 12.0, 0.0];
    const SHOULDER_R: V3 = [-5.0, 22.0, 0.0];
    const SHOULDER_L: V3 = [5.0, 22.0, 0.0];
    const NECK: V3 = [0.0, 24.0, 0.0];
    const WAIST: V3 = [0.0, 12.0, 0.0];
    const CAPE_TOP_BACK: V3 = [0.0, 24.0, -2.1];
    let (speed, swing, lean) = match pose {
        Pose::Walk => (6.0, 0.6, 0.0),
        Pose::Run => (11.0, 1.05, 0.28),
        _ => (0.0, 0.0, 0.0),
    };
    let s = (t * speed).sin();
    let mut out: Vec<Turn> = Vec::new();
    match kind {
        ModelKind::Cape => {
            // swings out behind the player as they move
            let lift = match pose {
                Pose::Walk => 0.3 + 0.08 * (t * speed * 2.0).sin(),
                Pose::Run => 0.75 + 0.12 * (t * speed * 2.0).sin(),
                Pose::Wave => 0.06 + 0.03 * (t * 2.0).sin(),
                _ => 0.0,
            };
            if lift != 0.0 {
                out.push((CAPE_TOP_BACK, lift, 0.0, 0.0));
            }
        }
        ModelKind::Elytra => {}
        ModelKind::Player => match (pose, part) {
            (Pose::Walk | Pose::Run, BodyPart::RightLeg) => out.push((HIP_R, -swing * s, 0.0, 0.0)),
            (Pose::Walk | Pose::Run, BodyPart::LeftLeg) => out.push((HIP_L, swing * s, 0.0, 0.0)),
            (Pose::Walk | Pose::Run, BodyPart::RightArm) => out.push((SHOULDER_R, swing * s, 0.0, 0.05)),
            (Pose::Walk | Pose::Run, BodyPart::LeftArm) => out.push((SHOULDER_L, -swing * s, 0.0, -0.05)),
            (Pose::Run, BodyPart::Head) => out.push((NECK, -lean * 0.6, 0.0, 0.0)),
            (Pose::Wave, BodyPart::RightArm) => out.push((SHOULDER_R, 0.0, 0.0, -2.6 + 0.35 * (t * 7.0).sin())),
            (Pose::Wave, BodyPart::Head) => out.push((NECK, 0.0, 0.0, -0.12)),
            (Pose::Sit, BodyPart::RightLeg) => out.push((HIP_R, -1.4, 0.18, 0.0)),
            (Pose::Sit, BodyPart::LeftLeg) => out.push((HIP_L, -1.4, -0.18, 0.0)),
            (Pose::Sit, BodyPart::RightArm) => out.push((SHOULDER_R, -0.6, 0.0, 0.0)),
            (Pose::Sit, BodyPart::LeftArm) => out.push((SHOULDER_L, -0.6, 0.0, 0.0)),
            _ => {}
        },
    }
    // Running leans the upper body (and whatever hangs from it) forward.
    let upper = !matches!(part, BodyPart::RightLeg | BodyPart::LeftLeg) || kind != ModelKind::Player;
    if lean != 0.0 && upper {
        out.push((WAIST, lean, 0.0, 0.0));
    }
    out
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            show_base: true,
            show_overlay: true,
            parts: [true; 6],
            spread: 0.0,
            ghost_overlay: false,
            grid: false,
            highlight: Vec::new(),
            background: None,
            pose: Pose::Still,
            time: 0.0,
        }
    }
}

/// A quad as drawn on screen, front-most last.
#[derive(Debug, Clone, Copy)]
pub struct Drawn {
    /// Index of the model in the scene ([`render_scene`]); 0 for [`render`].
    pub model: usize,
    pub quad: usize,
    pub pts: [Pos2; 4],
    /// Hidden overlay pixel drawn as a ghost (hit only when painting overlay).
    pub ghost: bool,
}

fn offset(part: BodyPart, spread: f32) -> V3 {
    match part {
        BodyPart::Head => [0.0, spread * 0.6, 0.0],
        BodyPart::Body => [0.0, 0.0, 0.0],
        BodyPart::RightArm => [-spread, 0.0, 0.0],
        BodyPart::LeftArm => [spread, 0.0, 0.0],
        BodyPart::RightLeg => [-spread * 0.5, -spread * 0.6, 0.0],
        BodyPart::LeftLeg => [spread * 0.5, -spread * 0.6, 0.0],
    }
}

/// Draw the model into `rect`. Returns the drawn quads, back to front, for
/// picking with [`pick`].
pub fn render(
    painter: &egui::Painter,
    rect: Rect,
    model: &Model,
    img: &SkinImage,
    cam: &Camera,
    opts: &RenderOptions,
) -> Vec<Drawn> {
    render_scene(painter, rect, &[(model, img)], cam, opts)
}

/// Draw several textured models together (depth sorted as one), e.g. a
/// cape and the player wearing it. Only the first model can be picked and
/// highlighted.
pub fn render_scene(
    painter: &egui::Painter,
    rect: Rect,
    scene: &[(&Model, &SkinImage)],
    cam: &Camera,
    opts: &RenderOptions,
) -> Vec<Drawn> {
    if let Some(bg) = opts.background {
        painter.rect_filled(rect, 8.0, bg);
    }
    let (sy, cy) = cam.yaw.sin_cos();
    let (sp, cp) = cam.pitch.sin_cos();
    let view = |p: V3| -> V3 {
        let x = p[0];
        let y = p[1] - cam.target_y;
        let z = p[2];
        // yaw around y
        let x1 = x * cy + z * sy;
        let z1 = -x * sy + z * cy;
        // pitch around x
        let y2 = y * cp - z1 * sp;
        let z2 = y * sp + z1 * cp;
        [x1, y2, z2]
    };
    let rot = |n: V3| -> V3 {
        let x1 = n[0] * cy + n[2] * sy;
        let z1 = -n[0] * sy + n[2] * cy;
        [x1, n[1] * cp - z1 * sp, n[1] * sp + z1 * cp]
    };
    let focal = rect.height().min(rect.width() * 1.6) * 1.55;
    let center = rect.center();
    let project = |v: V3| -> Pos2 {
        let depth = (cam.distance - v[2]).max(1.0);
        Pos2::new(
            center.x + v[0] / depth * focal,
            center.y - v[1] / depth * focal,
        )
    };
    let light = {
        let l = [0.35f32, 0.55, 0.75];
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        [l[0] / n, l[1] / n, l[2] / n]
    };

    struct Item {
        depth: f32,
        model: usize,
        idx: usize,
        pts: [Pos2; 4],
        color: Color32,
        ghost: bool,
    }
    let mut items: Vec<Item> = Vec::new();
    for (mi, (model, img)) in scene.iter().enumerate() {
    let hide_hat = legacy_hat_hidden(img);
    for (idx, q) in model.quads.iter().enumerate() {
        if !opts.parts[q.part.index()] {
            continue;
        }
        let shown = match q.layer {
            Layer::Base => opts.show_base,
            Layer::Overlay => opts.show_overlay && !(hide_hat && q.part == BodyPart::Head),
        };
        if !shown && !(q.layer == Layer::Overlay && opts.ghost_overlay) {
            continue;
        }
        let off = offset(q.part, opts.spread);
        let turns = pose_turns(model.kind, q.part, opts.pose, opts.time);
        let posed = |mut p: V3| {
            for t in &turns {
                p = turn(p, *t);
            }
            p
        };
        let mut normal = q.normal;
        for (_, rx, ry, rz) in &turns {
            normal = turn_dir(normal, *rx, *ry, *rz);
        }
        let c = view(add(posed(q.center), off));
        let n = rot(normal);
        // back-face culling: the camera sits at (0, 0, distance)
        let to_cam = [-c[0], -c[1], cam.distance - c[2]];
        if n[0] * to_cam[0] + n[1] * to_cam[1] + n[2] * to_cam[2] <= 0.0 {
            continue;
        }
        let mut px = img.get(q.u, q.v);
        let mut ghost = false;
        match q.layer {
            // The game draws the base layer fully opaque.
            Layer::Base => px[3] = 255,
            Layer::Overlay => {
                if !shown || px[3] == 0 {
                    if !opts.ghost_overlay {
                        continue;
                    }
                    ghost = true;
                }
            }
        }
        let lambert = (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.0);
        let shade = 0.62 + 0.38 * lambert;
        let color = if ghost {
            Color32::from_rgba_unmultiplied(255, 255, 255, 14)
        } else {
            Color32::from_rgba_unmultiplied(
                (px[0] as f32 * shade) as u8,
                (px[1] as f32 * shade) as u8,
                (px[2] as f32 * shade) as u8,
                px[3],
            )
        };
        let pts = q.corners.map(|p| project(view(add(posed(p), off))));
        items.push(Item {
            depth: cam.distance - c[2],
            model: mi,
            idx,
            pts,
            color,
            ghost,
        });
    }
    }
    // painter's algorithm: far first
    items.sort_by(|a, b| b.depth.total_cmp(&a.depth));

    let mut mesh = egui::Mesh::default();
    for it in &items {
        let base = mesh.vertices.len() as u32;
        for p in it.pts {
            mesh.colored_vertex(p, it.color);
        }
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    let clip = painter.with_clip_rect(rect);
    clip.add(egui::Shape::mesh(mesh));

    if opts.grid {
        let stroke = egui::Stroke::new(0.6_f32, Color32::from_black_alpha(70));
        let mut shapes = Vec::with_capacity(items.len());
        for it in items.iter().filter(|i| !i.ghost) {
            shapes.push(egui::Shape::closed_line(it.pts.to_vec(), stroke));
        }
        clip.extend(shapes);
    }
    if !opts.highlight.is_empty() {
        for it in items.iter().filter(|i| i.model == 0) {
            let q = &scene[0].0.quads[it.idx];
            if opts.highlight.iter().any(|&(u, v, l)| q.u == u && q.v == v && q.layer == l) {
                clip.add(egui::Shape::closed_line(
                    it.pts.to_vec(),
                    egui::Stroke::new(2.0_f32, Color32::WHITE),
                ));
                clip.add(egui::Shape::closed_line(
                    it.pts.to_vec(),
                    egui::Stroke::new(1.0_f32, Color32::BLACK),
                ));
            }
        }
    }
    items
        .into_iter()
        .map(|i| Drawn {
            model: i.model,
            quad: i.idx,
            pts: i.pts,
            ghost: i.ghost,
        })
        .collect()
}

fn in_triangle(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
    let cross = |o: Pos2, a: Pos2, b: Pos2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let d1 = cross(a, b, p);
    let d2 = cross(b, c, p);
    let d3 = cross(c, a, p);
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

/// The front-most quad under `pos`. `layer` restricts the hit to one
/// layer; ghosts (invisible overlay pixels) only count for the overlay.
pub fn pick(drawn: &[Drawn], model: &Model, pos: Pos2, layer: Option<Layer>) -> Option<usize> {
    drawn.iter().rev().filter(|d| d.model == 0).find_map(|d| {
        let q = &model.quads[d.quad];
        if let Some(l) = layer {
            if q.layer != l {
                return None;
            }
        } else if d.ghost {
            return None;
        }
        let [a, b, c, e] = d.pts;
        (in_triangle(pos, a, b, c) || in_triangle(pos, a, c, e)).then_some(d.quad)
    })
}

// -------------------------------------------------------------- templates

/// A plain starter character (original, procedurally drawn).
pub fn starter(legacy: bool, arms: ArmModel) -> SkinImage {
    let mut img = SkinImage::new(legacy);
    let skin = [219, 172, 132, 255];
    let hair = [92, 58, 33, 255];
    let shirt = [52, 120, 196, 255];
    let pants = [58, 62, 84, 255];
    let shoes = [40, 40, 44, 255];
    let model = Model::new(legacy, arms);
    for q in model.quads.iter().filter(|q| q.layer == Layer::Base) {
        let local_y = q.v - q.face.v; // row within the face
        let top = q.normal[1] > 0.5;
        let bottom = q.normal[1] < -0.5;
        let back = q.normal[2] < -0.5;
        let c = match q.part {
            BodyPart::Head if top || (!bottom && local_y < 2) || (back && local_y < 6) => hair,
            BodyPart::Head => skin,
            BodyPart::Body => shirt,
            BodyPart::RightArm | BodyPart::LeftArm if top || (!bottom && local_y < 4) => shirt,
            BodyPart::RightArm | BodyPart::LeftArm => skin,
            BodyPart::RightLeg | BodyPart::LeftLeg if bottom || (!top && local_y >= 10) => shoes,
            BodyPart::RightLeg | BodyPart::LeftLeg => pants,
        };
        img.set(q.u, q.v, c);
    }
    // face: eyes and mouth on the head front (8..16, 8..16)
    let white = [240, 240, 240, 255];
    let eye = [60, 90, 160, 255];
    img.set(9, 12, white);
    img.set(10, 12, eye);
    img.set(13, 12, eye);
    img.set(14, 12, white);
    img.fill_rect(11, 14, 2, 1, [150, 92, 80, 255]);
    img
}

/// Light grey base, empty overlay.
pub fn blank(legacy: bool, arms: ArmModel) -> SkinImage {
    let mut img = SkinImage::new(legacy);
    let model = Model::new(legacy, arms);
    for q in model.quads.iter().filter(|q| q.layer == Layer::Base) {
        img.set(q.u, q.v, [200, 200, 200, 255]);
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_texel_counts() {
        // modern classic: every base/overlay pixel of the layout once
        let m = Model::new(false, ArmModel::Classic);
        let base = m.quads.iter().filter(|q| q.layer == Layer::Base).count();
        let over = m.quads.iter().filter(|q| q.layer == Layer::Overlay).count();
        // head 8x8x8 = 384, body 8x12x4 = 352, limbs 4x12x4 = 224 each
        assert_eq!(base, 384 + 352 + 4 * 224);
        assert_eq!(over, base);
        // all base texels distinct
        let mut seen = std::collections::HashSet::new();
        for q in &m.quads {
            assert!(seen.insert((q.u, q.v)), "duplicate texel {},{}", q.u, q.v);
            assert!(q.u < 64 && q.v < 64);
        }
        // slim arms: 3x12x4 = 192
        let s = Model::new(false, ArmModel::Slim);
        let base = s.quads.iter().filter(|q| q.layer == Layer::Base).count();
        assert_eq!(base, 384 + 352 + 2 * 192 + 2 * 224);
    }

    #[test]
    fn legacy_model_stays_in_top_half() {
        let m = Model::new(true, ArmModel::Slim);
        assert!(m.quads.iter().all(|q| q.v < 32));
        // legacy is always classic width
        let arm = m
            .quads
            .iter()
            .filter(|q| q.part == BodyPart::RightArm)
            .count();
        assert_eq!(arm, 224);
        // only the head has an overlay
        assert!(m
            .quads
            .iter()
            .filter(|q| q.layer == Layer::Overlay)
            .all(|q| q.part == BodyPart::Head));
    }

    /// The legacy model (mirrored limbs) must look exactly like the same
    /// skin converted to 64×64, the way Minecraft converts it.
    #[test]
    fn legacy_conversion_matches_mirrored_model() {
        let mut img = SkinImage::new(true);
        for v in 0..32 {
            for u in 0..64 {
                img.set(u, v, [u as u8 * 4, v as u8 * 8, (u * 7 + v * 3) as u8, 255]);
            }
        }
        let modern = img.to_modern();
        let lm = Model::new(true, ArmModel::Classic);
        let mm = Model::new(false, ArmModel::Classic);
        let mut by_pos = HashMap::new();
        for q in mm.quads.iter().filter(|q| q.layer == Layer::Base) {
            by_pos.insert((q.part, key(q.center)), modern.get(q.u, q.v));
        }
        let mut checked = 0;
        for q in lm.quads.iter().filter(|q| q.layer == Layer::Base) {
            let want = by_pos.get(&(q.part, key(q.center))).expect("same geometry");
            assert_eq!(
                img.get(q.u, q.v),
                *want,
                "{:?} texel {},{}",
                q.part,
                q.u,
                q.v
            );
            checked += 1;
        }
        assert_eq!(checked, 384 + 352 + 4 * 224);
    }

    #[test]
    fn png_round_trip_and_sizes() {
        for legacy in [false, true] {
            let img = starter(legacy, ArmModel::Classic);
            let png = img.encode_png();
            let back = SkinImage::decode_png(&png).unwrap();
            assert_eq!(back, img);
            assert_eq!(back.is_legacy(), legacy);
        }
        let big = image::RgbaImage::new(128, 128);
        let mut out = std::io::Cursor::new(Vec::new());
        big.write_to(&mut out, image::ImageFormat::Png).unwrap();
        assert!(SkinImage::decode_png(out.get_ref()).is_err());
    }

    #[test]
    fn mirror_lookup() {
        let m = Model::new(false, ArmModel::Classic);
        // head front, left eye column 9 mirrors to column 14
        let q = m
            .quads
            .iter()
            .find(|q| q.layer == Layer::Base && q.u == 9 && q.v == 12)
            .unwrap();
        let mq = m.mirrored(q).unwrap();
        assert_eq!((mq.u, mq.v), (14, 12));
        // right arm front mirrors to the left arm front
        let q = m
            .quads
            .iter()
            .find(|q| q.layer == Layer::Base && q.u == 44 && q.v == 20)
            .unwrap();
        let mq = m.mirrored(q).unwrap();
        assert_eq!(mq.part, BodyPart::LeftArm);
    }

    #[test]
    fn arm_conversion() {
        let classic = starter(false, ArmModel::Classic);
        let slim = convert_arms(&classic, ArmModel::Classic, ArmModel::Slim);
        // slim layout leaves the outer columns empty
        assert_eq!(crate::views::skins::guess_arms(&slim), ArmModel::Slim);
        // body and head untouched
        assert_eq!(slim.get(10, 12), classic.get(10, 12));
        assert_eq!(slim.get(20, 22), classic.get(20, 22));
        let back = convert_arms(&slim, ArmModel::Slim, ArmModel::Classic);
        assert_eq!(crate::views::skins::guess_arms(&back), ArmModel::Classic);
        // arm front top-left pixel survives the round trip
        assert_eq!(back.get(44, 20), classic.get(44, 20));
    }

    #[test]
    fn to_legacy_crops() {
        let img = starter(false, ArmModel::Classic);
        let l = img.to_legacy();
        assert!(l.is_legacy());
        assert_eq!(l.get(10, 12), img.get(10, 12));
    }

    #[test]
    fn legacy_hat_hack() {
        let mut img = SkinImage::new(true);
        assert!(!legacy_hat_hidden(&img));
        img.fill_rect(32, 0, 32, 16, [0, 0, 0, 255]);
        assert!(legacy_hat_hidden(&img));
        assert!(!legacy_hat_hidden(&img.to_modern()));
    }
}
