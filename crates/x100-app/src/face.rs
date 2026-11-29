//! An agent's face: its outline drawn as a line in its colour, open inside, with two eyes. Every
//! face in the app, the CEO's included, is drawn here, so a change of look shows the same
//! everywhere. When an agent is working, a physics-simulated 1D coupled spring-wave ripples along
//! its outer perimeter line, grounded to the natural shape so it oscillates around it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::time::Instant;

use gpui::{Bounds, Div, PathBuilder, Pixels, Point, Window, canvas, div, point, prelude::*};
use x100_core::appearance::{Appearance, Outline};

use crate::{theme, words};

/// Number of uniformly arc-length-spaced vertices around the perimeter wave ring.
const RING_N: usize = 96;
/// Maximum radial displacement as a share of face size (kept small so the outline stays crisp).
const MAX_AMP: f32 = 0.048;

/// A static face `size` pixels across in `look`. Tests find any face by the selector `face`, and
/// its look by `face-<outline>-<colour>`.
pub fn face(size: f32, look: Appearance) -> Div {
    face_working(size, look, false, 0)
}

/// A face `size` pixels across in `look` that animates its outer perimeter line with a randomized
/// physics-simulated wave effect while `working` is true.
pub fn face_working(size: f32, look: Appearance, working: bool, seed: u64) -> Div {
    div().flex_none().size(crate::theme::px(size)).child(
        div().debug_selector(|| "face".into()).size_full().child(
            div()
                .debug_selector(move || selector(look))
                .size_full()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, (), w, _| {
                            if working {
                                paint_working(b, look, seed, w);
                            } else {
                                paint(b, look, w);
                            }
                        },
                    )
                    .size_full(),
                ),
        ),
    )
}

/// The room a face takes, for a row whose actor is not an agent.
pub fn blank(size: f32) -> Div {
    div().flex_none().size(crate::theme::px(size))
}

pub fn selector(look: Appearance) -> String {
    let hue = words::hue(look.hue).to_lowercase().replace(' ', "-");
    format!("face-{}-{hue}", words::outline(look.outline).to_lowercase())
}

