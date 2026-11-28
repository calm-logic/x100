//! App startup loading animation: a liquid-like glass circle centered on the dark canvas,
//! displayed while the app connects to the daemon and for at least [`MIN_HOLD`] (0.25s), which
//! then expands outward to form the UI frame as the live interface reveals inside it.
//!
//! The liquid optics (spherical bevel, studio light bands, Fresnel reflection, internal swirling
//! caustics, and hollowing rounded-box morph SDF) follow the website's `site/x100/glass.js`,
//! rendered into a compact BGRA `RenderImage` and paired with crisp GPUI rims. Once the expansion
//! finishes, the cached texture is released from the window's atlas and the overlay disappears so
//! there is zero ongoing cost.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, Corners, DispatchPhase, Entity, Hsla, MouseDownEvent, RenderImage, Task,
    Window, canvas, div, hsla, point, prelude::*, px, quad, size,
};
use x100_client::{Client, ClientError};

use crate::glass::bezier;
use crate::other_build::{self, OtherBuild};
use crate::session::{Notifier, Session};
use crate::shell::Shell;
use crate::theme;

/// Minimum time the liquid circle stays on screen before expanding to form the UI.
pub const MIN_HOLD: Duration = Duration::from_millis(250);

/// Duration of the liquid circle expanding outward into the UI window.
pub const EXPAND_LENGTH: Duration = Duration::from_millis(700);

/// Duration of the initial swell-in when the circle first appears.
const BORN_SECS: f32 = 0.18;

/// Which phase the startup loading animation is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadingPhase {
    /// Finished, skipped, or disabled by reduced motion.
    Done,
    /// Loaded already, waiting for the first painted frame to start the hold clock.
    Due,
    /// Showing the liquid circle while loading or waiting for [`MIN_HOLD`] to elapse.
    Holding { started: Instant, loaded: bool },
    /// Load is complete and [`MIN_HOLD`] has elapsed; expanding the liquid circle into the UI.
    Expanding {
        started: Instant,
        expand_started: Instant,
    },
}

/// Snapshot of parameters for painting a single frame of the liquid animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiquidFrame {
    /// Total seconds since the liquid circle first appeared (continuous across phases).
    pub elapsed: f32,
    /// Birth swell progress in `0..=1`.
    pub born: f32,
    /// Expansion morph progress: `0.0` while holding, `0.0..=1.0` while expanding.
    pub morph: f32,
}

/// Pure state machine tracking the loading circle hold and expansion timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadingState {
    phase: LoadingPhase,
    reduce_motion: bool,
}

impl LoadingState {
    /// Creates a loading state for a window opened with an already-connected client (`loaded = true`)
    /// or one still connecting (`loaded = false`).
    pub fn new(loaded: bool, reduce_motion: bool) -> Self {
        let phase = if reduce_motion && loaded {
            LoadingPhase::Done
        } else if loaded {
            LoadingPhase::Due
        } else {
            LoadingPhase::Holding {
                started: Instant::now(),
                loaded: false,
            }
        };
        Self {
            phase,
            reduce_motion,
        }
    }

    /// Creates a loading state handing off seamlessly from a [`BootView`] that started showing the
    /// liquid circle at `started`.
    pub fn from_loaded_at(started: Instant, now: Instant, reduce_motion: bool) -> Self {
        let phase = if reduce_motion {
            LoadingPhase::Done
        } else if now.saturating_duration_since(started) >= MIN_HOLD {
            LoadingPhase::Expanding {
                started,
                expand_started: now,
            }
        } else {
            LoadingPhase::Holding {
                started,
                loaded: true,
            }
        };
        Self {
            phase,
            reduce_motion,
        }
    }

    pub fn phase(&self) -> LoadingPhase {
        self.phase
    }

    pub fn is_active(&self) -> bool {
        self.phase != LoadingPhase::Done
    }

    pub fn is_loaded(&self) -> bool {
        !matches!(self.phase, LoadingPhase::Holding { loaded: false, .. })
    }

