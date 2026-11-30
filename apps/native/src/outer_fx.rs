use crate::chibi_engine::{hex_color, pixmap_to_slint_image};
use ledge_core::AuraPalette;
use slint::Image;
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

struct Mote {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
    life: f32,
    color: Color,
}

struct Burst {
    cx: f32,
    cy: f32,
    radius: f32,
    max_r: f32,
    life: f32,
}

pub struct OuterFxEngine {
    motes: Vec<Mote>,
    bursts: Vec<Burst>,
    angle: f32,
    rng: u32,
    scratch: Option<Pixmap>,
}

impl OuterFxEngine {
    pub fn new() -> Self {
        Self {
            motes: Vec::new(),
            bursts: Vec::new(),
            angle: 0.0,
            rng: 0x73E1_9B4D,
            scratch: None,
        }
    }

    fn rand01(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x.max(1);
        (self.rng & 0x00FF_FFFF) as f32 / 16_777_216.0
    }

    pub fn trigger_burst(&mut self, cx: f32, cy: f32, expanded: bool) {
        self.bursts.push(Burst {
            cx,
            cy,
            radius: 18.0,
            max_r: if expanded { 210.0 } else { 95.0 },
            life: 1.0,
        });
    }

    pub fn trigger_event_burst(&mut self, cx: f32, cy: f32, hex: &str, count: usize) {
        self.bursts.push(Burst {
            cx,
            cy,
            radius: 12.0,
            max_r: 120.0,
            life: 1.0,
        });
        let col = hex_color(hex);
        for _ in 0..count.min(24) {
            let ang = self.rand01() * std::f32::consts::TAU;
            let spd = 28.0 + self.rand01() * 56.0;
            let ox = (self.rand01() - 0.5) * 24.0;
            let oy = (self.rand01() - 0.5) * 10.0;
            let r = 1.6 + self.rand01() * 2.0;
            self.motes.push(Mote {
                x: cx + ox,
                y: cy + oy,
                vx: ang.cos() * spd,
                vy: ang.sin() * spd.abs() * 0.65 + 8.0,
                r,
                life: 1.0,
                color: col,
            });
        }
    }

