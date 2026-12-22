use crate::ground;
use eframe::egui::{self, Color32 as Color, Mesh, Pos2, Rect, Vec2, epaint::Vertex, pos2, vec2};
use std::f32::consts::PI;

pub const SPOTS: [(f32, f32); 10] = [
    (-15., -3.),
    (-11.5, -9.),
    (-9.5, 8.),
    (-6., 1.5),
    (-2.5, 8.5),
    (-2., -11.),
    (3.5, -0.5),
    (6.5, 8.),
    (10., -3.5),
    (11.3, 5.5),
];
const AMBIENT: [(f32, f32, [u8; 3], f32); 5] = [
    (-18., -8., [76, 59, 216], 10.),
    (2., -5., [22, 179, 184], 9.),
    (15., -7., [138, 60, 255], 10.),
    (10., 8., [90, 47, 208], 9.),
    (-9., 8., [45, 85, 255], 9.),
];
const NX: usize = 120;
const NZ: usize = 72;
const COUNT: usize = NX * NZ;

pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.,
            pitch: 0.60,
            zoom: 1.,
        }
    }
}
pub struct Projection {
    center: Pos2,
    focal: f32,
    cos_y: f32,
    sin_y: f32,
    cos_p: f32,
    sin_p: f32,
}
impl Camera {
    pub fn project(&self, rect: Rect) -> Projection {
        let (sin_y, cos_y) = self.yaw.sin_cos();
        let (sin_p, cos_p) = self.pitch.sin_cos();
        Projection {
            center: rect.center() + vec2(0., rect.height() * 0.025),
            focal: rect.height().min(rect.width() / 1.8) * 1.54 * self.zoom,
            cos_y,
            sin_y,
            cos_p,
            sin_p,
        }
    }
}
impl Projection {
    fn point(&self, x: f32, y: f32, z: f32) -> Pos2 {
        let z = z + 0.5;
        let depth = self.sin_y * x + self.cos_y * z;
        let scale = self.focal / (31.8 - self.cos_p * depth - self.sin_p * y).max(4.);
        self.center
            + vec2(
                self.cos_y * x - self.sin_y * z,
                self.sin_p * depth - self.cos_p * y,
            ) * scale
    }
    pub fn node(&self, i: usize) -> Pos2 {
        let (x, z) = SPOTS[i];
        self.point(x, ground(x, z) + 0.25, z)
    }
    pub fn arc(&self, a: usize, b: usize, t: f32) -> Pos2 {
        let (x, z) = SPOTS[a];
        let (dx, dz) = SPOTS[b];
        let u = x + (dx - x) * t;
        let v = z + (dz - z) * t;
        self.point(u, ground(u, v) + 0.25 + 0.35 * (PI * t).sin(), v)
    }
}

struct Point {
    x: f32,
    y: f32,
    z: f32,
    ambient: [f32; 3],
    strength: f32,
    tint: Color,
}
pub struct Scene {
    points: Vec<Point>,
    projected: Vec<Pos2>,
    previous: Option<[Option<Color>; 10]>,
    texture: egui::TextureHandle,
}
fn additive(c: Color, intensity: f32) -> Color {
    Color::from_rgb_additive(
        (f32::from(c.r()) * intensity) as u8,
        (f32::from(c.g()) * intensity) as u8,
        (f32::from(c.b()) * intensity) as u8,
    )
}