    /// Marks the app as loaded at `now`. If [`MIN_HOLD`] has already elapsed, expansion begins
    /// immediately; otherwise the circle keeps holding until [`MIN_HOLD`] completes.
    pub fn mark_loaded(&mut self, now: Instant) {
        if let LoadingPhase::Holding {
            started,
            loaded: false,
        } = self.phase
        {
            if self.reduce_motion {
                self.phase = LoadingPhase::Done;
            } else if now.saturating_duration_since(started) >= MIN_HOLD {
                self.phase = LoadingPhase::Expanding {
                    started,
                    expand_started: now,
                };
            } else {
                self.phase = LoadingPhase::Holding {
                    started,
                    loaded: true,
                };
            }
        }
    }

    /// Skips the remainder of the animation once loading is complete so user input is never blocked.
    pub fn skip(&mut self) -> bool {
        if self.is_active() && self.is_loaded() {
            self.phase = LoadingPhase::Done;
            true
        } else {
            false
        }
    }

    /// Advances the state machine to `now` and returns the frame parameters to draw, or `None` once
    /// finished.
    pub fn advance(&mut self, now: Instant) -> Option<LiquidFrame> {
        match self.phase {
            LoadingPhase::Done => None,
            LoadingPhase::Due => {
                if self.reduce_motion {
                    self.phase = LoadingPhase::Done;
                    return None;
                }
                self.phase = LoadingPhase::Holding {
                    started: now,
                    loaded: true,
                };
                Some(LiquidFrame {
                    elapsed: 0.0,
                    born: 0.0,
                    morph: 0.0,
                })
            }
            LoadingPhase::Holding { started, loaded } => {
                let held = now.saturating_duration_since(started);
                if loaded && held >= MIN_HOLD {
                    if self.reduce_motion {
                        self.phase = LoadingPhase::Done;
                        return None;
                    }
                    let expand_started = started + MIN_HOLD;
                    self.phase = LoadingPhase::Expanding {
                        started,
                        expand_started,
                    };
                    return self.advance(now);
                }
                let elapsed = held.as_secs_f32();
                Some(LiquidFrame {
                    elapsed,
                    born: (elapsed / BORN_SECS).clamp(0.0, 1.0),
                    morph: 0.0,
                })
            }
            LoadingPhase::Expanding {
                started,
                expand_started,
            } => {
                let since_expand = now.saturating_duration_since(expand_started);
                if since_expand >= EXPAND_LENGTH {
                    self.phase = LoadingPhase::Done;
                    return None;
                }
                let elapsed = now.saturating_duration_since(started).as_secs_f32();
                let morph =
                    (since_expand.as_secs_f32() / EXPAND_LENGTH.as_secs_f32()).clamp(0., 1.);
                Some(LiquidFrame {
                    elapsed,
                    born: 1.0,
                    morph,
                })
            }
        }
    }

    /// How long until the next automatic phase change (or `None` when waiting on load or done).
    pub fn next_transition(&self, now: Instant) -> Option<Duration> {
        match self.phase {
            LoadingPhase::Done | LoadingPhase::Holding { loaded: false, .. } => None,
            LoadingPhase::Due => Some(MIN_HOLD),
            LoadingPhase::Holding {
                started,
                loaded: true,
            } => Some(MIN_HOLD.saturating_sub(now.saturating_duration_since(started))),
            LoadingPhase::Expanding { expand_started, .. } => {
                Some(EXPAND_LENGTH.saturating_sub(now.saturating_duration_since(expand_started)))
            }
        }
    }
}

/// Holds the most recently uploaded `RenderImage` so replaced frames are dropped from GPUI's atlas.
#[derive(Default)]
pub struct LiquidRenderer {
    image: Option<Arc<RenderImage>>,
}

impl LiquidRenderer {
    /// Releases any cached texture from the window's image atlas.
    pub fn release(&mut self, window: &mut Window) {
        if let Some(old) = self.image.take()
            && let Err(e) = window.drop_image(old)
        {
            log::warn!("could not release loading animation texture: {e}");
        }
    }

