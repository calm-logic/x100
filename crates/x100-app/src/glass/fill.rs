//! The inside of a piece of glass, painted pixel by pixel: the layers of the mock's `.pab` that
//! GPUI has no primitive for. GPUI paints no radial gradient and no blur, and clips only to
//! rectangles, so the radial highlight, the light drifting inside, the glow under the pointer, the
//! ripples and the label's shadow are worked out here, in the button's own coordinates, as the
//! browser would. The result is painted as one image clipped to the pill. The rim and the soft
//! inner and outer glows are GPUI's own shadows, which match CSS's.
//!
//! Every layer is white over a near-black body, and white over white composites the same in any
//! order, so the image and the shadows painted over it add up as the mock's stack does.

use super::bezier;

/// The mock's body colour, `#09090a`, as a fraction of white.
const BODY: f32 = 9.5 / 255.;

/// One spreading ring, as `.pab__ripple`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ring {
    /// Where it started, in the glass's own pixels.
    pub x: f32,
    pub y: f32,
    /// Seconds since it started.
    pub age: f32,
    /// A press sends the larger, brighter ring.
    pub big: bool,
}

impl Ring {
    /// How long a ring lasts, as `pab-ripple`, and `.pab__ripple--big`'s shorter one.
    pub fn lasts(big: bool) -> f32 {
        if big { 0.9 } else { 1.3 }
    }
}

/// Everything the inside of the glass depends on. An unchanged `Fill` is not painted again.
#[derive(Clone, PartialEq, Debug)]
pub struct Fill {
    /// The glass's laid-out size in logical pixels, before any lift or squeeze.
    pub width: f32,
    pub height: f32,
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// The pointer's glow, 0 off to 1 fully on, and where the pointer is.
    pub glow: f32,
    pub pointer: (f32, f32),
    /// How far the light inside has turned, in radians.
    pub turn: f32,
    pub rings: Vec<Ring>,
    /// The label's box, darkened round its letters as the mock's text shadow does.
    pub label: Option<[f32; 4]>,
}

impl Fill {
    /// The image's size in device pixels.
    pub fn pixels(&self) -> (u32, u32) {
        let side = |v: f32| ((v * self.scale).ceil() as u32).max(1);
        (side(self.width), side(self.height))
    }

    /// The image as BGRA bytes, opaque, row by row. Grey throughout, so the channel order is moot.
    pub fn paint(&self) -> Vec<u8> {
        let (pw, ph) = self.pixels();
        let (w, h) = (self.width, self.height);
        let blobs = self.blobs();
        let rings: Vec<RingNow> = self.rings.iter().filter_map(RingNow::new).collect();
        // The label's shadow is a blurred box, the same along every row and column.
        let shade = self.label.map(|[x, y, lw, lh]| {
            let along = |n: u32, from: f32, len: f32, offset: f32| -> Vec<f32> {
                (0..n)
                    .map(|i| {
                        let v = (i as f32 + 0.5) / self.scale - offset;
                        box_blur(v, from, from + len, SHADOW_SIGMA)
                    })
                    .collect()
            };
            (along(pw, x, lw, 0.), along(ph, y, lh, 1.))
        });
        let mut out = Vec::with_capacity((pw * ph * 4) as usize);
        for j in 0..ph {
            let y = (j as f32 + 0.5) / self.scale;
            for i in 0..pw {
                let x = (i as f32 + 0.5) / self.scale;
                // How much of the black body still shows through the white layers.
                let mut dark = 1. - highlight(x / w, y / h);
                dark *= 1. - DRIFT_OPACITY * drift(&blobs, x - w / 2., y - h / 2., self.turn);
                if self.glow > 0. {
                    let r = (x - self.pointer.0).hypot(y - self.pointer.1);
                    dark *= 1. - self.glow * 0.5 * (1. - r / GLOW_REACH).max(0.);
                }
                for ring in &rings {
                    dark *= 1. - ring.alpha(x, y);
                }
                let mut v = 1. - dark * (1. - BODY);
                if let Some((sx, sy)) = &shade {
                    v *= 1. - SHADOW * sx[i as usize] * sy[j as usize];
                }
                let g = (v.clamp(0., 1.) * 255. + 0.5) as u8;
                out.extend_from_slice(&[g, g, g, 255]);
            }
        }
        out
    }

