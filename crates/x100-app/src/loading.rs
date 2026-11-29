//! The app's opening: a liquid glass ball on a window of its own, with no frame and nothing drawn
//! round it, that swells in and at once spreads out to the window's size. When it covers the
//! window, the app's window opens under it and the ball's window fades away, so the frame and the
//! interface appear in one step. Nothing in it waits for the daemon.
//!
//! The glass follows the website's `site/x100/glass.js`: a sphere lit by the same studio
//! environment, its Fresnel reflection mixed with the light refracted through folds inside it.
//! While spreading it is the website's ring piece, a rounded box extruded as a tube. Each frame is
//! drawn on the CPU into a `RenderImage`, on every core, because GPUI takes no shaders of its own.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Corners, Hsla, RenderImage, Window, canvas, hsla, point, prelude::*,
    quad, size,
};

use crate::glass::bezier;
use crate::theme;

/// How long the ball takes to swell in. It starts to spread the moment it has.
pub const BALL: Duration = Duration::from_millis(180);

/// How long the ball takes to spread to the window's size.
pub const EXPAND: Duration = Duration::from_millis(460);

/// How long the covering shape takes to fade, once the app's window under it has drawn.
pub const FADE: Duration = Duration::from_millis(140);

/// The longest the covering shape waits for the app's window to draw before it fades anyway.
pub const COVER_WAIT: Duration = Duration::from_millis(700);

/// The corner radius of the shape at full size, the radius of a window's corner on Windows 11.
pub const CORNER: f32 = 8.0;

/// The sphere's radius in the website's world units, which its folds and lights are scaled to.
const CORE_R: f32 = 0.42;

/// Where the opening is at a moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stage {
    /// The ball swelling in. `born` runs from 0 to 1.
    Ball {
        elapsed: f32,
        born: f32,
    },
    /// The ball spreading out. `morph` runs from 0 to 1.
    Spreading {
        elapsed: f32,
        morph: f32,
    },
    /// The window's whole shape, plain, while the app's window opens under it.
    Covering,
    /// The covering shape fading away over the app's window. `opacity` runs from 1 to 0.
    Fading {
        opacity: f32,
    },
    Done,
}

/// When each stage of the opening starts. Pure, so tests can step it with a clock of their own.
#[derive(Debug, Clone, Copy)]
pub struct Timeline {
    started: Instant,
    /// When the app's window under the cover had drawn.
    revealed: Option<Instant>,
}

impl Timeline {
    pub fn new(started: Instant) -> Self {
        Self {
            started,
            revealed: None,
        }
    }

    /// When the shape covers the window and the app's window should open under it.
    pub fn covered_at(&self) -> Instant {
        self.started + BALL + EXPAND
    }

    /// The app's window has drawn its first frame at `now`.
    pub fn reveal(&mut self, now: Instant) {
        self.revealed.get_or_insert(now);
    }

    pub fn at(&self, now: Instant) -> Stage {
        let since = now.saturating_duration_since(self.started);
        let elapsed = since.as_secs_f32();
        if since < BALL {
            return Stage::Ball {
                elapsed,
                born: since.as_secs_f32() / BALL.as_secs_f32(),
            };
        }
        if since < BALL + EXPAND {
            let morph = (since - BALL).as_secs_f32() / EXPAND.as_secs_f32();
            return Stage::Spreading { elapsed, morph };
        }
        let covered = self.covered_at();
        let fade_from = match self.revealed {
            Some(revealed) => revealed.max(covered),
            None => covered + COVER_WAIT,
        };
        if now < fade_from {
            return Stage::Covering;
        }
        let fading = now.saturating_duration_since(fade_from);
        if fading < FADE {
            Stage::Fading {
                opacity: 1.0 - fading.as_secs_f32() / FADE.as_secs_f32(),
            }
        } else {
            Stage::Done
        }
    }
}

/// The parameters of one frame of liquid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiquidFrame {
    /// Seconds since the ball appeared, which moves its folds.
    pub elapsed: f32,
    /// How far the ball has swelled in, from 0 to 1.
    pub born: f32,
    /// How far it has spread, from 0 to 1.
    pub morph: f32,
}