    /// Paints one frame of the liquid circle or expanding UI morph over the whole window.
    pub fn paint(&mut self, window: &mut Window, frame: LiquidFrame) {
        let view = window.viewport_size();
        let (vw, vh) = (
            f32::from(view.width).max(1.0),
            f32::from(view.height).max(1.0),
        );
        let whole = Bounds::new(point(px(0.), px(0.)), view);

        // Dark background veil: opaque while holding the liquid circle, dissolving as the hollow
        // opens to reveal the loaded UI underneath.
        let veil = if frame.morph <= 0.0 {
            1.0
        } else {
            1.0 - smoothstep(0.24, 0.82, frame.morph)
        };
        if veil > 0.004 {
            let bg = Hsla::from(theme::bg());
            window.paint_quad(gpui::fill(whole, hsla(bg.h, bg.s, bg.l, veil)));
        }

        let orb_r = orb_radius(vw, vh);
        let (dst, pw, ph, origin_x, origin_y, span_w, span_h) = if frame.morph <= 0.0 {
            // While holding, render a crisp tight square centered on the orb.
            let pad = (orb_r * 2.15).ceil();
            let side = (pad * 2.0).min(vw.min(vh));
            let ox = (vw - side) * 0.5;
            let oy = (vh - side) * 0.5;
            let tex = 256u32;
            (
                Bounds::new(point(px(ox), px(oy)), size(px(side), px(side))),
                tex,
                tex,
                ox,
                oy,
                side,
                side,
            )
        } else {
            // While expanding, cover the full viewport with an aspect-matched compact texture so
            // GPU bilinear filtering gives silky liquid caustics at low CPU cost.
            let max_dim = 320.0f32;
            let (pw, ph) = if vw >= vh {
                let w = max_dim as u32;
                let h = ((max_dim * vh / vw).round() as u32).clamp(64, max_dim as u32);
                (w, h)
            } else {
                let h = max_dim as u32;
                let w = ((max_dim * vw / vh).round() as u32).clamp(64, max_dim as u32);
                (w, h)
            };
            (whole, pw, ph, 0.0, 0.0, vw, vh)
        };

        let bytes = render_liquid_pixels(
            pw, ph, vw, vh, origin_x, origin_y, span_w, span_h, orb_r, frame,
        );
        let rgba = image::RgbaImage::from_raw(pw, ph, bytes)
            .expect("liquid frame paints four bytes per pixel");
        let image = Arc::new(RenderImage::new([image::Frame::new(rgba)]));
        if let Some(old) = self.image.replace(Arc::clone(&image))
            && let Err(e) = window.drop_image(old)
        {
            log::warn!("could not release previous loading frame: {e}");
        }
        if let Err(e) = window.paint_image(dst, dst, Corners::all(px(0.)), image, 0, false) {
            log::warn!("could not paint loading frame: {e}");
        }

        // Crisp HiDPI outer rim accent during expansion so the morphing edge stays sharp on any DPI.
        if frame.morph > 0.02 {
            let k = bezier(0.22, 1.0, 0.36, 1.0, frame.morph);
            let fade =
                (1.0 - smoothstep(0.68, 1.0, frame.morph)) * smoothstep(0.02, 0.16, frame.morph);
            if fade > 0.01 {
                let hw = lerp(orb_r, vw * 0.5 - 1.0, k);
                let hh = lerp(orb_r, vh * 0.5 - 1.0, k);
                let rim = Bounds::new(
                    point(px(vw * 0.5 - hw), px(vh * 0.5 - hh)),
                    size(px(hw * 2.0), px(hh * 2.0)),
                );
                let short = hw.min(hh);
                let corner = lerp(short, 10.0_f32.min(short), k * k);
                window.paint_quad(quad(
                    rim,
                    Corners::all(px(corner)),
                    theme::transparent(),
                    px(1.5),
                    hsla(0., 0., 1., 0.55 * fade),
                    Default::default(),
                ));
            }
        }
    }
}

/// Overlay element laid over `Shell` while the loading circle holds or expands into the UI.
/// Clicking anywhere once loaded skips the remainder of the expansion without blocking the click.
pub fn overlay(
    state: Rc<RefCell<LoadingState>>,
    renderer: Rc<RefCell<LiquidRenderer>>,
    on_skip: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let on_skip = Rc::new(on_skip);
    let frames = canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let now = Instant::now();
            let frame = state.borrow_mut().advance(now);
            let Some(frame) = frame else {
                renderer.borrow_mut().release(window);
                return;
            };
            renderer.borrow_mut().paint(window, frame);
            window.request_animation_frame();

            // Capture any click once loaded so the user's click skips the overlay and still lands
            // on the UI control underneath.
            let state_click = Rc::clone(&state);
            let skip_cb = Rc::clone(&on_skip);
            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && state_click.borrow_mut().skip() {
                    skip_cb(window, cx);
                }
            });
        },
    )
    .size_full();
    div().absolute().inset_0().child(gpui::deferred(frames))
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