    /// Renders outer drifting motes & expand ripple rings around the island onto a lightweight
    /// 1× pixmap (only rendered when particles or magic_circle bursts are active!).
    pub fn step_and_render(
        &mut self,
        dt: f32,
        win_w: f32,
        win_h: f32,
        island_x: f32,
        island_w: f32,
        island_h: f32,
        palette: AuraPalette,
        particles_on: bool,
        magic_on: bool,
        is_dark: bool,
    ) -> Image {
        let dt = dt.clamp(0.0, 0.05);
        self.angle = (self.angle + dt * 1.1) % std::f32::consts::TAU;

        if !particles_on {
            self.motes.clear();
        }
        if !magic_on {
            self.bursts.clear();
        }
        if !particles_on && self.bursts.is_empty() {
            return Image::default();
        }

        let colors = palette_colors(palette);
        if particles_on && self.motes.len() < 26 && self.rand01() < 0.35 {
            let side = self.rand01();
            let (x, y, vx, vy) = if side < 0.5 {
                // Bottom edge drift
                (
                    island_x + self.rand01() * island_w,
                    island_h + 2.0,
                    (self.rand01() - 0.5) * 20.0,
                    12.0 + self.rand01() * 18.0,
                )
            } else if side < 0.75 {
                // Left edge drift
                (
                    island_x - 2.0,
                    4.0 + self.rand01() * island_h,
                    -(10.0 + self.rand01() * 18.0),
                    (self.rand01() - 0.3) * 14.0,
                )
            } else {
                // Right edge drift
                (
                    island_x + island_w + 2.0,
                    4.0 + self.rand01() * island_h,
                    10.0 + self.rand01() * 18.0,
                    (self.rand01() - 0.3) * 14.0,
                )
            };
            let idx = ((self.rand01() * colors.len() as f32) as usize).min(colors.len() - 1);
            let r = 1.4 + self.rand01() * 1.8;
            self.motes.push(Mote {
                x,
                y,
                vx,
                vy,
                r,
                life: 1.0,
                color: colors[idx],
            });
        }

        // Render at 0.5× resolution reusing scratch Pixmap (zero per-frame heap allocation!)
        let scale = 0.5_f32;
        let pw = (win_w * scale).round().max(4.0) as u32;
        let ph = (win_h * scale).round().max(4.0) as u32;
        let mut pm = match self.scratch.take() {
            Some(mut existing) if existing.width() == pw && existing.height() == ph => {
                existing.fill(Color::TRANSPARENT);
                existing
            }
            _ => match Pixmap::new(pw, ph) {
                Some(p) => p,
                None => return Image::default(),
            },
        };

        // Draw bursts
        let mut bi = self.bursts.len();
        while bi > 0 {
            bi -= 1;
            let b = &mut self.bursts[bi];
            b.radius += (b.max_r - b.radius) * (dt * 6.5).min(0.6);
            b.life -= dt * 1.9;
            if b.life <= 0.0 {
                self.bursts.remove(bi);
                continue;
            }
            let c = colors[0];
            let alpha = b.life * if is_dark { 0.65 } else { 0.42 };
            let col = Color::from_rgba(c.red(), c.green(), c.blue(), alpha).unwrap_or(Color::TRANSPARENT);
            if let Some(path) = PathBuilder::from_circle(b.cx * scale, b.cy * scale, b.radius * scale) {
                let mut paint = Paint::default();
                paint.set_color(col);
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: 1.4,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }

        // Draw motes
        let mut mi = self.motes.len();
        while mi > 0 {
            mi -= 1;
            let m = &mut self.motes[mi];
            m.x += m.vx * dt;
            m.y += m.vy * dt;
            m.life -= dt * 0.62;
            if m.life <= 0.0 || m.x < 0.0 || m.x > win_w || m.y > win_h {
                self.motes.remove(mi);
                continue;
            }
            let a = (m.life * std::f32::consts::PI).sin().clamp(0.0, 1.0)
                * if is_dark { 0.72 } else { 0.55 };
            let col = Color::from_rgba(m.color.red(), m.color.green(), m.color.blue(), a)
                .unwrap_or(Color::TRANSPARENT);
            if let Some(path) = PathBuilder::from_circle(m.x * scale, m.y * scale, m.r * scale) {
                let mut paint = Paint::default();
                paint.set_color(col);
                paint.anti_alias = true;
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }

        let img = pixmap_to_slint_image(&pm);
        self.scratch = Some(pm);
        img
    }
}

pub fn palette_colors(p: AuraPalette) -> [Color; 3] {
    match p {
        AuraPalette::Tri => [hex_color("#3b82f6"), hex_color("#10b981"), hex_color("#ef4444")],
        AuraPalette::Roxy => [hex_color("#2563eb"), hex_color("#38bdf8"), hex_color("#60a5fa")],
        AuraPalette::Sylphy => [hex_color("#059669"), hex_color("#34d399"), hex_color("#6ee7b7")],
        AuraPalette::Eris => [hex_color("#dc2626"), hex_color("#f97316"), hex_color("#f87171")],
        AuraPalette::Silver => [hex_color("#94a3b8"), hex_color("#e2e8f0"), hex_color("#64748b")],
    }
}

pub fn palette_slint_colors(p: AuraPalette) -> (slint::Color, slint::Color, slint::Color) {
    let [c1, c2, c3] = palette_colors(p);
    let conv = |c: Color| {
        slint::Color::from_rgb_u8(
            (c.red() * 255.0) as u8,
            (c.green() * 255.0) as u8,
            (c.blue() * 255.0) as u8,
        )
    };
    (conv(c1), conv(c2), conv(c3))
}
