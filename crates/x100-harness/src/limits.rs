use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{Span, ToSpan, Zoned};
use x100_core::capacity::UsageWindow;
use x100_core::money::Percent;
use x100_core::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limit {
    pub window: Option<String>,
    pub resets_at: Option<Timestamp>,
    pub spares: Vec<String>,
}

pub fn read_limit(said: &str, now: Timestamp) -> Limit {
    read_limit_in(said, now, &TimeZone::system())
}

pub fn read_limit_in(said: &str, now: Timestamp, zone: &TimeZone) -> Limit {
    let text = said.to_lowercase();
    let spares = if text.contains(THIRD_PARTY) {
        vec!["gemini".to_owned()]
    } else {
        Vec::new()
    };
    Limit {
        window: window_named(&text),
        resets_at: reset_named(&text, now, zone),
        spares,
    }
}

const THIRD_PARTY: &str = "third-party quota";

pub(crate) fn quota_notice(text: &str) -> bool {
    let text = text.trim();
    text.starts_with('\u{26a0}') && text.to_lowercase().contains("quota reached")
}

pub(crate) fn looks_like_usage_limit(text: &str) -> bool {
    let text = text.to_lowercase();
    if text.contains("not your usage limit") || usage_warning(&text) {
        return false;
    }
    text.contains("limit")
        && (text.contains("usage") || text.contains("hit your") || text.contains("reset"))
}

fn usage_warning(text: &str) -> bool {
    let text = text.replace('\u{2019}', "'");
    ["you've used ", "you have used "].iter().any(|start| {
        text.split(start).skip(1).any(|rest| {
            rest.split_once("% of your")
                .is_some_and(|(n, _)| n.trim().parse::<f64>().is_ok())
        })
    })
}

pub(crate) fn limit_notice(line: &str) -> bool {
    const STARTS: [&str; 9] = [
        "you've hit your",
        "you have hit your",
        "you've reached your",
        "you have reached your",
        "claude usage limit",
        "claude ai usage limit",
        "5-hour limit",
        "weekly limit",
        "session limit",
    ];
    let text = line
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
        .replace('\u{2019}', "'");
    STARTS.iter().any(|s| text.starts_with(s)) && looks_like_usage_limit(&text)
}

pub(crate) fn window_name(key: &str) -> String {
    match key {
        "five_hour" => "5-hour".into(),
        "seven_day" => "7-day".into(),
        other => match other.strip_prefix("seven_day_") {
            Some(model) => format!("7-day {}", capitalised(model)),
            None => other.replace('_', " "),
        },
    }
}

pub(crate) fn window_of_minutes(minutes: i64) -> Option<String> {
    match minutes {
        m if m > 0 && m % 1440 == 0 => Some(format!("{}-day", m / 1440)),
        m if m > 0 && m % 60 == 0 => Some(format!("{}-hour", m / 60)),
        _ => None,
    }
}

pub(crate) fn window(name: String, used: f64, resets_at_secs: Option<i64>) -> UsageWindow {
    UsageWindow {
        name,
        used: Percent::clamped(used),
        resets_at: resets_at_secs
            .and_then(|s| u64::try_from(s).ok())
            .map(|s| Timestamp::from_millis(s.saturating_mul(1000))),
        models: None,
    }
}

pub(crate) fn spent_reset(windows: &[UsageWindow]) -> Option<Timestamp> {
    windows
        .iter()
        .filter(|w| w.resets_at.is_some())
        .max_by_key(|w| w.used)
        .and_then(|w| w.resets_at)
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().chain(chars).collect::<String>()
    })
}

fn window_named(text: &str) -> Option<String> {
    let weekly = text.contains("weekly") || text.contains("7-day") || text.contains("seven-day");
    if weekly {
        return Some(
            match ["opus", "sonnet"].iter().find(|m| text.contains(*m)) {
                Some(model) => format!("7-day {}", capitalised(model)),
                None => "7-day".into(),
            },
        );
    }
    if text.contains("5-hour") || text.contains("five-hour") || text.contains("session limit") {
        return Some("5-hour".into());
    }
    if text.contains(THIRD_PARTY) {
        return Some("third-party".into());
    }
    None
}