    /// The three lights of `.pab::before`, as Gaussians the size the mock's blurred cones come to.
    fn blobs(&self) -> [Blob; 3] {
        // The layer reaches 60% past the glass above and below and 20% past each end.
        let (lw, lh) = (self.width * 1.4, self.height * 2.2);
        // Each light: its size and centre as fractions of the layer, and its brightness.
        const LIGHTS: [(f32, f32, f32, f32, f32); 3] = [
            (0.34, 0.44, 0.22, 0.38, 0.55),
            (0.30, 0.40, 0.74, 0.64, 0.38),
            (0.22, 0.34, 0.52, 0.24, 0.30),
        ];
        LIGHTS.map(|(sw, sh, cx, cy, a)| {
            // A cone that fades out at 62% of the gradient's radius, blurred by `blur(9px)`: a
            // cone's spread is 0.387 of its radius, and blurring adds the variances.
            let (rx, ry) = (0.62 * sw * lw, 0.62 * sh * lh);
            let sx = ((0.387 * rx).powi(2) + DRIFT_BLUR.powi(2)).sqrt();
            let sy = ((0.387 * ry).powi(2) + DRIFT_BLUR.powi(2)).sqrt();
            Blob {
                x: (cx - 0.5) * lw,
                y: (cy - 0.5) * lh,
                sx,
                sy,
                // The cone's volume spread over the Gaussian.
                peak: a * rx * ry / (6. * sx * sy),
            }
        })
    }
}

/// `radial-gradient(130% 150% at 28% -10%, .4, .07 44%, .16 100%)`, at a point given as fractions
/// of the glass's width and height.
fn highlight(u: f32, v: f32) -> f32 {
    let d = ((u - 0.28) / 1.3).hypot((v + 0.1) / 1.5);
    if d < 0.44 {
        0.4 + (0.07 - 0.4) * d / 0.44
    } else {
        0.07 + (0.16 - 0.07) * ((d - 0.44) / 0.56).min(1.)
    }
}

/// The drifting layer's opacity and blur, as `.pab::before`.
const DRIFT_OPACITY: f32 = 0.7;
const DRIFT_BLUR: f32 = 9.;
/// Where the pointer's glow fades out: 70% of its 110px circle.
const GLOW_REACH: f32 = 77.;
/// The label's shadow, `0 1px 8px rgba(0,0,0,.7)`, spread over a box where letters cover about a
/// third of the area.
const SHADOW: f32 = 0.7 * 0.35;
const SHADOW_SIGMA: f32 = 4.;

#[derive(Clone, Copy)]
struct Blob {
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
    peak: f32,
}

/// The drifting light at a point given from the glass's centre, with the layer turned by `turn`.
fn drift(blobs: &[Blob; 3], x: f32, y: f32, turn: f32) -> f32 {
    // The point in the layer's own, unturned, coordinates.
    let (s, c) = turn.sin_cos();
    let (lx, ly) = (x * c + y * s, -x * s + y * c);
    let mut clear = 1.;
    for b in blobs {
        let (dx, dy) = ((lx - b.x) / b.sx, (ly - b.y) / b.sy);
        clear *= 1. - (b.peak * (-0.5 * (dx * dx + dy * dy)).exp()).min(1.);
    }
    1. - clear
}

/// A ring as it is now: its centre, how far it has grown and how bright it still is.
struct RingNow {
    x: f32,
    y: f32,
    grown: f32,
    opacity: f32,
    big: bool,
}

impl RingNow {
    fn new(r: &Ring) -> Option<Self> {
        let t = r.age / Ring::lasts(r.big);
        if !(0. ..1.).contains(&t) {
            return None;
        }
        // `pab-ripple`: from scale .06 and opacity .9 to full size and nothing.
        let k = bezier(0.16, 0.7, 0.3, 1., t);
        Some(Self {
            x: r.x,
            y: r.y,
            grown: 0.06 + 0.94 * k,
            opacity: 0.9 * (1. - k),
            big: r.big,
        })
    }