/// 2D signed distance to a rounded box centered at the origin with half-extents `(ex, ey)` and
/// corner radius `r`.
fn sd_rounded_box(qx: f32, qy: f32, ex: f32, ey: f32, r: f32) -> f32 {
    let bx = qx - ex + r;
    let by = qy - ey + r;
    bx.max(0.0).hypot(by.max(0.0)) + bx.max(by).min(0.0) - r
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-5);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn band(d: [f32; 3], ax: [f32; 3], w: f32) -> f32 {
    smoothstep(w, w * 0.35, dot3(d, ax).abs())
}

/// Studio environment reflections matching `site/x100/glass.js`'s `env()`.
fn env_light(d: [f32; 3]) -> f32 {
    // Key light above and to the top-left (y is up in lighting space).
    let key = smoothstep(0.84, 0.95, dot3(d, [0.427, 0.733, 0.529])) * 3.4;
    let a = band(d, [0.799, -0.250, 0.549], 0.085) * smoothstep(-0.3, 0.5, d[1]) * 1.35;
    let b = band(d, [-0.351, 0.902, 0.251], 0.045) * smoothstep(-0.6, 0.3, d[0]) * 0.85;
    let c = band(d, [0.200, 0.451, -0.870], 0.06) * smoothstep(0.2, -0.6, d[1]) * 0.9;
    let fill = 0.04 + 0.22 * (d[1] * 0.5 + 0.5).max(0.0).powi(3);
    key + a + b + c + fill
}