fn reset_named(text: &str, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
    let at = ["resets", "reset at", "reset", "try again"]
        .iter()
        .find_map(|w| text.find(w).map(|i| &text[i + w.len()..]))?;
    let at = at.trim_start_matches([' ', ':']).trim_start();
    let now = jiff::Timestamp::from_millisecond(i64::try_from(now.as_millis()).ok()?).ok()?;
    let zone = match named_zone(at) {
        Zone::Named(z) => z,
        Zone::Unknown => return None,
        Zone::None => zone.clone(),
    };
    let now = now.to_zoned(zone);
    let reset = match at.strip_prefix("in ") {
        Some(delay) => now.checked_add(span(delay)?).ok()?,
        None => clock_time(at.trim_start_matches("at ").trim_start_matches("on "), &now)?,
    };
    u64::try_from(reset.timestamp().as_millisecond())
        .ok()
        .map(Timestamp::from_millis)
}

const LONGEST_DELAY_SECS: i64 = 31 * 24 * 3600;

fn span(text: &str) -> Option<Span> {
    let secs = packed(text).or_else(|| spelled(text))?;
    if !(0..=LONGEST_DELAY_SECS).contains(&secs) {
        return None;
    }
    Span::new().try_seconds(secs).ok()
}

fn unit_secs(unit: &str) -> Option<i64> {
    if unit.starts_with("day") || unit == "d" {
        Some(24 * 3600)
    } else if unit.starts_with("hour") || unit.starts_with("hr") || unit == "h" {
        Some(3600)
    } else if unit.starts_with("min") || unit == "m" {
        Some(60)
    } else if unit.starts_with("sec") || unit == "s" {
        Some(1)
    } else {
        None
    }
}

fn packed(text: &str) -> Option<i64> {
    let word = text.split_whitespace().next()?;
    let word = word.trim_end_matches(['.', ',', ';', ')']);
    let mut secs: i64 = 0;
    let mut digits = String::new();
    let mut found = false;
    for c in word.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        let per = unit_secs(&c.to_string())?;
        let n: i64 = digits.parse().ok()?;
        digits.clear();
        secs = secs.checked_add(n.checked_mul(per)?)?;
        if secs > LONGEST_DELAY_SECS {
            return None;
        }
        found = true;
    }
    (found && digits.is_empty()).then_some(secs)
}

fn spelled(text: &str) -> Option<i64> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ',' || c == '.')
        .filter(|w| !w.is_empty() && *w != "and")
        .collect();
    let mut secs: i64 = 0;
    let mut found = false;
    for pair in words.windows(2) {
        let Ok(n) = pair[0].parse::<i64>() else {
            continue;
        };
        let Some(per) = unit_secs(pair[1]).filter(|_| pair[1].len() > 1) else {
            continue;
        };
        if n < 0 {
            return None;
        }
        secs = secs.checked_add(n.checked_mul(per)?)?;
        if secs > LONGEST_DELAY_SECS {
            return None;
        }
        found = true;
    }
    found.then_some(secs)
}

enum Zone {
    Named(TimeZone),
    Unknown,
    None,
}

