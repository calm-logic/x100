use std::time::Duration;

use gpui::{
    Animation, AnimationExt, App, Bounds, Context, Div, ElementId, Stateful, Window, canvas, div,
    fill, point, prelude::*, size,
};
use x100_core::fold::{AgentRecord, ProjectState};
use x100_core::run::LeaseState;

use crate::zoom::px;
use crate::{theme, widgets};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Working,
    Stuck,
    Inactive,
}

impl Status {
    pub(crate) fn lead_orb(
        session: &crate::session::Session,
        project: x100_core::id::ProjectId,
        header: Option<&x100_client::thread_view::Header>,
    ) -> gpui::Stateful<gpui::Div> {
        let status = session
            .project(project, |p, d| {
                let Some(lead) = p.project().map(|p| p.lead) else {
                    return Status::Inactive;
                };
                let waiting = x100_client::waiting::open(p, d).iter().any(|w| {
                    w.agent().is_none_or(|a| a == lead)
                        && session.acknowledgements.needs_attention(project, &w.kind)
                });
                let working = p.agent(lead).is_some_and(|a| Self::working(p, a));
                Status::of(waiting, working)
            })
            .unwrap_or(Status::Inactive);
        let details = header.map_or(["", ""], |h| [h.model.as_str(), h.status.as_str()]);
        status
            .orb(
                "lead-status",
                &details,
                format!("lead-status-{}", status.label()),
                false,
            )
            .debug_selector(|| "lead-orb".into())
    }

    pub(crate) fn of(attention: bool, working: bool) -> Self {
        match (attention, working) {
            (true, _) => Self::Stuck,
            (_, true) => Self::Working,
            _ => Self::Inactive,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Stuck => "Stuck",
            Self::Inactive => "Inactive",
        }
    }

    pub(crate) fn working(p: &ProjectState, agent: &AgentRecord) -> bool {
        agent.leases.iter().rev().any(|id| {
            p.lease(*id)
                .is_some_and(|lease| lease.state.is_live() && lease.state != LeaseState::Warm)
                && p.run(id.run).is_some_and(|r| r.is_open())
        })
    }

    pub(crate) fn orb(
        self,
        id: impl Into<ElementId>,
        details: &[&str],
        selector: String,
        clickable: bool,
    ) -> Stateful<Div> {
        let mut tip = vec![self.label()];
        tip.extend(details.iter().copied().filter(|s| !s.is_empty()));
        let tip = tip.join(" · ");
        div()
            .id(id)
            .flex_none()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .when(clickable, |d| {
                d.cursor_pointer()
                    .rounded(px(7.))
                    .hover(|s| s.bg(theme::hover()))
            })
            .tooltip_show_delay(Duration::from_millis(160))
            .tooltip(move |_, cx| cx.new(|_| widgets::HoverTip(tip.clone().into())).into())
            .when(self == Self::Stuck, |d| {
                let selector = selector.clone();
                d.child(widgets::dot(7., theme::ask()).debug_selector(move || selector.clone()))
            })
            .when(self == Self::Working, |d| {
                d.child(
                    div()
                        .size(px(17.))
                        .debug_selector(move || selector.clone())
                        .child(Spinner),
                )
            })
    }
}

#[derive(IntoElement)]
struct Spinner;

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        window.use_state(cx, |_, _| Orbit)
    }
}

struct Orbit;

impl Render for Orbit {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let icon = div().size_full();
        if cx.reduce_motion() {
            return icon.child(frame(0.)).into_any_element();
        }
        icon.with_animation(
            "orbit",
            Animation::new(Duration::from_secs(12))
                .repeat_synced()
                .with_max_fps(30.),
            |d, phase| d.child(frame(phase)),
        )
        .into_any_element()
    }
}

fn orbit(phase: f32, index: usize) -> (f32, f32, f32) {
    use std::f32::consts::TAU;
    let t = phase * TAU;
    let offset = index as f32 * TAU / 14.;
    let a = offset + t * 6.;
    let (sin, cos) = a.sin_cos();
    let curve = |shape| match shape {
        0 => (cos, sin),
        1 => (cos, (2. * a).sin() * 0.68),
        2 => {
            let r = 0.71 + 0.29 * (3. * offset + t * 10.).cos();
            (cos * r, sin * r)
        }
        _ => ((2. * a).cos() * 0.84, (3. * a + t * 2.).sin() * 0.86),
    };
    let cycle = phase * 4.;
    let stage = cycle.floor() as usize;
    let u = ((cycle.fract() - 0.54) / 0.46).clamp(0., 1.);
    let mix = u * u * (3. - 2. * u);
    let (x, y) = curve(stage % 4);
    let (nx, ny) = curve((stage + 1) % 4);
    let glow = 0.5 + 0.5 * (offset - t * 2.).cos();
    (x + mix * (nx - x), y + mix * (ny - y), glow)
}

fn frame(phase: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, (), window, _| {
            let radius = b.size.width * 0.404;
            for i in 0..14 {
                let (x, y, light) = orbit(phase, i);
                let r = b.size.width * (0.045 + 0.044 * light);
                let origin = b.center() + point(radius * x - r, radius * y - r);
                let bounds = Bounds::new(origin, size(r * 2., r * 2.));
                window.paint_quad(
                    fill(bounds, theme::text().opacity(0.28 + 0.72 * light)).corner_radii(r),
                );
            }
        },
    )
    .size_full()
}

#[test]
fn the_spinner_morphs_continuously_and_loops_inside_the_project_row() {
    for i in 0..14 {
        let start = orbit(0., i);
        let mut last = start;
        for step in 1..=360 {
            let (x, y, light) = orbit(step as f32 / 360., i);
            assert!(x.abs() <= 1. && y.abs() <= 1. && (0. ..=1.).contains(&light));
            assert!((x - last.0).hypot(y - last.1) < 0.43);
            last = (x, y, light);
        }
        assert!((last.0 - start.0).hypot(last.1 - start.1) < 0.001);
        assert!((last.2 - start.2).abs() < 0.001);
    }
}
