//! Task throughput as the clients word it. The numbers are the daemon's `tasks.throughput`
//! answer, unchanged: the CLI prints them as tab-separated records and the builder's MCP server as
//! a table, so the two cannot differ.

use x100_core::task_history::throughput::{Throughput, label};

/// One record per bucket: start, opened, done, cancelled, reflections closed, open at the end.
/// Then `total` with the same counts, open at the start and open at the end.
pub fn records(t: &Throughput) -> Vec<String> {
    let mut out: Vec<String> = t
        .rows
        .iter()
        .map(|r| {
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                label(t.bucket, r.start),
                r.opened,
                r.done,
                r.cancelled,
                r.reflections_closed,
                r.open_at_end
            )
        })
        .collect();
    let s = &t.totals;
    out.push(format!(
        "total\t{}\t{}\t{}\t{}\t{}\t{}",
        s.opened, s.done, s.cancelled, s.reflections_closed, s.open_at_start, s.open_at_end
    ));
    out
}

/// The series as a Markdown table under a line that says what it counts.
pub fn table(t: &Throughput) -> String {
    let s = &t.totals;
    let mut out = format!(
        "Tasks per {} (UTC), from {} to {} (not included). Done counts a task once, at its first \
         merge. Reflections closed are counted apart and never in done. Open at the start: {}.\n\n\
         | {} | opened | done | cancelled | reflections closed | open at end |\n\
         |---|---:|---:|---:|---:|---:|\n",
        t.bucket,
        label(t.bucket, t.from),
        label(t.bucket, t.to),
        s.open_at_start,
        t.bucket,
    );
    for r in &t.rows {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            label(t.bucket, r.start),
            r.opened,
            r.done,
            r.cancelled,
            r.reflections_closed,
            r.open_at_end
        ));
    }
    out.push_str(&format!(
        "| total | {} | {} | {} | {} | {} |\n",
        s.opened, s.done, s.cancelled, s.reflections_closed, s.open_at_end
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::task_history::throughput::{Bucket, Row, Totals};
    use x100_core::time::Timestamp;

    const DAY: u64 = 86_400_000;
    const DEC_1: u64 = 1_796_083_200_000;

    fn sample() -> Throughput {
        let row = |n: u64, c: [u32; 5]| Row {
            start: Timestamp::from_millis(DEC_1 + n * DAY),
            opened: c[0],
            done: c[1],
            cancelled: c[2],
            reflections_closed: c[3],
            open_at_end: c[4],
        };
        Throughput {
            bucket: Bucket::Day,
            from: Timestamp::from_millis(DEC_1),
            to: Timestamp::from_millis(DEC_1 + 2 * DAY),
            rows: vec![row(0, [4, 1, 1, 1, 3]), row(1, [2, 2, 2, 0, 1])],
            totals: Totals {
                opened: 6,
                done: 3,
                cancelled: 3,
                reflections_closed: 1,
                open_at_start: 2,
                open_at_end: 1,
            },
        }
    }

    #[test]
    fn records_are_one_per_bucket_then_the_total() {
        assert_eq!(
            records(&sample()),
            [
                "2026-12-01\t4\t1\t1\t1\t3",
                "2026-12-02\t2\t2\t2\t0\t1",
                "total\t6\t3\t3\t1\t2\t1",
            ]
        );
    }

    #[test]
    fn the_table_says_what_it_counts() {
        assert_eq!(
            table(&sample()),
            "Tasks per day (UTC), from 2026-12-01 to 2026-12-03 (not included). Done counts a \
             task once, at its first merge. Reflections closed are counted apart and never in \
             done. Open at the start: 2.\n\n\
             | day | opened | done | cancelled | reflections closed | open at end |\n\
             |---|---:|---:|---:|---:|---:|\n\
             | 2026-12-01 | 4 | 1 | 1 | 1 | 3 |\n\
             | 2026-12-02 | 2 | 2 | 2 | 0 | 1 |\n\
             | total | 6 | 3 | 3 | 1 | 1 |\n"
        );
    }
}