impl Scene {
    pub fn new(ctx: &egui::Context) -> Self {
        // A fixed seed keeps the terrain stable across navigation and screenshots.
        let mut seed = 71811u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16777216. - 0.5
        };
        let mut points = Vec::with_capacity(COUNT);
        for j in 0..NZ {
            for i in 0..NX {
                let x = -27. + 54. * i as f32 / (NX - 1) as f32 + noise() * 0.30;
                let z = -18. + 32. * j as f32 / (NZ - 1) as f32 + noise() * 0.30;
                let y = ground(x, z) + noise() * 0.12;
                let h = ((y + 1.2) / 4.6).clamp(0., 1.);
                let depth =
                    ((z + 18.) / 9.).clamp(0., 1.) * (0.6 + 0.4 * ((z + 9.) / 14.).clamp(0., 1.));
                let mut ambient = [0.07, 0.10, 0.34];
                for (u, v, color, r) in AMBIENT {
                    let k = 0.55 * (-((x - u).powi(2) + (z - v).powi(2)) / (r * r)).exp();
                    for c in 0..3 {
                        ambient[c] += k * (color[c] as f32 / 255.).powf(2.2);
                    }
                }
                points.push(Point {
                    x,
                    y,
                    z,
                    ambient,
                    strength: (0.12 + 1.7 * h * h) * depth * ((14. - z) / 6.).clamp(0., 1.).powi(2),
                    tint: Color::BLACK,
                });
            }
        }
        // One smooth sprite supplies both the anti-aliased line profile and the radial light.
        let pixels = (0..64 * 64)
            .map(|i| {
                let d = vec2((i % 64) as f32 - 31.5, (i / 64) as f32 - 31.5).length_sq() / 1024.;
                Color::from_white_alpha((255. * (-6.5 * d).exp()) as u8)
            })
            .collect();
        let texture = ctx.load_texture(
            "brain-light",
            egui::ColorImage {
                size: [64, 64],
                pixels,
            },
            egui::TextureOptions::LINEAR,
        );
        Self {
            points,
            projected: vec![Pos2::ZERO; COUNT],
            previous: None,
            texture,
        }
    }
    fn illuminate(&mut self, lights: [Option<Color>; 10]) {
        if self.previous == Some(lights) {
            return;
        }
        self.previous = Some(lights);
        for p in &mut self.points {
            let mut rgb = p.ambient;
            for (i, light) in lights.iter().enumerate() {
                if let Some(c) = light {
                    let (u, v) = SPOTS[i];
                    let f = (-((p.x - u).powi(2) + (p.z - v).powi(2)) / 11.56).exp() * c.a() as f32
                        / 255.;
                    for (k, channel) in [c.r(), c.g(), c.b()].iter().enumerate() {
                        rgb[k] += f * (*channel as f32 / 255.).powf(2.2);
                    }
                }
            }
            let [r, g, b] = rgb.map(|v| ((v * p.strength).sqrt() * 72.) as u8);
            p.tint = Color::from_rgb_additive(r, g, b);
        }
    }
    pub fn terrain(
        &mut self,
        p: &egui::Painter,
        view: &Projection,
        t: f32,
        lights: [Option<Color>; 10],
    ) {
        self.illuminate(lights);
        let clip = p.clip_rect().expand(3.);
        let mut mesh = Mesh::with_texture(self.texture.id());
        mesh.vertices.reserve(COUNT * 8);
        mesh.indices.reserve(COUNT * 12);
        for (k, point) in self.points.iter().enumerate() {
            let motion = 0.09 * (t * 0.55 + point.x * 0.33 + point.z * 0.21).sin();
            self.projected[k] = view.point(point.x, point.y + motion, point.z);
        }
        for j in 0..NZ - 1 {
            for i in 0..NX - 1 {
                let a = j * NX + i;
                let b = a + 1;
                let c = a + NX;
                let d = c + 1;
                let diag = if (i + j) % 2 == 0 { (b, c) } else { (a, d) };
                for (u, v) in [(a, b), (a, c), diag] {
                    let (pa, pb) = (self.projected[u], self.projected[v]);
                    if !clip.intersects(Rect::from_two_pos(pa, pb)) {
                        continue;
                    }
                    strip(
                        &mut mesh,
                        pa,
                        pb,
                        self.points[u].tint,
                        self.points[v].tint,
                        1.16,
                    );
                }
                if clip.contains(self.projected[a]) {
                    sprite(
                        &mut mesh,
                        self.projected[a],
                        3.4,
                        additive(self.points[a].tint, 0.54),
                    );
                }
            }
        }
        p.add(mesh);
    }
    pub fn overlay(&self) -> Mesh {
        Mesh::with_texture(self.texture.id())
    }
}

pub fn sprite(mesh: &mut Mesh, pos: Pos2, radius: f32, color: Color) {
    mesh.add_rect_with_uv(
        Rect::from_center_size(pos, Vec2::splat(radius * 2.)),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        color,
    );
}
fn strip(mesh: &mut Mesh, a: Pos2, b: Pos2, ca: Color, cb: Color, r: f32) {
    let n = (b - a).normalized().rot90() * r;
    let k = mesh.vertices.len() as u32;
    for (pos, v, color) in [
        (a - n, 0., ca),
        (b - n, 0., cb),
        (a + n, 1., ca),
        (b + n, 1., cb),
    ] {
        mesh.vertices.push(Vertex {
            pos,
            uv: pos2(0.5, v),
            color,
        });
    }
    mesh.indices
        .extend_from_slice(&[k, k + 1, k + 2, k + 2, k + 1, k + 3]);
}

pub fn trail(
    mesh: &mut Mesh,
    view: &Projection,
    ids: (usize, usize),
    colors: (Color, Color),
    runner: Option<f32>,
) {
    let point = |t| view.arc(ids.0, ids.1, t);
    let tint = |t| colors.0.lerp_to_gamma(colors.1, t);
    let mut prev = point(0.);
    for j in 1..=80 {
        let u = j as f32 / 80.;
        let next = point(u);
        let c = tint(u);
        for (width, intensity) in [(23., 0.16), (8., 0.38), (2.6, 1.)] {
            let col = additive(c, intensity);
            strip(mesh, prev, next, col, col, width);
        }
        prev = next;
    }
    let tip = point(0.56);
    let dir = (tip - point(0.54)).normalized();
    for s in [-1., 1.] {
        strip(
            mesh,
            tip - dir * 8. + dir.rot90() * 4. * s,
            tip,
            Color::WHITE,
            Color::WHITE,
            2.4,
        );
    }
    if let Some(t) = runner {
        sprite(mesh, point(t), 20., additive(tint(t), 0.85));
        sprite(mesh, point(t), 7., Color::WHITE);
    }
}
