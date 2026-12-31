//! Draws egui's triangles into a plain pixel buffer, without a GPU.
//!
//! egui produces almost only axis aligned rectangles (text glyphs, fills), so
//! those take a fast path; everything else goes through a triangle fill.

use egui::epaint::{ClippedPrimitive, ImageDelta, Mesh, Primitive, Vertex};
use egui::{Color32, ImageData, TextureId, TexturesDelta};
use std::collections::HashMap;

struct Texture {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}

#[derive(Default)]
pub struct Raster {
    tex: HashMap<TextureId, Texture>,
}

pub struct Target<'a> {
    pub px: &'a mut [u32],
    pub w: usize,
    pub h: usize,
}

#[derive(Clone, Copy)]
struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

/// Premultiplied source over an opaque 0RGB pixel.
#[inline(always)]
fn blend(d: &mut u32, c: [u32; 4]) {
    if c[3] == 0 && c[0] | c[1] | c[2] == 0 {
        return;
    }
    if c[3] == 255 {
        *d = c[0] << 16 | c[1] << 8 | c[2];
        return;
    }
    let k = 255 - c[3];
    let rb = (*d & 0xff00ff) * k + 0x800080;
    let g = (*d >> 8 & 0xff) * k + 0x80;
    let rb = ((rb + (rb >> 8 & 0xff00ff)) >> 8) & 0xff00ff;
    let g = (g + (g >> 8)) >> 8;
    let r = ((rb >> 16) + c[0]).min(255);
    let b = ((rb & 0xff) + c[2]).min(255);
    *d = r << 16 | (g + c[1]).min(255) << 8 | b;
}

#[inline(always)]
fn mul(a: Color32, b: Color32) -> [u32; 4] {
    let (a, b) = (a.to_array(), b.to_array());
    std::array::from_fn(|i| (a[i] as u32 * b[i] as u32 + 127) / 255)
}

impl Raster {
    pub fn textures(&mut self, d: &TexturesDelta) {
        for (id, list) in &d.set {
            for delta in list {
                self.set(*id, delta);
            }
        }
    }

    pub fn free(&mut self, d: &TexturesDelta) {
        for id in &d.free {
            self.tex.remove(id);
        }
    }

    fn set(&mut self, id: TextureId, d: &ImageDelta) {
        let ImageData::Color(img) = &d.image;
        let [w, h] = img.resolution();
        match d.pos {
            None => {
                self.tex.insert(id, Texture { w, h, px: img.pixels().to_vec() });
            }
            Some([x, y]) => {
                if let Some(t) = self.tex.get_mut(&id) {
                    for r in 0..h {
                        let at = (y + r) * t.w + x;
                        t.px[at..at + w].copy_from_slice(&img.pixels()[r * w..(r + 1) * w]);
                    }
                }
            }
        }
    }

    pub fn draw(&self, t: &mut Target, prims: &[ClippedPrimitive], ppp: f32) {
        for p in prims {
            let r = p.clip_rect;
            let clip = Clip {
                x0: ((r.min.x * ppp).round() as i32).max(0),
                y0: ((r.min.y * ppp).round() as i32).max(0),
                x1: ((r.max.x * ppp).round() as i32).min(t.w as i32),
                y1: ((r.max.y * ppp).round() as i32).min(t.h as i32),
            };
            if clip.x0 >= clip.x1 || clip.y0 >= clip.y1 {
                continue;
            }
            if let Primitive::Mesh(m) = &p.primitive {
                if let Some(tex) = self.tex.get(&m.texture_id) {
                    mesh(t, m, tex, clip, ppp);
                }
            }
        }
    }
}

fn mesh(t: &mut Target, m: &Mesh, tex: &Texture, clip: Clip, ppp: f32) {
    let v = |i: u32| {
        let mut v = m.vertices[i as usize];
        v.pos.x *= ppp;
        v.pos.y *= ppp;
        v
    };
    let ix = &m.indices;
    let mut i = 0;
    while i + 3 <= ix.len() {
        let a = [v(ix[i]), v(ix[i + 1]), v(ix[i + 2])];
        if i + 6 <= ix.len() {
            let b = [v(ix[i + 3]), v(ix[i + 4]), v(ix[i + 5])];
            if let Some((lo, hi)) = quad(&a, &b) {
                rect(t, tex, clip, &lo, &hi);
                i += 6;
                continue;
            }
        }
        triangle(t, tex, clip, &a);
        i += 3;
    }
}

