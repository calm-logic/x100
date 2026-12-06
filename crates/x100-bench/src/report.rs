//! The report of a task's runs: one HTML file a person opens in any browser, the curves drawn in
//! it as SVG, with nothing fetched from anywhere.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::arm::Arm;
use crate::curve::{Spread, spread, steps};
use crate::record::{RoundEnding, RunResult, dollars};
use crate::task::Task;

/// Every finished run under `out`, in the order of their directories' names.
pub fn results(out: &Path) -> Result<Vec<RunResult>, String> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(out)
        .map_err(|e| format!("{} cannot be read: {e}", out.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join(crate::record::RESULT).exists())
        .collect();
    dirs.sort();
    dirs.iter().map(|d| RunResult::read(d)).collect()
}

/// Writes `out/report.html` from the runs in `out`, and gives its path.
pub fn write(task: &Task, out: &Path) -> Result<PathBuf, String> {
    let runs = results(out)?;
    if runs.is_empty() {
        return Err(format!("{} holds no finished run", out.display()));
    }
    let path = out.join("report.html");
    std::fs::write(&path, html(task, &runs))
        .map_err(|e| format!("{} could not be written: {e}", path.display()))?;
    Ok(path)
}

/// The colours of the arms: the first three slots of the dataviz skill's validated categorical
/// palette, light and dark, each arm also drawn with a dash of its own so colour is never alone.
const COLOURS: [(&str, &str, &str); 3] = [
    ("#2a78d6", "#3987e5", ""),
    ("#eb6834", "#d95926", "6 4"),
    ("#1baf7a", "#199e70", "2 3"),
];