fn paint(bounds: Bounds<Pixels>, look: Appearance, window: &mut Window) {
    let colour = theme::hue(look.hue);
    let s = f32::from(bounds.size.width.min(bounds.size.height));
    // Thin enough for a row, heavy enough to read at the Team tab's size.
    let line = (s / 24.).clamp(1.25, 2.5);
    let o = bounds.origin;
    let at = |x: f32, y: f32| point(o.x + crate::theme::px(x * s), o.y + crate::theme::px(y * s));
    // The line is centred on the outline, so the outline sits half a line inside the bounds.
    let m = (line / 2. + 0.5) / s;
    let shape = outline(look.outline, m);
    let mut path = PathBuilder::stroke(crate::theme::px(line));
    let points: Vec<Point<Pixels>> = shape.iter().map(|(x, y)| at(*x, *y)).collect();
    path.add_polygon(&points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
    paint_eyes(bounds, look, colour, window);
}

fn paint_working(bounds: Bounds<Pixels>, look: Appearance, seed: u64, window: &mut Window) {
    let colour = theme::hue(look.hue);
    let s = f32::from(bounds.size.width.min(bounds.size.height));
    let line = (s / 24.).clamp(1.25, 2.5);
    let o = bounds.origin;
    let at = |x: f32, y: f32| point(o.x + crate::theme::px(x * s), o.y + crate::theme::px(y * s));
    // Reserve room for outward wave crests so the animated perimeter never clips its bounds.
    let amp = if s >= 56. { MAX_AMP } else { MAX_AMP * 0.72 };
    let m = ((line / 2. + 0.5) / s + amp).min(0.18);
    let base = resample_closed(&outline(look.outline, m), RING_N);
    let normals = outward_normals(&base);

    let key = seed ^ ((s as u64) << 40);
    let displacements = SIMS.with(|sims| {
        let mut map = sims.borrow_mut();
        if map.len() > 64 {
            let now = Instant::now();
            map.retain(|_, sim| now.duration_since(sim.last_tick).as_secs() < 10);
        }
        let sim = map.entry(key).or_insert_with(|| PerimeterSim::new(key));
        sim.advance_now();
        sim.u
    });

    let points: Vec<Point<Pixels>> = base
        .iter()
        .zip(normals.iter())
        .zip(displacements.iter())
        .map(|(((x, y), (nx, ny)), u)| {
            let d = u.clamp(-amp, amp);
            at(
                (x + nx * d).clamp(0.01, 0.99),
                (y + ny * d).clamp(0.01, 0.99),
            )
        })
        .collect();
    let mut path = PathBuilder::stroke(crate::theme::px(line));
    path.add_polygon(&points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
    paint_eyes(bounds, look, colour, window);
    window.request_animation_frame();
}

fn paint_eyes(bounds: Bounds<Pixels>, look: Appearance, colour: gpui::Rgba, window: &mut Window) {
    let s = f32::from(bounds.size.width.min(bounds.size.height));
    let o = bounds.origin;
    let at = |x: f32, y: f32| point(o.x + crate::theme::px(x * s), o.y + crate::theme::px(y * s));
    let eyes = eyes(look.outline);
    for x in [0.5 - eyes.apart / 2., 0.5 + eyes.apart / 2.] {
        let (w, h) = (eyes.w * s, eyes.h * s);
        let b = Bounds::new(
            at(x - eyes.w / 2., eyes.y - eyes.h / 2.),
            gpui::size(crate::theme::px(w), crate::theme::px(h)),
        );
        window.paint_quad(gpui::fill(b, colour).corner_radii(crate::theme::px(w / 2.)));
    }
}

thread_local! {
    static SIMS: RefCell<HashMap<u64, PerimeterSim>> = RefCell::new(HashMap::new());
}

/// 1D closed-ring coupled spring-wave simulation grounded to the agent's natural perimeter.
struct PerimeterSim {
    u: [f32; RING_N],
    v: [f32; RING_N],
    phase: f32,
    next_impulse: f32,
    rng: u64,
    freq_a: f32,
    freq_b: f32,
    speed_a: f32,
    speed_b: f32,
    last_tick: Instant,
}

impl PerimeterSim {
    fn new(seed: u64) -> Self {
        let mut rng = seed ^ 0x9e37_79b9_7f4a_7c15;
        if rng == 0 {
            rng = 0x517c_c1b7_2722_0a95;
        }
        let mut next_f = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 40) as f32 / ((1u64 << 24) as f32)
        };
        let freq_a = 3.0 + (next_f() * 3.0).floor();
        let freq_b = 5.0 + (next_f() * 4.0).floor();
        let speed_a = 3.2 + next_f() * 2.2;
        let speed_b = -(2.4 + next_f() * 2.4);
        let mut sim = Self {
            u: [0.0; RING_N],
            v: [0.0; RING_N],
            phase: next_f() * TAU,
            next_impulse: 0.12 + next_f() * 0.25,
            rng,
            freq_a,
            freq_b,
            speed_a,
            speed_b,
            last_tick: Instant::now(),
        };
        // Seed one gentle initial ripple so the very first working frame already moves.
        sim.inject_impulse();
        sim.step(0.016);
        sim
    }

    fn next_unit(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / ((1u64 << 24) as f32)
    }

    fn advance_now(&mut self) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.04);
        self.last_tick = now;
        self.step(dt);
    }

    fn inject_impulse(&mut self) {
        let center = (self.next_unit() * RING_N as f32) as usize % RING_N;
        let sigma = 2.6 + self.next_unit() * 4.2;
        let sign = if self.next_unit() < 0.5 { 1.0 } else { -1.0 };
        let strength = sign * (0.28 + self.next_unit() * 0.34);
        let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
        for i in 0..RING_N {
            let raw = (i as isize - center as isize).abs();
            let dist = raw.min(RING_N as isize - raw) as f32;
            let bump = (-dist * dist * inv_2s2).exp();
            self.v[i] += strength * bump;
        }
    }

    fn step(&mut self, dt: f32) {
        // Two substeps keep the coupled wave equation unconditionally stable at 30-120fps.
        let sub_dt = dt * 0.5;
        const K_ANCHOR: f32 = 34.0;
        const K_WAVE: f32 = 190.0;
        const DAMPING: f32 = 3.6;

        self.next_impulse -= dt;
        if self.next_impulse <= 0.0 {
            self.inject_impulse();
            self.next_impulse = 0.22 + self.next_unit() * 0.45;
        }

        for _ in 0..2 {
            self.phase += sub_dt;
            let mut acc = [0.0f32; RING_N];
            for (i, a) in acc.iter_mut().enumerate() {
                let prev = self.u[(i + RING_N - 1) % RING_N];
                let next = self.u[(i + 1) % RING_N];
                let theta = i as f32 * TAU / RING_N as f32;
                // Gentle multi-harmonic travelling sine drive keeps the perimeter rippling smoothly.
                let drive = 0.32 * (self.freq_a * theta - self.speed_a * self.phase).sin()
                    + 0.22 * (self.freq_b * theta - self.speed_b * self.phase).sin();
                *a = -K_ANCHOR * self.u[i] + K_WAVE * (prev + next - 2.0 * self.u[i])
                    - DAMPING * self.v[i]
                    + drive;
            }
            let mut mean = 0.0f32;
            for ((u, v), a) in self.u.iter_mut().zip(self.v.iter_mut()).zip(acc.iter()) {
                *v += a * sub_dt;
                *u = (*u + *v * sub_dt).clamp(-MAX_AMP, MAX_AMP);
                mean += *u;
            }
            // Ground the ring to the natural perimeter so net radial area never drifts.
            mean /= RING_N as f32;
            for u in &mut self.u {
                *u -= mean;
            }
        }
    }
}

