//! Reads the numbers out of a report as a person reads them and holds each to the results the
//! report was made from: a report that shows a number its runs do not have fails here.

use x100_bench::record::{RoundEnding, RunResult, dollars};

/// The text of every cell or span marked `key` in `html`, in order, unescaped.
fn marked(html: &str, key: &str) -> Vec<String> {
    let mark = format!("data-k=\"{key}\">");
    html.match_indices(&mark)
        .map(|(at, _)| {
            let rest = &html[at + mark.len()..];
            let text = &rest[..rest.find("</").expect("a closing tag")];
            text.replace("&ndash;", "–")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&amp;", "&")
        })
        .collect()
}

fn one(html: &str, key: &str) -> String {
    let all = marked(html, key);
    assert_eq!(all.len(), 1, "one {key}: {all:?}");
    all[0].clone()
}

/// The part of `html` under the heading that reads `heading`, to the next heading.
fn section<'a>(html: &'a str, heading: &str) -> &'a str {
    let open = format!("<h2>{heading}</h2>");
    let at = html
        .find(&open)
        .unwrap_or_else(|| panic!("no section {heading}"));
    let rest = &html[at + open.len()..];
    &rest[..rest.find("<h2>").unwrap_or(rest.len())]
}

fn rows(table: &str) -> Vec<&str> {
    table.split("<tr>").skip(1).collect()
}

/// A number as shown, to the precision it is shown at.
fn shown(text: &str, value: f64, digits: i32, what: &str) {
    let n: f64 = text
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("{what}: {text:?} is not a number"));
    let half = 0.5 * 10f64.powi(-digits) + 1e-9;
    assert!(
        (n - value).abs() <= half,
        "{what}: the report shows {n}, the results {value}"
    );
}

/// A median with its range as the report shows several runs: `m`, or `m (low to high, n runs)`.
fn spread(text: &str, values: &[f64], digits: i32, what: &str) {
    let text = text.trim_end_matches('%');
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let median = if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    };
    match text.split_once(" (") {
        None => {
            assert_eq!(n, 1, "{what}: one figure for {n} runs");
            shown(text, median, digits, what);
        }
        Some((m, range)) => {
            shown(m, median, digits, what);
            let range = range.trim_end_matches(')');
            let (span, runs) = range.split_once(", ").expect("a count of runs");
            let (low, high) = span.split_once(" to ").expect("a range");
            shown(low, v[0], digits, what);
            shown(high, v[n - 1], digits, what);
            assert_eq!(runs, format!("{n} runs"), "{what}");
        }
    }
}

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