/// Tells the opening that the app's window under it has drawn, so it can fade.
pub type Revealed = Box<dyn FnOnce(&mut App)>;

/// Opens the app's window under the opening, given what to call once it has drawn.
type OpenApp = Box<dyn FnOnce(Revealed, &mut App)>;

/// The window of the opening: the ball, spreading to cover it, then fading off the app's window.
pub struct Splash {
    /// Started by the first frame drawn: making the window can take longer than the ball lasts.
    timeline: Option<Timeline>,
    liquid: Rc<RefCell<LiquidRenderer>>,
    /// Opens the app's window, once the shape covers this one. It is given a callback to call
    /// when the app's window has drawn.
    on_covered: Option<OpenApp>,
    /// When it last drew, how many frames it has drawn and the longest wait between two, for the
    /// startup log.
    frames: Option<(Instant, u32, Duration)>,
}

impl Splash {
    pub fn new(on_covered: impl FnOnce(Revealed, &mut App) + 'static) -> Self {
        Self {
            timeline: None,
            liquid: Rc::default(),
            on_covered: Some(Box::new(on_covered)),
            frames: None,
        }
    }
}

impl Render for Splash {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let stage = self
            .timeline
            .get_or_insert_with(|| {
                crate::platform::startup("the ball's first frame");
                Timeline::new(now)
            })
            .at(now);
        if matches!(stage, Stage::Covering | Stage::Fading { .. } | Stage::Done)
            && let Some(open) = self.on_covered.take()
        {
            let splash = cx.entity().downgrade();
            let revealed: Revealed = Box::new(move |cx: &mut App| {
                let _ = splash.update(cx, |s, cx| {
                    if let Some(timeline) = &mut s.timeline {
                        timeline.reveal(Instant::now());
                    }
                    cx.notify();
                });
            });
            // A window cannot be opened while this one draws.
            cx.defer(move |cx| open(revealed, cx));
        }
        let (last, count, longest) = self.frames.get_or_insert((now, 0, Duration::ZERO));
        *longest = (*longest).max(now - *last);
        log::debug!(target: "x100::startup", "frame after {:?}: {stage:?}", now - *last);
        *last = now;
        *count += 1;
        if stage == Stage::Done {
            crate::platform::startup(&format!(
                "the ball's window closed after {count} frames, the longest between two {longest:?}"
            ));
            let liquid = Rc::clone(&self.liquid);
            window.defer(cx, move |window, _| {
                liquid.borrow_mut().release(window);
                window.remove_window();
            });
        } else {
            window.request_animation_frame();
        }
        let liquid = Rc::clone(&self.liquid);
        canvas(
            |_, _, _| (),
            move |_, (), window, _| liquid.borrow_mut().paint(window, stage),
        )
        .size_full()
    }
}

/// Holds the frame last uploaded, so a replaced frame leaves GPUI's atlas.
#[derive(Default)]
pub struct LiquidRenderer {
    image: Option<Arc<RenderImage>>,
}

impl LiquidRenderer {
    /// Releases the cached frame from the window's atlas.
    pub fn release(&mut self, window: &mut Window) {
        if let Some(old) = self.image.take()
            && let Err(e) = window.drop_image(old)
        {
            log::warn!("could not release the opening's frame: {e}");
        }
    }