/// Renders one BGRA frame of the liquid-glass circle and its expansion morph.
#[allow(clippy::too_many_arguments)]
pub fn render_liquid_pixels(
    pw: u32,
    ph: u32,
    vw: f32,
    vh: f32,
    origin_x: f32,
    origin_y: f32,
    span_w: f32,
    span_h: f32,
    orb_r: f32,
    frame: LiquidFrame,
) -> Vec<u8> {
    let cx = vw * 0.5;
    let cy = vh * 0.5;
    let t = frame.elapsed;
    let m = frame.morph.clamp(0.0, 1.0);
    let k = bezier(0.22, 1.0, 0.36, 1.0, m);

    let born_scale = lerp(0.56, 1.0, bezier(0.34, 1.56, 0.64, 1.0, frame.born));
    let breathe = 1.0 + 0.022 * (t * 2.5).sin() * (1.0 - m);
    let r0 = orb_r * born_scale * breathe;

    // Expanding liquid piece parameters, mirroring `glass.js`'s `piece()`.
    let ro1 = 5.5f32;
    let ro = lerp(r0, ro1, k).max(1.5);
    let ex1 = (vw * 0.5 - ro1).max(0.0);
    let ey1 = (vh * 0.5 - ro1).max(0.0);
    let ex = ex1 * k;
    let ey = ey1 * k;
    let small = ex.min(ey);
    let rc = lerp(small, 12.0_f32.min(small), k * k);

    let open = smoothstep(0.18, 0.94, k);
    let hx = (ex - small * (1.0 - open)).max(0.0);
    let hy = (ey - small * (1.0 - open)).max(0.0);
    let hr = lerp(small * open, rc, open * open * open).min(hx.min(hy));

    let ripple_amp = (std::f32::consts::PI * m).sin().max(0.0).powf(1.3) * 11.0;
    let hold_wobble_amp = (1.0 - m) * r0 * 0.055;
    let solid_fade = 1.0 - smoothstep(0.70, 1.0, m);
    let inv_orb = 1.0 / orb_r.max(1.0);

    let eval_sdf = |x: f32, y: f32| -> (f32, f32) {
        let dx = x - cx;
        let dy = y - cy;
        let qx = dx.abs();
        let qy = dy.abs();
        let d_out = sd_rounded_box(qx, qy, ex, ey, rc);
        let d_in = if open > 0.001 {
            sd_rounded_box(qx, qy, hx, hy, hr)
        } else {
            1e4
        };
        let d2 = if open > 0.001 {
            d_out.max(-d_in)
        } else {
            d_out
        };
        let wob = if hold_wobble_amp > 0.01 {
            let ang = dy.atan2(dx);
            hold_wobble_amp
                * ((3.0 * ang + t * 2.6).sin() * 0.58
                    + (5.0 * ang - t * 1.9).cos() * 0.30
                    + (2.0 * ang - t * 3.1).sin() * 0.22)
        } else {
            0.0
        };
        let rip = if ripple_amp > 0.01 {
            let ux = dx * inv_orb;
            let uy = dy * inv_orb;
            ripple_amp * (ux * 1.15 + t * 3.1).sin() * (uy * 1.15 - t * 2.5).cos()
        } else {
            0.0
        };
        (d2 - ro + wob + rip, d_in)
    };

    let mut out = Vec::with_capacity((pw * ph * 4) as usize);
    let eps = (span_w / pw as f32).max(1.25);

    for j in 0..ph {
        let y = origin_y + (j as f32 + 0.5) / ph as f32 * span_h;
        for i in 0..pw {
            let x = origin_x + (i as f32 + 0.5) / pw as f32 * span_w;
            let (d, _d_in) = eval_sdf(x, y);

            if d >= 0.0 {
                // Soft luminous glass halo around the liquid edge, gone before the texture's own
                // edge so no square shows round the orb.
                let border = (x - origin_x)
                    .min(origin_x + span_w - x)
                    .min(y - origin_y)
                    .min(origin_y + span_h - y);
                let halo = (0.34 * (-d / 14.0).exp() + 0.10 * (-d / 38.0).exp())
                    * solid_fade
                    * smoothstep(0.0, span_w.min(span_h) * 0.18, border);
                let a = (halo.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                out.extend_from_slice(&[255, 255, 255, a]);
                continue;
            }

            let inside = -d;
            // Finite-difference gradient gives the outward 2D normal on the liquid surface.
            let (dx_pos, _) = eval_sdf(x + eps, y);
            let (dy_pos, _) = eval_sdf(x, y + eps);
            let gx = dx_pos - d;
            let gy = dy_pos - d;
            let gl = gx.hypot(gy).max(1e-4);
            let (nx2, ny2) = (gx / gl, gy / gl);

            // Spherical bevel profile across the liquid cross-section.
            let edge_frac = (1.0 - inside / ro).clamp(0.0, 1.0);
            let nz = (1.0 - edge_frac * edge_frac).max(0.0).sqrt();

            // Flip Y so lighting matches WebGL's Y-up studio environment.
            let ux = (x - cx) * inv_orb;
            let uy = -(y - cy) * inv_orb;
            let n = norm3([
                nx2 * edge_frac + 0.07 * (uy * 3.1 + t * 1.4).sin(),
                -ny2 * edge_frac + 0.07 * (ux * 3.1 - t * 1.2).cos(),
                nz.max(0.08),
            ]);

            // View direction is (0, 0, -1), so reflection is (2*n.x*n.z, 2*n.y*n.z, 2*n.z*n.z - 1).
            let nv = n[2].clamp(0.0, 1.0);
            let fresnel = 0.045 + 0.955 * (1.0 - nv).powi(4);
            let refl_dir = norm3([
                2.0 * n[0] * n[2],
                2.0 * n[1] * n[2],
                2.0 * n[2] * n[2] - 1.0,
            ]);
            let refl = env_light(refl_dir);

            // Internal swirling caustic bands (from `glass.js` / `water.js`).
            let wx = ux * 1.75 + 0.35 * (uy * 2.1 + t * 0.75).sin();
            let wy = uy * 1.75 + 0.35 * (ux * 1.9 - t * 0.65).cos();
            let b1 = (wx * 1.9 + wy * 2.6 + 1.3 * (wx * 0.9 + t * 0.45).sin()).sin();
            let b2 = (wx * 1.2 - wy * 3.1 + 1.5 * (wy * 0.8 - t * 0.38).cos()).sin();
            let caustics = 0.48 * b1.max(0.0).powi(6) + 0.32 * b2.max(0.0).powi(8);

            // Refracted environment approximation through distorted liquid interior.
            let refr_dir = norm3([
                -n[0] * 0.65 + 0.25 * (wx * 2.2).sin(),
                -n[1] * 0.65 + 0.25 * (wy * 2.2).cos(),
                -0.75,
            ]);
            let refr = env_light(refr_dir) * 0.58 + caustics * (0.45 + 0.55 * nv) + 0.07;

            // Thick liquid skin highlight + dark subsurface band + Fresnel rim.
            let skin = 0.85 * (-inside / 2.2).exp() + 0.36 * (-inside / 13.0).exp()
                - 0.08 * (-((inside - 10.0) / 5.0).powi(2)).exp();
            let rim = (1.0 - nv).powi(4) * 0.65;

            let mut c = lerp(refr, refl, fresnel) + skin * 0.55 + rim;
            c = 1.0 - (-c * 1.55).exp();

            // Across the edge the liquid fades into the white halo outside it, so filtering the
            // texture up never mixes a dark rim pixel into the glow.
            let edge_aa = smoothstep(0.0, eps * 1.1, inside);
            let halo = 0.44 * solid_fade;
            let alpha = (edge_aa * solid_fade)
                .max(halo * (1.0 - edge_aa))
                .clamp(0.0, 1.0);
            let c = lerp(1.0, c, edge_aa);
            let g = (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            let a = (alpha * 255.0 + 0.5) as u8;
            out.extend_from_slice(&[g, g, g, a]);
        }
    }
    out
}

/// Root window view used by the binary so the window opens immediately displaying the liquid
/// loading circle while [`Client::connect`] runs in the background, then hands off seamlessly to
/// [`Shell`] without resetting the animation clock.
pub struct BootView {
    state: BootState,
    started: Instant,
    liquid: Rc<RefCell<LiquidRenderer>>,
    _connect: Task<()>,
}

enum BootState {
    Connecting,
    Ready(Entity<Shell>),
    Mismatch(Entity<OtherBuild>),
}

impl BootView {
    pub fn new(
        connect: tokio::sync::oneshot::Receiver<Result<Client, ClientError>>,
        notifier: Notifier,
        failed: Rc<Cell<bool>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let started = Instant::now();
        let task = cx.spawn(async move |this, cx| {
            let outcome = connect.await;
            let _ = this.update(cx, |view, cx| match outcome {
                Ok(Ok(client)) => {
                    let session = cx.new(|cx| Session::with_notifier(client, notifier, cx));
                    let shell = cx.new(|cx| Shell::new_from_loading(session, view.started, cx));
                    view.state = BootState::Ready(shell);
                    cx.notify();
                }
                Ok(Err(ClientError::Mismatch(m))) => {
                    eprintln!("x100-app: {m}");
                    failed.set(true);
                    let message = other_build::says(&m).into();
                    let other = cx.new(|_| OtherBuild { message });
                    view.state = BootState::Mismatch(other);
                    cx.notify();
                }
                Ok(Err(e)) => {
                    eprintln!("x100-app: could not reach the daemon: {e}");
                    failed.set(true);
                    cx.quit();
                }
                Err(_) => {
                    eprintln!("x100-app: connection task stopped before answering");
                    failed.set(true);
                    cx.quit();
                }
            });
        });
        Self {
            state: BootState::Connecting,
            started,
            liquid: Rc::new(RefCell::new(LiquidRenderer::default())),
            _connect: task,
        }
    }
}

impl BootView {
    /// What the window says in place of the app when the daemon is another build.
    pub fn other_build(&self, cx: &gpui::App) -> Option<gpui::SharedString> {
        match &self.state {
            BootState::Mismatch(other) => Some(other.read(cx).message.clone()),
            _ => None,
        }
    }
}

impl Render for BootView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.state {
            BootState::Ready(shell) => div().size_full().child(shell.clone()).into_any_element(),
            BootState::Mismatch(other) => div().size_full().child(other.clone()).into_any_element(),
            BootState::Connecting => {
                let started = self.started;
                let liquid = Rc::clone(&self.liquid);
                let reduce_motion = cx.reduce_motion();
                let frames = canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        let elapsed = if reduce_motion {
                            0.0
                        } else {
                            started.elapsed().as_secs_f32()
                        };
                        let frame = LiquidFrame {
                            elapsed,
                            born: if reduce_motion {
                                1.0
                            } else {
                                (elapsed / BORN_SECS).clamp(0.0, 1.0)
                            },
                            morph: 0.0,
                        };
                        liquid.borrow_mut().paint(window, frame);
                        if !reduce_motion {
                            window.request_animation_frame();
                        }
                    },
                )
                .size_full();
                div()
                    .size_full()
                    .bg(theme::bg())
                    .child(frames)
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_holds_for_at_least_quarter_second_before_expanding() {
        let t0 = Instant::now();
        let mut state = LoadingState::new(true, false);
        assert_eq!(state.phase(), LoadingPhase::Due);

        let f0 = state.advance(t0).expect("starts holding");
        assert_eq!(f0.morph, 0.0);
        assert!(matches!(
            state.phase(),
            LoadingPhase::Holding { loaded: true, .. }
        ));

        // Still holding just before 0.25s.
        let f_before = state
            .advance(t0 + Duration::from_millis(249))
            .expect("still holding at 249ms");
        assert_eq!(f_before.morph, 0.0);
        assert!(matches!(
            state.phase(),
            LoadingPhase::Holding { loaded: true, .. }
        ));

        // At 0.25s it transitions to Expanding.
        let f_at = state
            .advance(t0 + Duration::from_millis(250))
            .expect("expanding at 250ms");
        assert!(matches!(state.phase(), LoadingPhase::Expanding { .. }));
        assert!(f_at.morph >= 0.0 && f_at.morph < 0.05);

        // Halfway through expansion.
        let f_mid = state
            .advance(t0 + Duration::from_millis(600))
            .expect("mid expansion");
        assert!(f_mid.morph > 0.4 && f_mid.morph < 0.6, "{}", f_mid.morph);

        // Finished after MIN_HOLD + EXPAND_LENGTH.
        assert!(state.advance(t0 + MIN_HOLD + EXPAND_LENGTH).is_none());
        assert_eq!(state.phase(), LoadingPhase::Done);
    }

    #[test]
    fn slow_load_keeps_holding_until_loaded_then_expands_immediately() {
        let t0 = Instant::now();
        let mut state = LoadingState {
            phase: LoadingPhase::Holding {
                started: t0,
                loaded: false,
            },
            reduce_motion: false,
        };
        // Even past 0.25s, still holding while not loaded, and cannot be skipped yet.
        let f = state
            .advance(t0 + Duration::from_millis(500))
            .expect("holds past 0.25s while still loading");
        assert_eq!(f.morph, 0.0);
        assert!(!state.skip(), "cannot skip before load completes");

        // Load completes at 500ms -> expands immediately since >= 0.25s already elapsed.
        state.mark_loaded(t0 + Duration::from_millis(500));
        assert!(matches!(state.phase(), LoadingPhase::Expanding { .. }));
        let f_mid = state
            .advance(t0 + Duration::from_millis(850))
            .expect("expanding");
        assert!(f_mid.morph > 0.45 && f_mid.morph < 0.55);
        assert!(state.skip(), "skippable once loaded");
        assert_eq!(state.phase(), LoadingPhase::Done);
    }

    #[test]
    fn reduced_motion_skips_animation_when_loaded() {
        let state = LoadingState::new(true, true);
        assert_eq!(state.phase(), LoadingPhase::Done);
        let t0 = Instant::now();
        let handed = LoadingState::from_loaded_at(t0, t0 + Duration::from_millis(50), true);
        assert_eq!(handed.phase(), LoadingPhase::Done);
    }

    #[test]
    fn liquid_renderer_paints_visible_orb_and_hollowing_expansion() {
        let hold = render_liquid_pixels(
            64,
            64,
            1400.0,
            900.0,
            580.0,
            330.0,
            240.0,
            240.0,
            68.0,
            LiquidFrame {
                elapsed: 0.2,
                born: 1.0,
                morph: 0.0,
            },
        );
        assert_eq!(hold.len(), 64 * 64 * 4);
        // Center pixel of the orb is opaque and lit; far corner is near-transparent halo.
        let center_alpha = hold[((32 * 64 + 32) * 4) + 3];
        let corner_alpha = hold[3];
        assert!(center_alpha > 240, "orb center opaque: {center_alpha}");
        assert!(corner_alpha < 80, "corner faint halo: {corner_alpha}");

        // Late in expansion, the center hollow opens up so the UI underneath shines through.
        let expanded = render_liquid_pixels(
            64,
            40,
            1400.0,
            900.0,
            0.0,
            0.0,
            1400.0,
            900.0,
            68.0,
            LiquidFrame {
                elapsed: 0.85,
                born: 1.0,
                morph: 0.78,
            },
        );
        let hollow_center_alpha = expanded[((20 * 64 + 32) * 4) + 3];
        assert!(
            hollow_center_alpha < 40,
            "expanded center opens to reveal UI: {hollow_center_alpha}"
        );
    }
}