/// Holds every number of `html` to `runs`, the results it was made from.
pub fn check(html: &str, runs: &[RunResult]) {
    let mut arms: Vec<_> = runs.iter().map(|r| r.arm).collect();
    arms.sort();
    arms.dedup();

    // The table of numbers, a row per arm, found by the arm's name as it reads.
    let table = section(html, "The numbers");
    let table_rows = rows(table);
    assert_eq!(
        table_rows.len(),
        arms.len() + 1,
        "a row per arm under its heading"
    );
    for arm in arms {
        let of: Vec<&RunResult> = runs.iter().filter(|r| r.arm == arm).collect();
        let row = table_rows
            .iter()
            .find(|row| marked(row, "arm") == [arm.to_string()])
            .unwrap_or_else(|| panic!("no row reads {arm}"));
        let what = |k: &str| format!("{arm}'s {k}");
        assert_eq!(one(row, "runs"), of.len().to_string(), "{}", what("runs"));
        let get = |f: fn(&RunResult) -> f64| of.iter().map(|r| f(r)).collect::<Vec<_>>();
        spread(
            &one(row, "share"),
            &get(|r| r.figures.share * 100.0),
            1,
            &what("share"),
        );
        spread(
            &one(row, "area"),
            &get(|r| r.figures.area),
            1,
            &what("area"),
        );
        let final_score = one(row, "final");
        let (score, max) = final_score.split_once(" of ").expect("a score of a most");
        spread(
            score,
            &get(|r| r.figures.final_score),
            0,
            &what("final score"),
        );
        assert_eq!(max, of[0].max_score.to_string(), "{}", what("most"));
        spread(
            &one(row, "plateaus"),
            &get(|r| f64::from(r.figures.plateau_breaks)),
            0,
            &what("plateaus broken"),
        );
        let spent = one(row, "spent");
        spread(
            spent.trim_start_matches('$'),
            &get(|r| r.spent.micros() as f64 / 1e6),
            2,
            &what("spend"),
        );
        let ended: Vec<String> = of.iter().map(|r| r.ending.words()).collect();
        assert_eq!(one(row, "ended"), ended.join("; "), "{}", what("endings"));
        let budget: Vec<String> = of.iter().map(|r| by_budget(r)).collect();
        assert_eq!(
            one(row, "by-budget"),
            budget.join("; "),
            "{}",
            what("rounds by budget")
        );
    }

    // Each run's own section, found by its heading as it reads.
    for r in runs {
        let s = section(html, &format!("{}, run {}", r.arm, r.run));
        let what = |k: &str| format!("{} run {}'s {k}", r.arm, r.run);
        assert_eq!(one(s, "ended"), r.ending.words(), "{}", what("ending"));
        assert_eq!(one(s, "spent"), dollars(r.spent), "{}", what("spend"));
        shown(
            &one(s, "final"),
            r.figures.final_score,
            0,
            &what("final score"),
        );
        shown(&one(s, "area"), r.figures.area, 1, &what("area"));
        shown(&one(s, "share"), r.figures.share * 100.0, 1, &what("share"));
        assert_eq!(
            one(s, "plateaus"),
            r.figures.plateau_breaks.to_string(),
            "{}",
            what("plateaus broken")
        );
        assert_eq!(
            one(s, "by-budget"),
            by_budget(r),
            "{}",
            what("rounds by budget")
        );

        // The rounds: the team at each, its spend, score, best and ending.
        let rounds = s
            .split("<h3>Rounds</h3>")
            .nth(1)
            .and_then(|t| t.split("</table>").next())
            .expect("a table of rounds");
        let shown_rows: Vec<&str> = rows(rounds).into_iter().skip(1).collect();
        assert_eq!(shown_rows.len(), r.rounds.len(), "{}", what("rounds"));
        for (row, round) in shown_rows.iter().zip(&r.rounds) {
            let n = round.round;
            assert_eq!(one(row, "r-round"), n.to_string(), "{}", what("round"));
            assert_eq!(
                one(row, "r-spent"),
                format!("${}", dollars(round.spent)),
                "round {n}"
            );
            assert_eq!(
                one(row, "r-in"),
                format!("${}", dollars(round.round_spent)),
                "round {n}"
            );
            let score = one(row, "r-score");
            match (round.score, &round.eval_failed) {
                (Some(v), _) => shown(&score, v, 0, &what(&format!("round {n}'s score"))),
                (None, Some(why)) => assert_eq!(score, format!("none: {why}"), "round {n}"),
                (None, None) => assert_eq!(score, "–", "round {n}"),
            }
            shown(
                &one(row, "r-best"),
                round.best,
                0,
                &what(&format!("round {n}'s best")),
            );
            let team = if round.team.is_empty() {
                "no lead yet".to_owned()
            } else {
                round.team.join("; ")
            };
            assert_eq!(
                one(row, "r-team"),
                team,
                "{}",
                what(&format!("team at round {n}"))
            );
            assert_eq!(one(row, "r-ended"), round.ended.words(), "round {n}");
        }

        // Each change to the team, with its signals.
        let changes: Vec<&str> = s
            .split("<h3>The team's changes</h3>")
            .nth(1)
            .and_then(|t| t.split("</table>").next())
            .map(|t| rows(t).into_iter().skip(1).collect())
            .unwrap_or_default();
        assert_eq!(
            changes.len(),
            r.team_changes.len(),
            "{}",
            what("team changes")
        );
        for (row, c) in changes.iter().zip(&r.team_changes) {
            let round = c.round.map_or("–".to_owned(), |n| n.to_string());
            assert_eq!(one(row, "c-round"), round, "{}", what("change's round"));
            assert_eq!(one(row, "c-by"), c.by, "{}", what("change's maker"));
            assert_eq!(
                one(row, "c-steps"),
                c.steps.join("; "),
                "{}",
                what("change")
            );
            assert_eq!(one(row, "c-why"), c.why, "{}", what("change's reason"));
            assert_eq!(
                one(row, "c-signals"),
                c.signals.join("; "),
                "{}",
                what("signals")
            );
        }

        // What the operator did.
        let acts: Vec<&str> = s
            .split("<h3>What the operator did</h3>")
            .nth(1)
            .and_then(|t| t.split("</table>").next())
            .map(|t| rows(t).into_iter().skip(1).collect())
            .unwrap_or_default();
        assert_eq!(acts.len(), r.operator.len(), "{}", what("operator's acts"));
        for (row, a) in acts.iter().zip(&r.operator) {
            let round = a.round.map_or("–".to_owned(), |n| n.to_string());
            assert_eq!(one(row, "o-round"), round, "{}", what("act's round"));
            assert_eq!(one(row, "o-what"), a.what, "{}", what("act"));
            assert_eq!(one(row, "o-did"), a.did, "{}", what("act"));
            assert_eq!(
                one(row, "o-waited"),
                format!("{} ms", a.waited_ms),
                "{}",
                what("act")
            );
        }
    }
}