/// Resamples a closed polygon to `count` vertices spaced uniformly by perimeter arc length.
fn resample_closed(pts: &[(f32, f32)], count: usize) -> Vec<(f32, f32)> {
    let n = pts.len();
    if n == 0 || count == 0 {
        return Vec::new();
    }
    let mut cum = Vec::with_capacity(n + 1);
    cum.push(0.0f32);
    let mut total = 0.0f32;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let seg = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        total += seg;
        cum.push(total);
    }
    if total <= f32::EPSILON {
        return vec![pts[0]; count];
    }
    let mut out = Vec::with_capacity(count);
    let mut seg_idx = 0usize;
    for k in 0..count {
        let target = total * (k as f32) / (count as f32);
        while seg_idx + 1 < n && cum[seg_idx + 1] < target {
            seg_idx += 1;
        }
        let seg_start = cum[seg_idx];
        let seg_len = (cum[seg_idx + 1] - seg_start).max(f32::EPSILON);
        let t = ((target - seg_start) / seg_len).clamp(0.0, 1.0);
        let a = pts[seg_idx];
        let b = pts[(seg_idx + 1) % n];
        out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
    }
    out
}

/// Computes unit outward normals for a closed loop centred near `(0.5, 0.5)`.
fn outward_normals(pts: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let n = pts.len();
    if n == 0 {
        return Vec::new();
    }
    // Signed area determines winding direction in screen coordinates (y down).
    let mut area2 = 0.0f32;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        area2 += a.0 * b.1 - b.0 * a.1;
    }
    let sign = if area2 >= 0.0 { 1.0 } else { -1.0 };
    (0..n)
        .map(|i| {
            let prev = pts[(i + n - 1) % n];
            let next = pts[(i + 1) % n];
            let tx = next.0 - prev.0;
            let ty = next.1 - prev.1;
            let len = (tx * tx + ty * ty).sqrt();
            if len <= f32::EPSILON {
                let rx = pts[i].0 - 0.5;
                let ry = pts[i].1 - 0.5;
                let rl = (rx * rx + ry * ry).sqrt().max(f32::EPSILON);
                (rx / rl, ry / rl)
            } else {
                // Clockwise in screen coords (area2 > 0) has outward normal (ty, -tx).
                (sign * ty / len, -sign * tx / len)
            }
        })
        .collect()
}

struct Eyes {
    /// The eyes' centre, down from the top, as a share of the size.
    y: f32,
    /// From one eye's centre to the other's.
    apart: f32,
    w: f32,
    h: f32,
}

/// Where the eyes sit: in the widest part of the outline, smaller where it is narrow.
fn eyes(outline: Outline) -> Eyes {
    let (y, apart, w, h) = match outline {
        Outline::Triangle => (0.64, 0.22, 0.12, 0.17),
        Outline::Diamond => (0.48, 0.22, 0.12, 0.18),
        Outline::Shield => (0.42, 0.3, 0.14, 0.2),
        Outline::Capsule => (0.48, 0.3, 0.13, 0.19),
        _ => (0.46, 0.32, 0.16, 0.22),
    };
    Eyes { y, apart, w, h }
}