    pub fn paint(&mut self, window: &mut Window, stage: Stage) {
        let view = window.viewport_size();
        let frame = match stage {
            Stage::Ball { elapsed, born } => LiquidFrame {
                elapsed,
                born,
                morph: 0.0,
            },
            Stage::Spreading { elapsed, morph } => LiquidFrame {
                elapsed,
                born: 1.0,
                morph,
            },
            Stage::Covering | Stage::Fading { .. } | Stage::Done => {
                self.release(window);
                let opacity = match stage {
                    Stage::Fading { opacity } => opacity,
                    Stage::Done => 0.0,
                    _ => 1.0,
                };
                let bg = Hsla::from(theme::bg());
                window.paint_quad(quad(
                    Bounds::new(point(crate::theme::px(0.), crate::theme::px(0.)), view),
                    Corners::all(crate::theme::px(CORNER)),
                    hsla(bg.h, bg.s, bg.l, opacity),
                    crate::theme::px(0.),
                    theme::transparent(),
                    Default::default(),
                ));
                return;
            }
        };
        let (vw, vh) = (
            f32::from(view.width).max(1.0),
            f32::from(view.height).max(1.0),
        );
        let scale = window.scale_factor();
        let orb_r = orb_radius(vw, vh);
        // The texture covers the shape and its glow, at the display's own pixels while it is
        // small, and at most `MOST` texels across once it is large, which the GPU's filtering
        // smooths. One rule for every frame, so nothing changes sharpness from one to the next.
        const MOST: f32 = 448.0;
        let s = shape(frame, vw, vh, orb_r);
        let pad = orb_r * 0.3;
        let (hw, hh) = (
            (s.ex + s.ro + pad).min(vw * 0.5),
            (s.ey + s.ro + pad).min(vh * 0.5),
        );
        let at = point(
            crate::theme::px(vw * 0.5 - hw),
            crate::theme::px(vh * 0.5 - hh),
        );
        let span = (hw * 2.0, hh * 2.0);
        let density = scale.min(MOST / span.0.max(span.1));
        let target = Target {
            pw: ((span.0 * density).round() as u32).max(16),
            ph: ((span.1 * density).round() as u32).max(16),
            origin: (f32::from(at.x), f32::from(at.y)),
            span,
        };
        let dst = Bounds::new(at, size(crate::theme::px(span.0), crate::theme::px(span.1)));

        let bytes = render_liquid_pixels(target, (vw, vh), orb_r, frame);
        let rgba = image::RgbaImage::from_raw(target.pw, target.ph, bytes)
            .expect("a frame has four bytes a pixel");
        let image = Arc::new(RenderImage::new([image::Frame::new(rgba)]));
        if let Some(old) = self.image.replace(Arc::clone(&image))
            && let Err(e) = window.drop_image(old)
        {
            log::warn!("could not release the opening's previous frame: {e}");
        }
        if let Err(e) = window.paint_image(
            dst,
            dst,
            Corners::all(crate::theme::px(0.)),
            image,
            0,
            false,
        ) {
            log::warn!("could not paint the opening's frame: {e}");
        }
    }
}

/// The texture a frame is drawn into: its size in texels, and the window area it covers.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub pw: u32,
    pub ph: u32,
    pub origin: (f32, f32),
    pub span: (f32, f32),
}