fn named_zone(text: &str) -> Zone {
    let Some(open) = text.find('(') else {
        return Zone::None;
    };
    let Some(close) = text[open..].find(')').map(|c| open + c) else {
        return Zone::None;
    };
    let name = text[open + 1..close].trim();
    if !name.contains('/') || name.contains(' ') {
        return Zone::None;
    }
    let titled: Vec<String> = name.split('/').map(capitalised).collect();
    TimeZone::get(name)
        .or_else(|_| TimeZone::get(&titled.join("/")))
        .map_or(Zone::Unknown, Zone::Named)
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn clock_time(text: &str, now: &Zoned) -> Option<Zoned> {
    let mut rest = text;
    let mut date = None;
    if let Some(month) = MONTHS.iter().position(|m| rest.starts_with(m)) {
        let after = rest.trim_start_matches(char::is_alphabetic).trim_start();
        let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
        let day: i8 = digits.parse().ok()?;
        rest = after[digits.len()..].trim_start_matches([',', ' ']);
        rest = rest.trim_start_matches("at ").trim_start();
        let month = i8::try_from(month + 1).ok()?;
        date = Some(Date::new(now.year(), month, day).ok()?);
    }
    let time = time_of_day(rest)?;
    let zone = now.time_zone().clone();
    match date {
        Some(d) => {
            let mut at = d.to_datetime(time).to_zoned(zone.clone()).ok()?;
            let half_a_year_ago = now.timestamp().checked_sub((183 * 24).hours()).ok()?;
            if at.timestamp() < half_a_year_ago {
                let next = Date::new(d.year().checked_add(1)?, d.month(), d.day()).ok()?;
                at = next.to_datetime(time).to_zoned(zone).ok()?;
            }
            Some(at)
        }
        None => {
            let today = now.date().to_datetime(time).to_zoned(zone.clone()).ok()?;
            if today.timestamp() > now.timestamp() {
                Some(today)
            } else {
                let tomorrow = now.date().tomorrow().ok()?;
                tomorrow.to_datetime(time).to_zoned(zone).ok()
            }
        }
    }
}

fn time_of_day(text: &str) -> Option<Time> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    let mut hour: i8 = digits.parse().ok()?;
    let mut rest = &text[digits.len()..];
    let mut minute: i8 = 0;
    if let Some(after) = rest.strip_prefix(':') {
        let m: String = after.chars().take_while(char::is_ascii_digit).collect();
        minute = m.parse().ok()?;
        rest = &after[m.len()..];
    }
    let rest = rest.trim_start();
    let pm = rest.starts_with("pm") || rest.starts_with("p.m");
    let am = rest.starts_with("am") || rest.starts_with("a.m");
    match (am, pm) {
        (true, _) if hour == 12 => hour = 0,
        (_, true) if hour < 12 => hour += 12,
        (false, false)
            if digits.len() <= 2 && minute == 0 && !text[digits.len()..].starts_with(':') =>
        {
            return None;
        }
        _ => {}
    }
    Time::new(hour, minute, 0, 0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone() -> TimeZone {
        TimeZone::get("America/Los_Angeles").unwrap()
    }

    fn now() -> Timestamp {
        let z = Date::new(2026, 11, 16)
            .unwrap()
            .to_datetime(Time::new(9, 0, 0, 0).unwrap())
            .to_zoned(zone())
            .unwrap();
        Timestamp::from_millis(z.timestamp().as_millisecond() as u64)
    }

    fn local(month: i8, day: i8, hour: i8, minute: i8) -> Timestamp {
        let z = Date::new(2026, month, day)
            .unwrap()
            .to_datetime(Time::new(hour, minute, 0, 0).unwrap())
            .to_zoned(zone())
            .unwrap();
        Timestamp::from_millis(z.timestamp().as_millisecond() as u64)
    }

    fn read(said: &str) -> Limit {
        read_limit_in(said, now(), &zone())
    }

    const CHICAGO: &str = "You've hit your 5-hour limit \u{b7} resets 1:20pm (America/Chicago)";

    #[test]
    fn the_limit_three_builders_hit_names_its_own_time_zone() {
        assert_eq!(
            read(CHICAGO),
            Limit {
                window: Some("5-hour".into()),
                resets_at: Some(local(11, 16, 11, 20)),
                spares: Vec::new(),
            }
        );
    }

    #[test]
    fn the_two_messages_claude_code_stopped_with() {
        assert_eq!(
            read("You've hit your 5-hour limit \u{b7} resets 11pm"),
            Limit {
                window: Some("5-hour".into()),
                resets_at: Some(local(11, 16, 23, 0)),
                spares: Vec::new(),
            }
        );
        assert_eq!(
            read("You've hit your weekly limit \u{b7} resets Nov 16, 11pm"),
            Limit {
                window: Some("7-day".into()),
                resets_at: Some(local(11, 16, 23, 0)),
                spares: Vec::new(),
            }
        );
    }

    #[test]
    fn times_and_dates_in_the_other_forms() {
        let at = |said| read(said).resets_at;
        assert_eq!(at("resets 3am"), Some(local(11, 17, 3, 0)));
        assert_eq!(at("resets 11:30 pm"), Some(local(11, 16, 23, 30)));
        assert_eq!(at("resets 12pm"), Some(local(11, 16, 12, 0)));
        assert_eq!(at("resets 12am"), Some(local(11, 17, 0, 0)));
        assert_eq!(
            at("Your limit will reset at 21:15"),
            Some(local(11, 16, 21, 15))
        );
        assert_eq!(at("resets Dec 2, 9am"), Some(local(12, 2, 9, 0)));
        assert_eq!(
            at("try again in 2 hours 5 minutes"),
            Some(local(11, 16, 11, 5))
        );
        let london =
            read("Claude usage limit reached. Your limit will reset at 6pm (Europe/London)");
        assert_eq!(london.resets_at, Some(local(11, 16, 10, 0)));
        assert_eq!(at("You've hit your limit"), None);
        assert_eq!(at("resets soon"), None);
    }

    #[test]
    fn a_date_long_past_this_year_is_next_years() {
        let jan = read("resets Jan 3, 9am").resets_at.unwrap();
        let z = Date::new(2027, 1, 3)
            .unwrap()
            .to_datetime(Time::new(9, 0, 0, 0).unwrap())
            .to_zoned(zone())
            .unwrap();
        assert_eq!(jan.as_millis() as i64, z.timestamp().as_millisecond());
    }

    #[test]
    fn windows_by_their_words_and_their_keys() {
        assert_eq!(
            read("You've hit your session limit").window.as_deref(),
            Some("5-hour")
        );
        assert_eq!(
            read("You've hit your Opus weekly limit").window.as_deref(),
            Some("7-day Opus")
        );
        assert_eq!(read("You've hit your limit").window, None);
        assert_eq!(window_name("five_hour"), "5-hour");
        assert_eq!(window_name("seven_day_opus"), "7-day Opus");
        assert_eq!(window_of_minutes(10080).as_deref(), Some("7-day"));
        assert_eq!(window_of_minutes(300).as_deref(), Some("5-hour"));
    }

    #[test]
    fn delays_a_provider_could_not_mean_are_unreadable_not_a_panic() {
        let at = |said: &str| read(said).resets_at;
        for said in [
            "try again in 99999999999 days",
            "try again in 9223372036854775807 minutes",
            "try again in 4611686018427387904 hours",
            "try again in -5 hours",
            "try again in 32 days",
            "try again in 30 days 2 days",
        ] {
            assert_eq!(at(said), None, "{said}");
        }
        assert_eq!(
            at("try again in 31 days"),
            Some(now() + std::time::Duration::from_secs(31 * 24 * 3600))
        );
        assert_eq!(at("try again in 0 minutes"), Some(now()));
        assert_eq!(at("resets 3pm ("), Some(local(11, 16, 15, 0)));
        for said in [
            "resets 99pm",
            "resets 25:00",
            "resets 11:99pm",
            "resets nov 99, 11pm",
            "resets nov 300, 11pm",
            "resets 9999999999999999999pm",
            "resets (",
        ] {
            assert_eq!(at(said), None, "{said}");
        }
    }

    #[test]
    fn a_zone_this_machine_does_not_know_makes_the_time_unreadable() {
        assert_eq!(read("resets 1:20pm (Mars/Olympus_Mons)").resets_at, None);
        assert_eq!(
            read("resets 1:20pm (or later)").resets_at,
            Some(local(11, 16, 13, 20))
        );
    }

    const THIRD_PARTY_QUOTA: &str =
        include_str!("../fixtures/failures/antigravity-third-party-quota.txt");

    #[test]
    fn antigravitys_third_party_quota_names_its_window_its_reset_and_spares_gemini() {
        let secs = |h: u64, m: u64, s: u64| std::time::Duration::from_secs(h * 3600 + m * 60 + s);
        let expected = [
            secs(126, 29, 45),
            secs(125, 45, 49),
            secs(130, 21, 34),
            secs(0, 24, 59),
        ];
        let lines: Vec<&str> = THIRD_PARTY_QUOTA.lines().collect();
        assert_eq!(lines.len(), expected.len());
        for (said, after) in lines.into_iter().zip(expected) {
            assert!(quota_notice(said), "{said}");
            assert!(quota_notice(&format!("\n\n{said}\n")), "{said}");
            assert_eq!(
                read(said),
                Limit {
                    window: Some("third-party".into()),
                    resets_at: Some(now() + after),
                    spares: vec!["gemini".into()],
                },
                "{said}"
            );
        }
    }

    #[test]
    fn an_answer_that_talks_about_a_quota_is_not_antigravitys_notice() {
        assert!(!quota_notice(
            "The tests pass. Note that the API quota reached its daily cap in staging."
        ));
        assert!(!quota_notice("Third-party quota reached."));
        assert!(!quota_notice("\u{26a0} The build is slow."));
    }

    #[test]
    fn packed_delays_as_antigravity_writes_them() {
        let at = |said: &str| read(said).resets_at;
        let secs = |n: u64| Some(now() + std::time::Duration::from_secs(n));
        assert_eq!(at("Resets in 45s."), secs(45));
        assert_eq!(at("Resets in 2d3h."), secs(2 * 86_400 + 3 * 3600));
        assert_eq!(at("Resets in 1h."), secs(3600));
        assert_eq!(at("try again in 2 hours 5 minutes"), secs(2 * 3600 + 300));
        assert_eq!(at("Resets in 745h."), None, "past a month");
        assert_eq!(at("Resets in 12x."), None);
        assert_eq!(at("Resets in 12."), None);
        assert!(
            read("You've hit your 5-hour limit \u{b7} resets 11pm")
                .spares
                .is_empty()
        );
    }

    #[test]
    fn a_screen_line_is_a_limit_only_if_it_begins_as_claude_codes_notice() {
        let notices = [
            "You've hit your 5-hour limit \u{b7} resets 11pm",
            "  \u{23bf}  You've hit your weekly limit \u{b7} resets Nov 16, 11pm",
            "\u{25cf} You\u{2019}ve hit your session limit \u{b7} resets 3pm",
            "Claude usage limit reached. Your limit will reset at 3pm",
            "5-hour limit reached \u{2219} resets 3pm",
        ];
        for line in notices {
            assert!(limit_notice(line), "a notice: {line}");
        }
        let others = [
            "Waiting for connection: Login 7-day usage limit 100%, resets Dec 1, 1am",
            "- Usage instead of Budget: one optional project usage limit, reset weekly",
            "> the weekly limit resets on Monday, so hold new work",
            "fn looks_like_usage_limit(text: &str) -> bool {",
            "\u{23bf}  You've used 93% of your weekly limit \u{b7} resets 11pm (America/Chicago)",
        ];
        for line in others {
            assert!(!limit_notice(line), "not a notice: {line}");
        }
    }

    #[test]
    fn usage_limits_are_told_from_other_errors() {
        let limits = [
            "You've hit your 5-hour limit \u{b7} resets 11pm",
            "You've hit your weekly limit \u{b7} resets Nov 16, 11pm",
            CHICAGO,
            "You've hit your session limit \u{b7} resets 3pm",
            "Claude usage limit reached. Your limit will reset at 3pm",
            "5-hour limit reached \u{2219} resets 3pm",
            "You've reached your usage limit, resets 3pm",
            "You've reached your usage limit. Try again later",
        ];
        let others = [
            "API Error: Server is temporarily limiting requests (not your usage limit) \u{b7} \
             rate_limit_error",
            "Server is temporarily limiting requests (not your usage limit)",
            "API Error: 500 fake api_error. This is a server-side issue",
            "Please run /login \u{b7} API Error: 401",
            "Prompt is too long",
            "You've used 93% of your weekly limit \u{b7} resets 11pm (America/Chicago)",
            "You\u{2019}ve used 89% of your 5-hour limit \u{b7} resets 3pm",
        ];
        for said in limits {
            assert!(looks_like_usage_limit(said), "a limit: {said}");
        }
        for said in others {
            assert!(!looks_like_usage_limit(said), "not a limit: {said}");
        }
    }
}