    fn alpha(&self, x: f32, y: f32) -> f32 {
        // The ring's gradient runs out to its box's corner: 120px and 260px square boxes.
        let corner = if self.big { 260. } else { 120. } * std::f32::consts::SQRT_2;
        let f = (x - self.x).hypot(y - self.y) / (self.grown * corner);
        let stops: &[(f32, f32)] = if self.big {
            &[(0., 0.5), (0.46, 0.2), (0.58, 0.8), (0.68, 0.)]
        } else {
            &[(0.5, 0.), (0.59, 0.55), (0.68, 0.)]
        };
        self.opacity * ramp(stops, f)
    }
}

/// A gradient's stops, read at `f`: flat before the first and after the last.
fn ramp(stops: &[(f32, f32)], f: f32) -> f32 {
    let (first, last) = (stops[0], stops[stops.len() - 1]);
    if f <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let (a, b) = (w[0], w[1]);
        if f <= b.0 {
            return a.1 + (b.1 - a.1) * (f - a.0) / (b.0 - a.0);
        }
    }
    last.1
}

/// How much of a box from `lo` to `hi`, blurred with spread `sigma`, covers `v`.
fn box_blur(v: f32, lo: f32, hi: f32, sigma: f32) -> f32 {
    let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    0.5 * (erf((hi - v) * k) - erf((lo - v) * k))
}

/// Abramowitz and Stegun's 7.1.26, good to about 1e-7.
fn erf(x: f32) -> f32 {
    let t = 1. / (1. + 0.327_591_1 * x.abs());
    let y = 1.
        - (((((1.061_405_4 * t - 1.453_152_1) * t) + 1.421_413_7) * t - 0.284_496_74) * t
            + 0.254_829_6)
            * t
            * (-x * x).exp();
    y.copysign(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill() -> Fill {
        Fill {
            width: 120.,
            height: 28.,
            scale: 1.,
            glow: 0.,
            pointer: (0., 0.),
            turn: 0.,
            rings: vec![],
            label: None,
        }
    }

    /// The grey at a logical pixel.
    fn at(f: &Fill, x: f32, y: f32) -> u8 {
        let (pw, _) = f.pixels();
        let (i, j) = ((x * f.scale) as u32, (y * f.scale) as u32);
        f.paint()[((j * pw + i) * 4) as usize]
    }

    #[test]
    fn the_light_falls_from_the_top_left() {
        let f = fill();
        assert!(at(&f, 30., 2.) > at(&f, 110., 25.) + 20);
    }

    #[test]
    fn the_glow_brightens_under_the_pointer_and_fades_with_distance() {
        let mut f = fill();
        let dark = at(&f, 100., 14.);
        f.glow = 1.;
        f.pointer = (100., 14.);
        let under = at(&f, 100., 14.);
        let near = at(&f, 60., 14.);
        assert!(under > dark + 60, "{dark} -> {under}");
        assert!(under > near && near > at(&fill(), 60., 14.));
    }

    #[test]
    fn a_ring_is_brightest_on_its_edge_and_gone_when_it_ends() {
        let mut f = fill();
        let ring = Ring {
            x: 60.,
            y: 14.,
            age: 0.1,
            big: false,
        };
        f.rings = vec![ring];
        let r = RingNow::new(&ring).unwrap();
        let edge = r.grown * 120. * std::f32::consts::SQRT_2 * 0.59;
        assert!(at(&f, 60. + edge, 14.) > at(&f, 60., 14.) + 30);
        f.rings[0].age = Ring::lasts(false);
        assert_eq!(f.paint(), fill().paint());
    }

    #[test]
    fn the_light_inside_moves_as_it_turns() {
        let mut f = fill();
        let before = f.paint();
        f.turn = 1.;
        assert_ne!(f.paint(), before);
    }

    #[test]
    fn the_label_is_shaded_where_the_glow_would_wash_it_out() {
        let mut lit = fill();
        lit.glow = 1.;
        lit.pointer = (60., 14.);
        let mut f = lit.clone();
        f.label = Some([40., 7., 40., 14.]);
        assert!(at(&f, 60., 14.) + 20 < at(&lit, 60., 14.));
        assert_eq!(at(&f, 2., 14.), at(&lit, 2., 14.), "nothing far from it");
    }

    #[test]
    fn erf_matches_known_values() {
        for (x, v) in [
            (0., 0.),
            (0.5, 0.520_499_9),
            (1., 0.842_700_8),
            (-2., -0.995_322_3),
        ] {
            assert!((erf(x) - v).abs() < 1e-5, "erf({x}) = {}", erf(x));
        }
    }
}