/// Two triangles forming an axis aligned rectangle of one colour.
fn quad(a: &[Vertex; 3], b: &[Vertex; 3]) -> Option<(Vertex, Vertex)> {
    let all = [a[0], a[1], a[2], b[0], b[1], b[2]];
    let (mut lo, mut hi) = (a[0], a[0]);
    for v in &all {
        if v.color != a[0].color {
            return None;
        }
        if v.pos.x <= lo.pos.x && v.pos.y <= lo.pos.y {
            lo = *v;
        }
        if v.pos.x >= hi.pos.x && v.pos.y >= hi.pos.y {
            hi = *v;
        }
    }
    let mut corners = 0u8;
    for (n, v) in all.iter().enumerate() {
        let x = if v.pos.x == lo.pos.x {
            0
        } else if v.pos.x == hi.pos.x {
            1
        } else {
            return None;
        };
        let y = if v.pos.y == lo.pos.y {
            0
        } else if v.pos.y == hi.pos.y {
            2
        } else {
            return None;
        };
        let want = [if x == 0 { lo.uv.x } else { hi.uv.x }, if y == 0 { lo.uv.y } else { hi.uv.y }];
        if v.uv.x != want[0] || v.uv.y != want[1] {
            return None;
        }
        corners |= 1 << (x + y);
        // Each triangle must cover three different corners.
        if n == 2 && corners.count_ones() != 3 {
            return None;
        }
    }
    (corners == 15).then_some((lo, hi))
}

fn rect(t: &mut Target, tex: &Texture, c: Clip, lo: &Vertex, hi: &Vertex) {
    // A pixel is covered when its centre is inside.
    let x0 = ((lo.pos.x - 0.5).ceil() as i32).max(c.x0);
    let y0 = ((lo.pos.y - 0.5).ceil() as i32).max(c.y0);
    let x1 = ((hi.pos.x - 0.5).ceil() as i32).min(c.x1);
    let y1 = ((hi.pos.y - 0.5).ceil() as i32).min(c.y1);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    if lo.uv == hi.uv {
        let col = mul(sample(tex, lo.uv.x, lo.uv.y), lo.color);
        for y in y0..y1 {
            let row = &mut t.px[y as usize * t.w..][x0 as usize..x1 as usize];
            if col[3] == 255 {
                row.fill(col[0] << 16 | col[1] << 8 | col[2]);
            } else {
                row.iter_mut().for_each(|d| blend(d, col));
            }
        }
        return;
    }
    let du = (hi.uv.x - lo.uv.x) / (hi.pos.x - lo.pos.x) * tex.w as f32;
    let dv = (hi.uv.y - lo.uv.y) / (hi.pos.y - lo.pos.y) * tex.h as f32;
    let u0 = lo.uv.x * tex.w as f32 + (x0 as f32 + 0.5 - lo.pos.x) * du;
    let v0 = lo.uv.y * tex.h as f32 + (y0 as f32 + 0.5 - lo.pos.y) * dv;
    // Text is drawn at its natural size on whole pixels: copy texels directly.
    let exact = (du - 1.0).abs() < 0.01 && (dv - 1.0).abs() < 0.01;
    for y in y0..y1 {
        let v = v0 + (y - y0) as f32 * dv;
        let row = &mut t.px[y as usize * t.w..][x0 as usize..x1 as usize];
        if exact {
            let ty = (v as usize).min(tex.h - 1) * tex.w;
            for (i, d) in row.iter_mut().enumerate() {
                let s = tex.px[ty + ((u0 as usize) + i).min(tex.w - 1)];
                if s.a() != 0 {
                    blend(d, mul(s, lo.color));
                }
            }
        } else {
            for (i, d) in row.iter_mut().enumerate() {
                let s = bilinear(tex, u0 + i as f32 * du, v);
                blend(d, mul(s, lo.color));
            }
        }
    }
}

fn sample(t: &Texture, u: f32, v: f32) -> Color32 {
    let x = ((u * t.w as f32) as usize).min(t.w - 1);
    let y = ((v * t.h as f32) as usize).min(t.h - 1);
    t.px[y * t.w + x]
}

/// `u` and `v` in texels.
fn bilinear(t: &Texture, u: f32, v: f32) -> Color32 {
    let (u, v) = ((u - 0.5).max(0.0), (v - 0.5).max(0.0));
    let (x, y) = ((u as usize).min(t.w - 1), (v as usize).min(t.h - 1));
    let (x1, y1) = ((x + 1).min(t.w - 1), (y + 1).min(t.h - 1));
    let (fx, fy) = (u - x as f32, v - y as f32);
    let p = |x: usize, y: usize| t.px[y * t.w + x].to_array();
    let (a, b, c, d) = (p(x, y), p(x1, y), p(x, y1), p(x1, y1));
    let o: [u8; 4] = std::array::from_fn(|i| {
        let top = a[i] as f32 + (b[i] as f32 - a[i] as f32) * fx;
        let bot = c[i] as f32 + (d[i] as f32 - c[i] as f32) * fx;
        (top + (bot - top) * fy + 0.5) as u8
    });
    Color32::from_rgba_premultiplied(o[0], o[1], o[2], o[3])
}