fn orb_radius(vw: f32, vh: f32) -> f32 {
    (vw.min(vh) * 0.088).clamp(48.0, 76.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let u = ((x - a) / (b - a)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

type V3 = [f32; 3];

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(v: V3) -> V3 {
    let l = dot(v, v).sqrt().max(1e-5);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn sin3(v: V3) -> V3 {
    [v[0].sin(), v[1].sin(), v[2].sin()]
}

fn reflect(i: V3, n: V3) -> V3 {
    add(i, mul(n, -2.0 * dot(n, i)))
}

/// GLSL's `refract`: `None` where the light is wholly reflected.
fn refract(i: V3, n: V3, eta: f32) -> Option<V3> {
    let ni = dot(n, i);
    let k = 1.0 - eta * eta * (1.0 - ni * ni);
    (k >= 0.0).then(|| add(mul(i, eta), mul(n, -(eta * ni + k.sqrt()))))
}

/// A light band of the studio round the glass, as `glass.js` has it.
fn band(d: V3, axis: V3, w: f32) -> f32 {
    smoothstep(w, w * 0.35, dot(d, norm(axis)).abs())
}

/// The studio's light in direction `d`: a key light, three bands and a fill from above.
fn env(d: V3) -> f32 {
    let key = smoothstep(0.86, 0.95, dot(d, norm([0.42, 0.72, 0.55]))) * 3.6;
    let a = band(d, [0.8, -0.25, 0.55], 0.07) * smoothstep(-0.3, 0.5, d[1]) * 1.3;
    let b = band(d, [-0.35, 0.9, 0.25], 0.035) * smoothstep(-0.6, 0.3, d[0]) * 0.8;
    let c = band(d, [0.2, 0.45, -0.87], 0.05) * smoothstep(0.2, -0.6, d[1]) * 0.9;
    let fill = 0.03 + 0.2 * (d[1] * 0.5 + 0.5).max(0.0).powi(3);
    key + a + b + c + fill
}

/// The bright folds inside the glass at `x`, moving with time `t`.
fn folds(x: V3, t: f32) -> f32 {
    let mut w = mul(x, 2.1);
    w = add(
        w,
        mul(sin3(add(mul([w[1], w[2], w[0]], 1.5), [t * 0.2; 3])), 0.8),
    );
    w = add(
        w,
        mul(
            sin3(add(mul([w[2], w[0], w[1]], 2.7), [-t * 0.15; 3])),
            0.45,
        ),
    );
    let s = (w[0] * 1.8 + 1.6 * (w[1] * 1.4 + w[2] * 0.9).sin())
        .sin()
        .abs();
    (1.0 - s).powi(7) + 0.22 * (1.0 - s).powf(1.6)
}

/// The glass's brightness, from 0 to 1, where the view ray meets it at `p` with outward normal
/// `n`, on a surface curved with radius `r` round a centre at `p - n * r`: exactly the sphere,
/// and the tube near enough. `glass.js`'s fragment shader, for a view straight down the z axis,
/// with the refracted ray's path inside found from the curvature instead of by marching.
fn shade(p: V3, n: V3, r: f32, t: f32) -> f32 {
    let rd = [0.0, 0.0, -1.0];
    let nv = n[2].max(0.0);
    let fresnel = 0.035 + 0.965 * (1.0 - nv).powi(4);
    let refl = env(reflect(rd, n));

    let ri = refract(rd, n, 1.0 / 1.4).unwrap_or(rd);
    let chord = (-2.0 * r * dot(n, ri)).max(0.0);
    let exit = add(p, mul(ri, chord));
    let n2 = mul(add(mul(n, r), mul(ri, chord)), -1.0 / r.max(1e-5));
    let mut w = add(mul(exit, 2.4), [0.0, 0.0, t * 0.05]);
    w = add(
        w,
        mul(sin3(add(mul([w[1], w[2], w[0]], 1.6), [t * 0.22; 3])), 0.7),
    );
    w = add(
        w,
        mul(sin3(add(mul([w[2], w[0], w[1]], 2.9), [-t * 0.17; 3])), 0.4),
    );
    let n2 = norm(add(n2, mul(sin3(mul(w, 2.2)), 0.8)));
    // Where the light leaving the glass turns to wholly reflected, the two are blended, or the
    // turn shows as a jagged seam at this resolution.
    let leaving = match refract(ri, n2, 1.4) {
        Some(out) => {
            let k = 1.0 - 1.96 * (1.0 - dot(n2, ri).powi(2));
            lerp(env(reflect(ri, n2)), env(out), smoothstep(0.0, 0.2, k))
        }
        None => env(reflect(ri, n2)),
    };
    let mut acc = 0.0;
    for k in 0..5 {
        let at = add(p, mul(ri, chord * (k as f32 + 0.5) / 5.0));
        acc += folds(at, t) * (1.0 - k as f32 * 0.12);
    }
    let refr = leaving * 0.9 * (-chord * 0.25).exp() + acc * 0.42;

    let c = lerp(refr, refl, fresnel) + (1.0 - nv).powi(5) * 0.5;
    1.0 - (-c * 1.55).exp()
}

/// The spreading shape in window pixels: a rounded box of half extents `ex`, `ey` and corner
/// `rc`, hollowed to `hx`, `hy`, `hr`, extruded as a tube of radius `ro`.
#[derive(Debug, Clone, Copy)]
struct Shape {
    ro: f32,
    ex: f32,
    ey: f32,
    rc: f32,
    hx: f32,
    hy: f32,
    hr: f32,
    open: f32,
}

fn shape(frame: LiquidFrame, vw: f32, vh: f32, orb_r: f32) -> Shape {
    // Eased in and out, so the spreading starts from the ball's own stillness and settles on
    // the window's edge.
    let k = bezier(0.3, 0.0, 0.15, 1.0, frame.morph.clamp(0.0, 1.0));
    let born_scale = lerp(0.56, 1.0, bezier(0.34, 1.56, 0.64, 1.0, frame.born));
    let breathe = 1.0 + 0.022 * (frame.elapsed * 2.5).sin() * (1.0 - frame.morph);
    let r0 = orb_r * born_scale * breathe;
    // At full size the tube's outer edge is the window's edge, with the window's corner.
    let ro1 = 5.5f32;
    let ro = lerp(r0, ro1, k).max(1.5);
    let ex = (vw * 0.5 - ro1).max(0.0) * k;
    let ey = (vh * 0.5 - ro1).max(0.0) * k;
    let small = ex.min(ey);
    let rc = lerp(small, (CORNER - ro1).min(small), k * k);
    let open = smoothstep(0.18, 0.94, k);
    let hx = (ex - small * (1.0 - open)).max(0.0);
    let hy = (ey - small * (1.0 - open)).max(0.0);
    let hr = lerp(small * open, rc, open * open * open).min(hx.min(hy));
    Shape {
        ro,
        ex,
        ey,
        rc,
        hx,
        hy,
        hr,
        open,
    }
}

/// 2D signed distance to a rounded box centred on the origin.
fn sd_rounded_box(qx: f32, qy: f32, ex: f32, ey: f32, r: f32) -> f32 {
    let bx = qx - ex + r;
    let by = qy - ey + r;
    bx.max(0.0).hypot(by.max(0.0)) + bx.max(by).min(0.0) - r
}

/// Draws one frame of liquid into `target`, as straight RGBA. The window is `view` pixels and
/// the ball's radius `orb_r`. Inside the shape the window's background shows wherever the glass
/// does not, so the shape is never see-through; outside it only a faint glow is drawn.
pub fn render_liquid_pixels(
    target: Target,
    view: (f32, f32),
    orb_r: f32,
    frame: LiquidFrame,
) -> Vec<u8> {
    let rows = target.ph as usize;
    let row_bytes = target.pw as usize * 4;
    let mut out = vec![0u8; rows * row_bytes];
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 16);
    let per = rows.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (chunk, bytes) in out.chunks_mut(per * row_bytes).enumerate() {
            scope.spawn(move || {
                for (i, row) in bytes.chunks_mut(row_bytes).enumerate() {
                    paint_row(row, chunk * per + i, target, view, orb_r, frame);
                }
            });
        }
    });
    out
}

fn paint_row(
    row: &mut [u8],
    j: usize,
    target: Target,
    (vw, vh): (f32, f32),
    orb_r: f32,
    frame: LiquidFrame,
) {
    let bg = theme::bg();
    let bg = [bg.r, bg.g, bg.b];
    let (cx, cy) = (vw * 0.5, vh * 0.5);
    let unit = orb_r / CORE_R;
    let t = frame.elapsed;
    let m = frame.morph.clamp(0.0, 1.0);
    let s = shape(frame, vw, vh, orb_r);
    let texel = (target.span.0 / target.pw as f32).max(1.0);
    // The glass gives way to the plain window as the shape reaches full size.
    let solid = 1.0 - smoothstep(0.70, 1.0, m);
    let ripple = (std::f32::consts::PI * m).sin().max(0.0).powf(1.3) * 6.0;
    let wobble = (1.0 - m) * s.ro * 0.02;

    let sdf = |x: f32, y: f32| -> (f32, f32) {
        let (dx, dy) = (x - cx, y - cy);
        let (qx, qy) = (dx.abs(), dy.abs());
        let outer = sd_rounded_box(qx, qy, s.ex, s.ey, s.rc);
        let hollow = if s.open > 0.001 {
            sd_rounded_box(qx, qy, s.hx, s.hy, s.hr)
        } else {
            1e4
        };
        let mut d = outer.max(-hollow) - s.ro;
        if wobble > 0.01 {
            let a = dy.atan2(dx);
            d += wobble
                * ((3.0 * a + t * 2.6).sin() * 0.58
                    + (5.0 * a - t * 1.9).cos() * 0.30
                    + (2.0 * a - t * 3.1).sin() * 0.22);
        }
        if ripple > 0.01 {
            let (ux, uy) = (dx / orb_r, dy / orb_r);
            d += ripple * (ux * 1.15 + t * 3.1).sin() * (uy * 1.15 - t * 2.5).cos();
        }
        (d, hollow - s.ro)
    };

    let y = target.origin.1 + (j as f32 + 0.5) / target.ph as f32 * target.span.1;
    for (i, px) in row.chunks_mut(4).enumerate() {
        let x = target.origin.0 + (i as f32 + 0.5) / target.pw as f32 * target.span.0;
        let (d, d_hollow) = sdf(x, y);
        let (u, v) = ((x - cx) / unit, -(y - cy) / unit);

        // The glass's own brightness, if this texel is on it.
        let glass = (d < texel).then(|| {
            let depth = -d;
            let (dxp, _) = sdf(x + texel, y);
            let (dyp, _) = sdf(x, y + texel);
            let (gx, gy) = (dxp - d, dyp - d);
            let gl = gx.hypot(gy).max(1e-4);
            // How far across the tube's round edge this point is: 0 on its flat top, 1 at its
            // rim. The ball is all edge.
            let edge = (1.0 - depth / s.ro).clamp(0.0, 1.0);
            let nz = (1.0 - edge * edge).max(0.0).sqrt();
            let n = norm([gx / gl * edge, -gy / gl * edge, nz]);
            shade([u, v, nz * s.ro / unit], n, s.ro / unit, t)
        });

        // Coverage of the glass across its edge, smoothed over one texel.
        let cover = smoothstep(texel * 0.5, -texel * 0.5, d);
        let inside_hollow = smoothstep(texel * 0.5, -texel * 0.5, d_hollow);
        let filled = cover.max(inside_hollow);
        let c = glass.unwrap_or(0.0);
        let mut rgb = [0f32; 3];
        for k in 0..3 {
            let liquid = lerp(bg[k], c, solid);
            rgb[k] = lerp(bg[k], liquid, cover / filled.max(1e-4));
        }
        // A thin bright line at the rim and a faint glow round the shape, on whatever is behind.
        let outside = (d / unit).max(0.0);
        let line = (1.0 - smoothstep(0.0, 1.5 * texel, d.max(0.0))) * 0.5 * (1.0 - cover);
        let glow = (0.05 * (-outside * 9.0).exp() + line) * solid;
        let alpha = filled + glow * (1.0 - filled);
        for (out, c) in px.iter_mut().zip(rgb) {
            let c = if alpha > 0.0 {
                (c * filled + glow * (1.0 - filled)) / alpha
            } else {
                c
            };
            *out = (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        px[3] = (alpha.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_ball_spreads_as_soon_as_it_has_swelled_in() {
        let t0 = Instant::now();
        let timeline = Timeline::new(t0);
        assert!(matches!(timeline.at(t0), Stage::Ball { born, .. } if born == 0.0));
        assert!(matches!(timeline.at(t0 + BALL - ms(1)), Stage::Ball { born, .. } if born > 0.99));
        assert!(matches!(timeline.at(t0 + BALL), Stage::Spreading { morph, .. } if morph == 0.0));
        let Stage::Spreading { morph, .. } = timeline.at(t0 + BALL + EXPAND / 2) else {
            panic!("spreading halfway");
        };
        assert!((morph - 0.5).abs() < 0.01, "{morph}");
        assert_eq!(timeline.at(t0 + BALL + EXPAND), Stage::Covering);
        assert_eq!(timeline.covered_at(), t0 + BALL + EXPAND);
    }

    #[test]
    fn the_cover_fades_once_the_app_has_drawn_and_never_waits_longer_than_its_limit() {
        let t0 = Instant::now();
        let covered = t0 + BALL + EXPAND;
        let mut timeline = Timeline::new(t0);
        assert_eq!(timeline.at(covered + COVER_WAIT - ms(1)), Stage::Covering);
        assert!(matches!(
            timeline.at(covered + COVER_WAIT + FADE / 2),
            Stage::Fading { opacity } if (opacity - 0.5).abs() < 0.01
        ));
        assert_eq!(timeline.at(covered + COVER_WAIT + FADE), Stage::Done);

        timeline.reveal(covered + ms(40));
        assert_eq!(timeline.at(covered + ms(39)), Stage::Covering);
        assert!(
            matches!(timeline.at(covered + ms(40)), Stage::Fading { opacity } if opacity == 1.0)
        );
        assert_eq!(timeline.at(covered + ms(40) + FADE), Stage::Done);

        // The app drawing before the shape covers the window does not cut the spreading short.
        let mut early = Timeline::new(t0);
        early.reveal(t0 + ms(10));
        assert!(matches!(early.at(t0 + BALL), Stage::Spreading { .. }));
        assert!(matches!(early.at(covered), Stage::Fading { opacity } if opacity == 1.0));
    }

    fn ball(elapsed: f32) -> (Vec<u8>, u32) {
        let side = 200u32;
        let target = Target {
            pw: side,
            ph: side,
            origin: (600.0, 350.0),
            span: (200.0, 200.0),
        };
        let frame = LiquidFrame {
            elapsed,
            born: 1.0,
            morph: 0.0,
        };
        (
            render_liquid_pixels(target, (1400.0, 900.0), 76.0, frame),
            side,
        )
    }

    #[test]
    fn the_ball_is_lit_glass_and_not_a_dark_disc() {
        let (px, side) = ball(0.4);
        let at = |x: u32, y: u32| &px[((y * side + x) * 4) as usize..][..4];
        assert_eq!(at(100, 100)[3], 255, "the ball is opaque");
        assert!(at(2, 2)[3] < 20, "a corner of its square is see-through");
        let mut inside = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as f32 - 99.5, y as f32 - 99.5);
                if dx.hypot(dy) < 70.0 {
                    inside.push(at(x, y)[0] as u32);
                }
            }
        }
        let mean = inside.iter().sum::<u32>() / inside.len() as u32;
        let brightest = *inside.iter().max().unwrap();
        let lit = inside.iter().filter(|&&g| g > 160).count();
        assert!(brightest > 200, "bright folds in the glass: {brightest}");
        assert!(mean > 50, "the glass is lit, not black: mean {mean}");
        assert!(
            lit * 40 > inside.len(),
            "bright folds and bands cover some of it: {lit} of {}",
            inside.len()
        );
        // Its folds move.
        assert_ne!(ball(0.4).0, ball(0.9).0);
    }

    #[test]
    fn the_spreading_shape_is_filled_with_the_window_and_covers_it_at_the_end() {
        let target = Target {
            pw: 140,
            ph: 90,
            origin: (0.0, 0.0),
            span: (1400.0, 900.0),
        };
        let at = |px: &[u8], x: u32, y: u32| px[((y * 140 + x) * 4) as usize..][..4].to_vec();
        let bg = theme::bg();
        let bg = [bg.r, bg.g, bg.b].map(|c| (c * 255.0).round() as u8);

        let mid = render_liquid_pixels(
            target,
            (1400.0, 900.0),
            76.0,
            LiquidFrame {
                elapsed: 0.5,
                born: 1.0,
                morph: 0.6,
            },
        );
        let centre = at(&mid, 70, 45);
        assert_eq!(centre[3], 255, "the hollow is the window's background");
        assert_eq!(&centre[..3], &bg[..]);
        assert!(at(&mid, 0, 0)[3] < 128, "the corner is not yet covered");

        let end = render_liquid_pixels(
            target,
            (1400.0, 900.0),
            76.0,
            LiquidFrame {
                elapsed: 0.64,
                born: 1.0,
                morph: 1.0,
            },
        );
        for (x, y) in [(70, 45), (1, 45), (70, 1), (138, 88)] {
            let p = at(&end, x, y);
            assert_eq!(p[3], 255, "covered at {x},{y}");
            assert_eq!(&p[..3], &bg[..], "plain at {x},{y}");
        }
    }
}
