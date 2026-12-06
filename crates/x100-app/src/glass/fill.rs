use super::bezier;

const BODY: f32 = 9.5 / 255.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ring {
    pub x: f32,
    pub y: f32,
    pub age: f32,
    pub big: bool,
}

impl Ring {
    pub fn lasts(big: bool) -> f32 {
        if big { 0.9 } else { 1.3 }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Fill {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub glow: f32,
    pub pointer: (f32, f32),
    pub turn: f32,
    pub rings: Vec<Ring>,
    pub label: Option<[f32; 4]>,
}

impl Fill {
    pub fn pixels(&self) -> (u32, u32) {
        let side = |v: f32| ((v * self.scale).ceil() as u32).max(1);
        (side(self.width), side(self.height))
    }

    pub fn paint(&self) -> Vec<u8> {
        let (pw, ph) = self.pixels();
        let (w, h) = (self.width, self.height);
        let blobs = self.blobs();
        let rings: Vec<RingNow> = self.rings.iter().filter_map(RingNow::new).collect();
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

    fn blobs(&self) -> [Blob; 3] {
        let (lw, lh) = (self.width * 1.4, self.height * 2.2);
        const LIGHTS: [(f32, f32, f32, f32, f32); 3] = [
            (0.34, 0.44, 0.22, 0.38, 0.55),
            (0.30, 0.40, 0.74, 0.64, 0.38),
            (0.22, 0.34, 0.52, 0.24, 0.30),
        ];
        LIGHTS.map(|(sw, sh, cx, cy, a)| {
            let (rx, ry) = (0.62 * sw * lw, 0.62 * sh * lh);
            let sx = ((0.387 * rx).powi(2) + DRIFT_BLUR.powi(2)).sqrt();
            let sy = ((0.387 * ry).powi(2) + DRIFT_BLUR.powi(2)).sqrt();
            Blob {
                x: (cx - 0.5) * lw,
                y: (cy - 0.5) * lh,
                sx,
                sy,
                peak: a * rx * ry / (6. * sx * sy),
            }
        })
    }
}

fn highlight(u: f32, v: f32) -> f32 {
    let d = ((u - 0.28) / 1.3).hypot((v + 0.1) / 1.5);
    if d < 0.44 {
        0.4 + (0.07 - 0.4) * d / 0.44
    } else {
        0.07 + (0.16 - 0.07) * ((d - 0.44) / 0.56).min(1.)
    }
}

const DRIFT_OPACITY: f32 = 0.7;
const DRIFT_BLUR: f32 = 9.;
const GLOW_REACH: f32 = 77.;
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

fn drift(blobs: &[Blob; 3], x: f32, y: f32, turn: f32) -> f32 {
    let (s, c) = turn.sin_cos();
    let (lx, ly) = (x * c + y * s, -x * s + y * c);
    let mut clear = 1.;
    for b in blobs {
        let (dx, dy) = ((lx - b.x) / b.sx, (ly - b.y) / b.sy);
        clear *= 1. - (b.peak * (-0.5 * (dx * dx + dy * dy)).exp()).min(1.);
    }
    1. - clear
}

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

fn box_blur(v: f32, lo: f32, hi: f32, sigma: f32) -> f32 {
    let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    0.5 * (erf((hi - v) * k) - erf((lo - v) * k))
}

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