/// The outline as a closed line in a unit square, `m` in from its edges.
fn outline(outline: Outline, m: f32) -> Vec<(f32, f32)> {
    let (lo, hi) = (m, 1. - m);
    let r = 0.5 - m;
    let around = |n: usize, start: f32, radius: f32| -> Vec<(f32, f32)> {
        (0..n)
            .map(|i| {
                let a = start + i as f32 * TAU / n as f32;
                (0.5 + radius * a.cos(), 0.5 + radius * a.sin())
            })
            .collect()
    };
    let deg = |d: f32| d.to_radians();
    match outline {
        Outline::Circle => around(72, 0., r),
        Outline::Square => soft(&[(lo, lo), (hi, lo), (hi, hi), (lo, hi)], 0.24),
        Outline::Hexagon => soft(&around(6, deg(-90.), r), 0.1),
        Outline::Octagon => soft(&around(8, deg(22.5), r / deg(22.5).cos()), 0.06),
        Outline::Diamond => soft(&around(4, deg(-90.), r), 0.12),
        Outline::Triangle => soft(&[(0.5, lo), (hi, hi - 0.03), (lo, hi - 0.03)], 0.14),
        Outline::Shield => soft(
            &[
                (lo + 0.04, lo + 0.04),
                (hi - 0.04, lo + 0.04),
                (hi - 0.04, 0.5),
                (0.5, hi),
                (lo + 0.04, 0.5),
            ],
            0.14,
        ),
        Outline::Capsule => capsule(lo, hi, 0.2),
    }
}

/// A polygon with each corner cut by a curve that starts `k` along each side from it, at most half
/// the side.
fn soft(corners: &[(f32, f32)], k: f32) -> Vec<(f32, f32)> {
    let n = corners.len();
    let mut out = Vec::with_capacity(n * 9);
    for i in 0..n {
        let prev = corners[(i + n - 1) % n];
        let p = corners[i];
        let next = corners[(i + 1) % n];
        let toward = |q: (f32, f32)| {
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let len = (dx * dx + dy * dy).sqrt();
            let t = k.min(len / 2.) / len;
            (p.0 + dx * t, p.1 + dy * t)
        };
        let (a, b) = (toward(prev), toward(next));
        for j in 0..=8 {
            let t = j as f32 / 8.;
            let u = 1. - t;
            out.push((
                u * u * a.0 + 2. * u * t * p.0 + t * t * b.0,
                u * u * a.1 + 2. * u * t * p.1 + t * t * b.1,
            ));
        }
    }
    out
}

/// A stadium lying down: wider than tall, round at both ends.
fn capsule(lo: f32, hi: f32, inset: f32) -> Vec<(f32, f32)> {
    let (top, bottom) = (lo + inset, hi - inset);
    let r = (bottom - top) / 2.;
    let cy = (top + bottom) / 2.;
    let mut out = Vec::new();
    let half = |cx: f32, from: f32| {
        (0..=24).map(move |i| {
            let a = from + i as f32 * PI / 24.;
            (cx + r * a.cos(), cy + r * a.sin())
        })
    };
    out.extend(half(hi - r, -FRAC_PI_2));
    out.extend(half(lo + r, FRAC_PI_2));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every outline stays inside its square, so the line is never cut by the face's bounds.
    #[test]
    fn every_outline_fits_its_square() {
        for o in Outline::ALL {
            for (x, y) in outline(o, 0.05) {
                assert!(
                    (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y),
                    "{o:?}"
                );
            }
        }
    }

    /// The working perimeter simulation oscillates around every outline, stays grounded (zero
    /// mean radial drift), and stays strictly inside the unit square.
    #[test]
    fn working_perimeter_wave_stays_grounded_and_bounded() {
        let mut sim = PerimeterSim::new(42);
        for _ in 0..180 {
            sim.step(0.016);
        }
        let mean = sim.u.iter().sum::<f32>() / RING_N as f32;
        assert!(mean.abs() < 1e-4, "wave drifted from perimeter: {mean}");
        let peak = sim.u.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.002, "wave stopped oscillating: {peak}");
        assert!(
            peak <= MAX_AMP + 1e-4,
            "wave exceeded max amplitude: {peak}"
        );

        for o in Outline::ALL {
            let base = resample_closed(&outline(o, 0.05 + MAX_AMP), RING_N);
            let normals = outward_normals(&base);
            assert_eq!(base.len(), RING_N);
            assert_eq!(normals.len(), RING_N);
            for ((x, y), (nx, ny)) in base.iter().zip(normals.iter()) {
                for d in [-MAX_AMP, MAX_AMP] {
                    let px = x + nx * d;
                    let py = y + ny * d;
                    assert!(
                        (0.0..=1.0).contains(&px) && (0.0..=1.0).contains(&py),
                        "{o:?} displaced out of bounds: ({px}, {py})"
                    );
                }
            }
        }
    }
}