fn triangle(t: &mut Target, tex: &Texture, c: Clip, v: &[Vertex; 3]) {
    let mut v = *v;
    // Whole numbers (1/256 pixel) make both sides of a shared edge agree on
    // every pixel; with fractions some were missed and some drawn twice.
    let fix = |f: f32| (f.clamp(-1e6, 1e6) * 256.0).round() as i64;
    let mut q = v.map(|v| (fix(v.pos.x), fix(v.pos.y)));
    let area = |a: (i64, i64), b: (i64, i64), p: (i64, i64)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let mut full = area(q[0], q[1], q[2]);
    if full == 0 {
        return;
    }
    if full < 0 {
        v.swap(1, 2);
        q.swap(1, 2);
        full = -full;
    }
    let min = |f: fn(&Vertex) -> f32| f(&v[0]).min(f(&v[1])).min(f(&v[2]));
    let max = |f: fn(&Vertex) -> f32| f(&v[0]).max(f(&v[1])).max(f(&v[2]));
    let y0 = ((min(|v| v.pos.y) - 0.5).ceil() as i32).max(c.y0);
    let y1 = ((max(|v| v.pos.y) - 0.5).ceil() as i32).min(c.y1);
    // Pixels exactly on an edge belong to only one of the two triangles.
    let top_left = |a: (i64, i64), b: (i64, i64)| b.1 < a.1 || (b.1 == a.1 && b.0 > a.0);
    let edges = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| (q[a], q[b], top_left(q[a], q[b])));
    let flat = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
    let base = sample(tex, v[0].uv.x, v[0].uv.y);
    let one = v[0].color == v[1].color && v[1].color == v[2].color;
    let solid = mul(base, v[0].color);
    let cols = v.map(|v| v.color.to_array().map(|x| x as f32));
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        // Find the covered span of this line analytically.
        let (mut lo, mut hi) = (c.x0 as f32, c.x1 as f32);
        for (a, b, _) in &edges {
            let (ax, ay) = (a.0 as f32 / 256.0, a.1 as f32 / 256.0);
            let (dx, dy) = ((b.0 - a.0) as f32 / 256.0, (b.1 - a.1) as f32 / 256.0);
            if dy == 0.0 {
                if dx * (py - ay) < 0.0 {
                    hi = lo;
                }
                continue;
            }
            let x = ax + (py - ay) * dx / dy;
            if dy > 0.0 {
                hi = hi.min(x + 1.0);
            } else {
                lo = lo.max(x - 1.0);
            }
        }
        let (x0, x1) = ((lo.floor() as i32).max(c.x0), (hi.ceil() as i32).min(c.x1));
        for x in x0..x1 {
            let p = (x as i64 * 256 + 128, y as i64 * 256 + 128);
            let mut w = [0i64; 3];
            let mut inside = true;
            for (k, (a, b, tl)) in edges.iter().enumerate() {
                w[k] = area(*a, *b, p);
                inside &= w[k] > 0 || (w[k] == 0 && *tl);
            }
            if !inside {
                continue;
            }
            let d = &mut t.px[y as usize * t.w + x as usize];
            if flat && one {
                blend(d, solid);
                continue;
            }
            let w = w.map(|x| x as f32 / full as f32);
            let col: [u8; 4] =
                std::array::from_fn(|i| (cols[0][i] * w[0] + cols[1][i] * w[1] + cols[2][i] * w[2] + 0.5) as u8);
            let col = Color32::from_rgba_premultiplied(col[0], col[1], col[2], col[3]);
            let s = if flat {
                base
            } else {
                let u = v[0].uv.x * w[0] + v[1].uv.x * w[1] + v[2].uv.x * w[2];
                let q = v[0].uv.y * w[0] + v[1].uv.y * w[1] + v[2].uv.y * w[2];
                bilinear(tex, u * tex.w as f32, q * tex.h as f32)
            };
            blend(d, mul(s, col));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Pos2};

    /// Neighbouring triangles cover every pixel between them exactly once.
    #[test]
    fn no_gaps_or_overlaps() {
        let tex = Texture { w: 1, h: 1, px: vec![Color32::WHITE] };
        let c = Clip { x0: 0, y0: 0, x1: 600, y1: 400 };
        let ink = Color32::from_rgba_premultiplied(0, 0, 0, 100);
        for (rx, ry) in [(290.3, 190.7), (250.0, 160.5), (123.456, 77.7)] {
            let mut px = vec![0xffffffu32; 600 * 400];
            let mut t = Target { px: &mut px, w: 600, h: 400 };
            let at = |i: i32| {
                let a = i as f32 / 61.0 * std::f32::consts::TAU;
                Vertex { pos: pos2(300.2 + rx * a.cos(), 199.9 + ry * a.sin()), uv: Pos2::ZERO, color: ink }
            };
            for i in 1..60 {
                triangle(&mut t, &tex, c, &[at(0), at(i), at(i + 1)]);
            }
            let once = px[200 * 600 + 300];
            for y in 0..400 {
                for x in 0..600 {
                    let (dx, dy) = ((x as f32 - 299.7) / (rx - 3.0), (y as f32 - 199.4) / (ry - 3.0));
                    let v = px[y * 600 + x];
                    if dx * dx + dy * dy < 0.98 {
                        assert_eq!(v, once, "{x} {y}");
                    }
                    assert!(v == once || v == 0xffffff, "{x} {y}");
                }
            }
        }
    }
}