fn slot(arm: Arm) -> usize {
    match arm {
        Arm::Solo => 0,
        Arm::Fixed => 1,
        Arm::Evolving => 2,
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn html(task: &Task, runs: &[RunResult]) -> String {
    let mut by_arm: BTreeMap<Arm, Vec<&RunResult>> = BTreeMap::new();
    for r in runs {
        by_arm.entry(r.arm).or_default().push(r);
    }
    let fake = runs.iter().all(|r| r.fake);
    let on: Vec<&str> = {
        let mut v: Vec<&str> = runs.iter().map(|r| r.on.as_str()).collect();
        v.dedup();
        v
    };
    let mut h = String::new();
    let _ = write!(
        h,
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Benchmark report: {title}</title>
<style>
:root {{ --surface: #fcfcfb; --ink: #0b0b0b; --ink-2: #52514e; --rule: #dddcd6;
  --c0: {c0}; --c1: {c1}; --c2: {c2}; --warn-bg: #fff4d6; }}
@media (prefers-color-scheme: dark) {{ :root {{ --surface: #1a1a19; --ink: #f0efec; --ink-2: #c3c2b7;
  --rule: #383835; --c0: {d0}; --c1: {d1}; --c2: {d2}; --warn-bg: #3a3220; }} }}
body {{ background: var(--surface); color: var(--ink); font: 15px/1.5 system-ui, sans-serif;
  margin: 0 auto; padding: 24px 16px 64px; max-width: 980px; }}
h1 {{ font-size: 26px; margin: 0 0 4px; }} h2 {{ font-size: 19px; margin: 32px 0 8px; }}
h3 {{ font-size: 16px; margin: 20px 0 6px; }}
.note {{ background: var(--warn-bg); padding: 10px 14px; border-radius: 6px; }}
table {{ border-collapse: collapse; width: 100%; margin: 6px 0 12px; font-size: 14px; }}
th, td {{ text-align: left; padding: 4px 8px; border-bottom: 1px solid var(--rule); vertical-align: top; }}
th {{ color: var(--ink-2); font-weight: 600; }}
td.n {{ text-align: right; font-variant-numeric: tabular-nums; }}
.wrap {{ overflow-x: auto; }}
.muted {{ color: var(--ink-2); }}
svg text {{ fill: var(--ink-2); font-size: 12px; }}
.key {{ display: inline-block; width: 22px; height: 0; border-top: 2px solid; vertical-align: middle; margin-right: 6px; }}
</style></head><body>
"#,
        title = esc(&task.title),
        c0 = COLOURS[0].0,
        c1 = COLOURS[1].0,
        c2 = COLOURS[2].0,
        d0 = COLOURS[0].1,
        d1 = COLOURS[1].1,
        d2 = COLOURS[2].1,
    );
    let _ = writeln!(h, "<h1>Benchmark report: {}</h1>", esc(&task.title));
    let _ = writeln!(
        h,
        "<p class=\"muted\">Track A of <code>docs/BENCHMARK.md</code>, the climb. Run on: {}.</p>",
        esc(&on.join("; "))
    );
    if fake {
        h.push_str(
            "<p class=\"note\"><strong>These numbers come from the scripted fake harness.</strong> \
             Its agents write files a script names, so the curves show that the runner, the \
             suite and the metering work end to end. They say nothing about the mission: \
             whether x100's teams climb better than a lone agent is for runs on a real \
             provider.</p>\n",
        );
    }

    section_task(&mut h, task, runs);
    section_arms(&mut h, task, &by_arm);
    section_headline(&mut h, &by_arm);
    let budget = runs
        .iter()
        .map(|r| r.given.budget)
        .max()
        .unwrap_or_default();
    section_curves(&mut h, &by_arm, budget, task.max_score);
    for (arm, runs) in &by_arm {
        for r in runs {
            section_run(&mut h, *arm, r);
        }
    }
    h.push_str("</body></html>\n");
    h
}

fn section_task(h: &mut String, task: &Task, runs: &[RunResult]) {
    let r = &runs[0];
    let _ = writeln!(h, "<h2>The task</h2>");
    let first: String = task
        .brief
        .split("\n\n")
        .take(2)
        .map(|p| format!("<p>{}</p>", esc(p)))
        .collect();
    h.push_str(&first);
    let _ = writeln!(
        h,
        "<p>Scored by a hidden acceptance suite of {} user flows, each played in a headless \
         browser against the app built from the main branch at the end of each round. The \
         score is the number passed. Each arm had a budget of ${} and a round's budget of ${}.</p>",
        task.max_score,
        dollars(r.given.budget),
        dollars(r.given.round_budget)
    );
}

fn section_arms(h: &mut String, task: &Task, by_arm: &BTreeMap<Arm, Vec<&RunResult>>) {
    let _ = writeln!(
        h,
        "<h2>The arms and their settings</h2><div class=\"wrap\"><table>"
    );
    h.push_str(
        "<tr><th>Arm</th><th>What it is</th><th>Budget</th><th>Round</th><th>Model</th>\
         <th>Approval level</th><th>Reflection</th><th>Project lead reshapes the team</th></tr>\n",
    );
    for (arm, runs) in by_arm {
        let g = &runs[0].given;
        let (ask, reflect, reshape) = match &g.project {
            Some(s) => {
                let r = &s.reflection;
                let mut on = Vec::new();
                if r.at_round_end {
                    on.push("at each round's end");
                }
                if r.when_stalled {
                    on.push("on a stall");
                }
                if r.after_accepted {
                    on.push("after accepted work");
                }
                let on = if on.is_empty() {
                    "off".to_owned()
                } else {
                    on.join(", ")
                };
                (
                    format!("{:?}", s.ask_me_about),
                    format!("{on}; schedule {:?}", r.every),
                    if r.reshape_team { "on" } else { "off" }.to_owned(),
                )
            }
            None => (
                format!("{:?}, for its requests out", task.operator.ask_me_about),
                "none".into(),
                "no team".into(),
            ),
        };
        let _ = writeln!(
            h,
            "<tr><td><span class=\"key\" style=\"border-color: var(--c{})\"></span>{}</td><td>{}</td>\
             <td class=\"n\">${}</td><td class=\"n\">${}</td><td>{} on {}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            slot(*arm),
            arm,
            esc(arm.describe()),
            dollars(g.budget),
            dollars(g.round_budget),
            esc(&g.model),
            esc(&g.harness),
            esc(&ask),
            esc(&reflect),
            reshape
        );
    }
    h.push_str("</table></div>\n");
    if by_arm.contains_key(&Arm::Solo) {
        h.push_str(
            "<h3>How the solo arm still differs</h3><div class=\"wrap\"><table>\
             <tr><th>Solo</th><th>Why it is fair, or what it costs the comparison</th></tr>\n",
        );
        for (what, why) in crate::arm::SOLO_DIFFERS {
            let _ = writeln!(h, "<tr><td>{}</td><td>{}</td></tr>", esc(what), esc(why));
        }
        h.push_str("</table></div>\n");
    }
}

fn spread_words(s: Option<Spread>, digits: usize) -> String {
    match s {
        None => "none".into(),
        Some(s) if s.runs == 1 => format!("{:.*}", digits, s.median),
        Some(s) => format!(
            "{:.*} ({:.*} to {:.*}, {} runs)",
            digits, s.median, digits, s.low, digits, s.high, s.runs
        ),
    }
}

fn section_headline(h: &mut String, by_arm: &BTreeMap<Arm, Vec<&RunResult>>) {
    let _ = writeln!(
        h,
        "<h2>The numbers</h2><p>The headline is the area under the curve of the best score so \
         far against dollars, from nothing to the budget, as a share of the most there could be: \
         every scenario passing from the first dollar. Beside it, the area in scenario-dollars, \
         the score at the budget, and how many times the score rose after two or more rounds that \
         did not raise it. With more than one run of an arm, each is the median, with the range.</p>\
         <div class=\"wrap\"><table>"
    );
    h.push_str(
        "<tr><th>Arm</th><th>Runs</th><th>Area, share of most</th><th>Area</th><th>Final score</th>\
         <th>Plateaus broken</th><th>Spent</th><th>Rounds ended by their budget</th><th>Ended</th></tr>\n",
    );
    for (arm, runs) in by_arm {
        let f =
            |get: fn(&RunResult) -> f64| spread(&runs.iter().map(|r| get(r)).collect::<Vec<_>>());
        let share = f(|r| r.figures.share * 100.0);
        let endings: Vec<String> = runs.iter().map(|r| r.ending.words()).collect();
        let by_budget: Vec<String> = runs.iter().map(|r| by_budget(r)).collect();
        let _ = writeln!(
            h,
            "<tr><td data-k=\"arm\">{arm}</td><td class=\"n\" data-k=\"runs\">{}</td>\
             <td class=\"n\" data-k=\"share\">{}%</td><td class=\"n\" data-k=\"area\">{}</td>\
             <td class=\"n\" data-k=\"final\">{} of {}</td><td class=\"n\" data-k=\"plateaus\">{}</td>\
             <td class=\"n\" data-k=\"spent\">${}</td><td class=\"n\" data-k=\"by-budget\">{}</td>\
             <td data-k=\"ended\">{}</td></tr>",
            runs.len(),
            spread_words(share, 1),
            spread_words(f(|r| r.figures.area), 1),
            spread_words(f(|r| r.figures.final_score), 0),
            runs[0].max_score,
            spread_words(f(|r| r.figures.plateau_breaks as f64), 0),
            spread_words(f(|r| r.spent.micros() as f64 / 1e6), 2),
            esc(&by_budget.join("; ")),
            esc(&endings.join("; "))
        );
    }
    h.push_str("</table></div>\n");
}

fn section_curves(
    h: &mut String,
    by_arm: &BTreeMap<Arm, Vec<&RunResult>>,
    budget: x100_core::money::Money,
    max: f64,
) {
    let (w, ht, left, right, top, bottom) = (900.0, 380.0, 48.0, 90.0, 16.0, 40.0);
    let plot_w = w - left - right;
    let plot_h = ht - top - bottom;
    let b = (budget.micros() as f64 / 1e6).max(0.01);
    let x = |d: f64| left + d / b * plot_w;
    let y = |s: f64| top + plot_h - s / max.max(1.0) * plot_h;
    let _ = writeln!(
        h,
        "<h2>The curves</h2><p>The best score so far against dollars spent, each run of each \
         arm. A step is a scored round.</p><p>"
    );
    for arm in by_arm.keys() {
        let dash = COLOURS[slot(*arm)].2;
        let _ = write!(
            h,
            "<span style=\"margin-right: 18px\"><svg width=\"26\" height=\"10\"><line x1=\"0\" y1=\"5\" \
             x2=\"26\" y2=\"5\" stroke=\"var(--c{})\" stroke-width=\"2\" stroke-dasharray=\"{dash}\"/></svg> {arm}</span>",
            slot(*arm)
        );
    }
    let _ = writeln!(
        h,
        "</p><div class=\"wrap\"><svg viewBox=\"0 0 {w} {ht}\" width=\"100%\" role=\"img\" \
         aria-label=\"Best score so far against dollars, by arm\">"
    );
    for i in 0..=5 {
        let s = max * i as f64 / 5.0;
        let _ = writeln!(
            h,
            "<line x1=\"{left}\" x2=\"{}\" y1=\"{:.1}\" y2=\"{:.1}\" stroke=\"var(--rule)\" stroke-width=\"1\"/>\
             <text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{:.0}</text>",
            left + plot_w,
            y(s),
            y(s),
            left - 6.0,
            y(s) + 4.0,
            s
        );
        let d = b * i as f64 / 5.0;
        let _ = writeln!(
            h,
            "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\">${:.2}</text>",
            x(d),
            top + plot_h + 18.0,
            d
        );
    }
    let _ = writeln!(
        h,
        "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\">dollars spent</text>\
         <text x=\"12\" y=\"{:.1}\" transform=\"rotate(-90 12 {:.1})\" text-anchor=\"middle\">best score</text>",
        left + plot_w / 2.0,
        ht - 4.0,
        top + plot_h / 2.0,
        top + plot_h / 2.0
    );
    let mut ends: Vec<(f64, String, usize)> = Vec::new();
    for (arm, runs) in by_arm {
        let (_, _, dash) = COLOURS[slot(*arm)];
        for r in runs {
            let st = steps(&r.scored(), r.given.budget);
            let mut d = format!("M{:.1},{:.1}", x(0.0), y(crate::curve::FLOOR));
            let mut last = crate::curve::FLOOR;
            for s in &st {
                let sx = x(s.spent.micros() as f64 / 1e6);
                let _ = write!(d, " H{sx:.1} V{:.1}", y(s.best));
                last = s.best;
            }
            let _ = write!(d, " H{:.1}", x(b));
            let _ = writeln!(
                h,
                "<path d=\"{d}\" fill=\"none\" stroke=\"var(--c{})\" stroke-width=\"2\" stroke-dasharray=\"{dash}\"/>",
                slot(*arm)
            );
            for (s, row) in st.iter().zip(r.rounds.iter().filter(|r| r.scored)) {
                let _ = writeln!(
                    h,
                    "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"6\" fill=\"transparent\"><title>{arm} run {}, \
                     round {}: ${} spent, score {}, best {}</title></circle>",
                    x(s.spent.micros() as f64 / 1e6),
                    y(s.best),
                    r.run,
                    row.round,
                    dollars(s.spent),
                    row.score.map_or("none".into(), |v| v.to_string()),
                    s.best
                );
            }
            let label = if runs.len() > 1 {
                format!("{arm} {}", r.run)
            } else {
                arm.to_string()
            };
            ends.push((y(last), label, slot(*arm)));
        }
    }
    // The direct labels at the right edge, nudged apart where curves end together.
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut at = f64::MIN;
    for (ly, label, _) in ends {
        let ly = ly.max(at + 14.0);
        at = ly;
        let _ = writeln!(
            h,
            "<text x=\"{:.1}\" y=\"{:.1}\">{}</text>",
            left + plot_w + 8.0,
            ly + 4.0,
            esc(&label)
        );
    }
    h.push_str("</svg></div>\n");
}

/// How many of a run's rounds ended by their budget, of how many ended.
fn by_budget(r: &RunResult) -> String {
    let ended: Vec<_> = r
        .rounds
        .iter()
        .filter(|x| x.ended != RoundEnding::Open)
        .collect();
    let budget = ended
        .iter()
        .filter(|x| x.ended == RoundEnding::Budget)
        .count();
    format!("{budget} of {}", ended.len())
}

fn section_run(h: &mut String, arm: Arm, r: &RunResult) {
    let _ = writeln!(
        h,
        "<h2>{arm}, run {}</h2><p>It <span data-k=\"ended\">{}</span>, having spent \
         $<span data-k=\"spent\">{}</span> of ${}, in {:.0} seconds on the wall clock. Final \
         score <span data-k=\"final\">{}</span> of {}; area <span data-k=\"area\">{:.1}</span> \
         scenario-dollars, <span data-k=\"share\">{:.1}</span>% of the most; \
         <span data-k=\"plateaus\">{}</span> plateau{} broken. Rounds ended by their budget: \
         <span data-k=\"by-budget\">{}</span>.</p>",
        r.run,
        esc(&r.ending.words()),
        dollars(r.spent),
        dollars(r.given.budget),
        r.seconds,
        r.figures.final_score,
        r.max_score,
        r.figures.area,
        r.figures.share * 100.0,
        r.figures.plateau_breaks,
        if r.figures.plateau_breaks == 1 {
            ""
        } else {
            "s"
        },
        by_budget(r)
    );
    if let Some(c) = &r.chief {
        let _ = writeln!(
            h,
            "<p class=\"muted\">The project lead's model: {}.</p>",
            esc(c)
        );
    }
    if let Some(c) = &r.cache {
        let rate = c
            .hit_rate
            .map_or_else(|| "no input tokens".into(), |p| format!("{p}% cache hit"));
        let _ = writeln!(
            h,
            "<p class=\"muted\">Prompt cache: <span data-k=\"cache-hit\">{rate}</span> \
             ({} of {} turns warm; {} cold, {} resumed starts).</p>",
            c.warm_turns, c.turns, c.cold_starts, c.resumed_starts
        );
    }
    h.push_str(
        "<h3>Rounds</h3><div class=\"wrap\"><table><tr><th>Round</th><th>Spent</th><th>In the round</th>\
         <th>Score</th><th>Best</th><th>Team when it opened</th><th>How it ended</th></tr>\n",
    );
    for row in &r.rounds {
        let score = match (row.score, &row.eval_failed) {
            (Some(s), _) => s.to_string(),
            (None, Some(why)) => format!("none: {}", esc(why)),
            (None, None) => "&ndash;".into(),
        };
        let _ = writeln!(
            h,
            "<tr><td class=\"n\" data-k=\"r-round\">{}</td><td class=\"n\" data-k=\"r-spent\">${}</td>\
             <td class=\"n\" data-k=\"r-in\">${}</td><td class=\"n\" data-k=\"r-score\">{score}</td>\
             <td class=\"n\" data-k=\"r-best\">{}</td><td data-k=\"r-team\">{}</td><td data-k=\"r-ended\">{}</td></tr>",
            row.round,
            dollars(row.spent),
            dollars(row.round_spent),
            row.best,
            esc(&if row.team.is_empty() {
                "no lead yet".to_owned()
            } else {
                row.team.join("; ")
            }),
            row.ended.words()
        );
    }
    h.push_str("</table></div>\n");
    if !r.team_changes.is_empty() {
        h.push_str(
            "<h3>The team's changes</h3><div class=\"wrap\"><table><tr><th>Round</th><th>By</th><th>What</th>\
             <th>Why</th><th>Signals it cites</th></tr>\n",
        );
        for c in &r.team_changes {
            let _ = writeln!(
                h,
                "<tr><td class=\"n\" data-k=\"c-round\">{}</td><td data-k=\"c-by\">{}</td>\
                 <td data-k=\"c-steps\">{}</td><td data-k=\"c-why\">{}</td><td data-k=\"c-signals\">{}</td></tr>",
                c.round.map_or("&ndash;".into(), |n| n.to_string()),
                esc(&c.by),
                esc(&c.steps.join("; ")),
                esc(&c.why),
                esc(&c.signals.join("; "))
            );
        }
        h.push_str("</table></div>\n");
    }
    if !r.reflections.is_empty() {
        h.push_str(
            "<h3>Reflections</h3><div class=\"wrap\"><table><tr><th>In round</th><th>Why it started</th>\
             <th>Signals given</th><th>Proposals</th></tr>\n",
        );
        for f in &r.reflections {
            let _ = writeln!(
                h,
                "<tr><td class=\"n\">{}</td><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td></tr>",
                f.round.map_or("&ndash;".into(), |n| n.to_string()),
                esc(&f.trigger),
                f.signals,
                f.proposals
            );
        }
        h.push_str("</table></div>\n");
    }
    let _ = writeln!(h, "<h3>What the operator did</h3>");
    if r.operator.is_empty() {
        h.push_str("<p>Nothing.</p>\n");
    } else {
        h.push_str(
            "<div class=\"wrap\"><table><tr><th>Round</th><th>What waited</th><th>What it did</th>\
             <th>Waited</th></tr>\n",
        );
        for a in &r.operator {
            let _ = writeln!(
                h,
                "<tr><td class=\"n\" data-k=\"o-round\">{}</td><td data-k=\"o-what\">{}</td>\
                 <td data-k=\"o-did\">{}</td><td class=\"n\" data-k=\"o-waited\">{} ms</td></tr>",
                a.round.map_or("&ndash;".into(), |n| n.to_string()),
                esc(&a.what),
                esc(&a.did),
                a.waited_ms
            );
        }
        h.push_str("</table></div>\n");
    }
    if !r.waiting_at_end.is_empty() {
        let _ = writeln!(
            h,
            "<p class=\"muted\">Waiting for the builder at the end: {}.</p>",
            esc(&r.waiting_at_end.join("; "))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arm::Given;
    use crate::record::{Ending, RoundRow};
    use crate::task::dollars as money;

    fn run(arm: Arm, scores: &[f64]) -> RunResult {
        let rounds: Vec<RoundRow> = scores
            .iter()
            .enumerate()
            .map(|(i, s)| RoundRow {
                round: i as u32 + 1,
                ended: crate::record::RoundEnding::Reported,
                scored: true,
                spent: money(0.5 * (i as f64 + 1.0)),
                round_spent: money(0.5),
                score: Some(*s),
                best: *s,
                summary: Vec::new(),
                eval_failed: None,
                team: vec!["Tech".into()],
            })
            .collect();
        let scored: Vec<crate::curve::Scored> = rounds
            .iter()
            .map(|r| crate::curve::Scored {
                spent: r.spent,
                score: r.score,
            })
            .collect();
        RunResult {
            task: "product-build".into(),
            arm,
            run: 1,
            on: "the scripted fake harness, on the fake clock".into(),
            fake: true,
            given: Given {
                budget: money(1.0),
                round_budget: money(0.5),
                harness: "fake-anthropic".into(),
                model: "fake-small".into(),
                project: None,
            },
            max_score: 25.0,
            ending: Ending::Budget,
            spent: money(1.0),
            figures: crate::curve::figures(&scored, money(1.0), 25.0),
            rounds,
            team_changes: Vec::new(),
            reflections: Vec::new(),
            operator: Vec::new(),
            waiting_at_end: Vec::new(),
            chief: None,
            windows: Vec::new(),
            cache: None,
            seconds: 1.0,
        }
    }

    #[test]
    fn the_report_holds_every_arm_with_its_curve_and_says_what_it_ran_on() {
        let task = Task::read(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/tasks/product-build"
        )))
        .unwrap();
        let mut solo = run(Arm::Solo, &[15.0, 15.0]);
        solo.cache = Some(crate::record::CacheRow {
            hit_rate: Some(82),
            cache_read: 8200,
            all_input: 10000,
            turns: 5,
            warm_turns: 4,
            cold_starts: 1,
            resumed_starts: 0,
        });
        let runs = [
            solo,
            run(Arm::Fixed, &[8.0, 15.0]),
            run(Arm::Evolving, &[8.0, 21.0]),
        ];
        let html = html(&task, &runs);
        for arm in Arm::ALL {
            assert!(html.contains(&format!("<h2>{arm}, run 1</h2>")), "{arm}");
            let drawn = format!("fill=\"none\" stroke=\"var(--c{})\"", slot(arm));
            assert!(html.contains(&drawn), "{arm}'s curve");
        }
        assert_eq!(html.matches("<path d=\"M").count(), 3, "a curve per run");
        assert!(html.contains("These numbers come from the scripted fake harness"));
        assert!(html.contains("15 of 25"));
        assert!(html.contains("82% cache hit"));
        assert!(html.contains("4 of 5 turns warm"));
    }
}
