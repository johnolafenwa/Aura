// Expand repeating calendar rules and find clashes in each room. See ../../SPEC.md.
use std::collections::{HashMap, HashSet};

const DAYS_AHEAD: i64 = 730;
const ROOMS: i64 = 20;
const MOD: i64 = 1000000007;
const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy)]
struct Date {
    year: i64,
    month: i64,
    day: i64,
}

enum Frequency {
    Daily,
    Weekly(Vec<i64>),
    MonthlyOnDay(i64),
    MonthlyOnWeekday { nth: i64, weekday: i64 },
    Yearly,
}

struct Rule {
    frequency: Frequency,
    interval: i64,
    count: Option<i64>,
    until: Option<i64>,
}

struct Series {
    room: String,
    start: i64,
    minute: i64,
    length: i64,
    rule: Rule,
    excluded: HashSet<i64>,
}

struct Event {
    room: String,
    day: i64,
    minute: i64,
    end: i64,
}

fn days_from_date(date: Date) -> i64 {
    let year = if date.month <= 2 { date.year - 1 } else { date.year };
    let era = year / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((date.month + 9) % 12) + 2) / 5 + date.day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146097 + day_of_era - 719468
}

fn date_from_days(days: i64) -> Date {
    let shifted = days + 719468;
    let era = shifted / 146097;
    let day_of_era = shifted - era * 146097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    Date { year, month, day }
}

fn weekday_of(days: i64) -> i64 {
    // 1 January 1970 was a Thursday.
    (days + 3) % 7
}

fn days_in_month(year: i64, month: i64) -> i64 {
    if month == 12 {
        return 31;
    }
    days_from_date(Date { year, month: month + 1, day: 1 }) - days_from_date(Date { year, month, day: 1 })
}

fn show_date(days: i64) -> String {
    let date = date_from_days(days);
    format!("{:04}{:02}{:02}", date.year, date.month, date.day)
}

fn parse_number(text: &str) -> Result<i64, String> {
    text.parse().map_err(|error| format!("{error}"))
}

fn parse_date(text: &str) -> Result<i64, String> {
    let year = parse_number(&text[0..4])?;
    let month = parse_number(&text[4..6])?;
    let day = parse_number(&text[6..8])?;
    Ok(days_from_date(Date { year, month, day }))
}

fn parse_weekday(text: &str) -> Result<i64, String> {
    match WEEKDAYS.iter().position(|name| *name == text) {
        Some(number) => Ok(number as i64),
        None => Err(format!("unknown weekday {text}")),
    }
}

fn parse_rule(text: &str) -> Result<Rule, String> {
    let mut frequency = "";
    let mut interval = 1;
    let mut count = None;
    let mut until = None;
    let mut month_day = 1;
    let mut nth = 0;
    let mut weekdays = Vec::new();
    for part in text.split(';') {
        let Some((name, value)) = part.split_once('=') else {
            return Err(format!("expected NAME=VALUE, found {part}"));
        };
        match name {
            "FREQ" => frequency = value,
            "INTERVAL" => interval = parse_number(value)?,
            "COUNT" => count = Some(parse_number(value)?),
            "UNTIL" => until = Some(parse_date(value)?),
            "BYMONTHDAY" => month_day = parse_number(value)?,
            "BYDAY" => {
                for day in value.split(',') {
                    if day.len() == 3 {
                        nth = parse_number(&day[0..1])?;
                        weekdays.push(parse_weekday(&day[1..])?);
                    } else {
                        weekdays.push(parse_weekday(day)?);
                    }
                }
            }
            _ => return Err(format!("unknown part {name}")),
        }
    }
    let frequency = match frequency {
        "DAILY" => Frequency::Daily,
        "WEEKLY" => Frequency::Weekly(weekdays),
        "MONTHLY" if nth > 0 => Frequency::MonthlyOnWeekday { nth, weekday: weekdays[0] },
        "MONTHLY" => Frequency::MonthlyOnDay(month_day),
        "YEARLY" => Frequency::Yearly,
        _ => return Err(format!("unknown frequency {frequency}")),
    };
    Ok(Rule { frequency, interval, count, until })
}

fn parse_series(line: &str) -> Result<Series, String> {
    let fields: Vec<&str> = line.split('|').collect();
    let mut excluded = HashSet::new();
    if !fields[5].is_empty() {
        for text in fields[5].split(',') {
            excluded.insert(parse_date(text)?);
        }
    }
    Ok(Series {
        room: fields[0].to_string(),
        start: parse_date(fields[1])?,
        minute: parse_number(fields[2])?,
        length: parse_number(fields[3])?,
        rule: parse_rule(fields[4])?,
        excluded,
    })
}

fn candidates(series: &Series, step: i64) -> Vec<i64> {
    // The days of one period, in order. A period can have none, such as 30 February.
    let start = date_from_days(series.start);
    match &series.rule.frequency {
        Frequency::Daily => vec![series.start + step],
        Frequency::Weekly(weekdays) => {
            let monday = series.start - weekday_of(series.start) + step * 7;
            weekdays.iter().map(|weekday| monday + weekday).collect()
        }
        Frequency::MonthlyOnDay(day) => {
            let month = start.month - 1 + step;
            let year = start.year + month / 12;
            if *day > days_in_month(year, month % 12 + 1) {
                return Vec::new();
            }
            vec![days_from_date(Date { year, month: month % 12 + 1, day: *day })]
        }
        Frequency::MonthlyOnWeekday { nth, weekday } => {
            let month = start.month - 1 + step;
            let first = days_from_date(Date { year: start.year + month / 12, month: month % 12 + 1, day: 1 });
            vec![first + (weekday - weekday_of(first) + 7) % 7 + (nth - 1) * 7]
        }
        Frequency::Yearly => {
            let year = start.year + step;
            if start.day > days_in_month(year, start.month) {
                return Vec::new();
            }
            vec![days_from_date(Date { year, month: start.month, day: start.day })]
        }
    }
}

fn expand(series: &Series, horizon: i64, events: &mut Vec<Event>) -> i64 {
    let last = series.rule.until.map_or(horizon, |until| until.min(horizon));
    let mut left = series.rule.count.unwrap_or(DAYS_AHEAD * 2);
    let mut skipped = 0;
    let mut step = 0;
    // No period is shorter than a day, so this many steps always pass the horizon.
    while step <= DAYS_AHEAD {
        for day in candidates(series, step) {
            if day < series.start {
                continue;
            }
            if day > last || left == 0 {
                return skipped;
            }
            left -= 1;
            if series.excluded.contains(&day) {
                skipped += 1;
            } else {
                events.push(Event { room: series.room.clone(), day, minute: series.minute, end: series.minute + series.length });
            }
        }
        step += series.rule.interval;
    }
    skipped
}

fn make_line(rng: &mut Rng, first_day: i64) -> String {
    let start = first_day + rng.next() % 365;
    let mut rule = match rng.next() % 5 {
        0 => format!("FREQ=DAILY;INTERVAL={}", 1 + rng.next() % 10),
        1 => {
            let mut names = Vec::new();
            let chosen = 1 + rng.next() % 31;
            for (day, name) in WEEKDAYS[..5].iter().enumerate() {
                if chosen >> day & 1 == 1 {
                    names.push(*name);
                }
            }
            format!("FREQ=WEEKLY;INTERVAL={};BYDAY={}", 1 + rng.next() % 3, names.join(","))
        }
        2 => format!("FREQ=MONTHLY;INTERVAL={};BYMONTHDAY={}", 1 + rng.next() % 2, 1 + rng.next() % 31),
        3 => format!("FREQ=MONTHLY;BYDAY={}{}", 1 + rng.next() % 4, WEEKDAYS[rng.next() as usize % 5]),
        _ => "FREQ=YEARLY".to_string(),
    };
    match rng.next() % 3 {
        0 => rule += &format!(";COUNT={}", 2 + rng.next() % 40),
        1 => rule += &format!(";UNTIL={}", show_date(start + 30 + rng.next() % 500)),
        _ => {}
    }
    let mut excluded = Vec::new();
    for _ in 0..rng.next() % 4 {
        excluded.push(show_date(start + rng.next() % 60));
    }
    let minute = 480 + rng.next() % 36 * 15;
    let length = 15 + rng.next() % 6 * 15;
    format!("room-{}|{}|{minute}|{length}|{rule}|{}", rng.next() % ROOMS, show_date(start), excluded.join(","))
}

fn count_overlaps(events: &[Event]) -> i64 {
    // Events are in time order. Each room keeps the end of its latest event.
    let mut busy_until: HashMap<String, (i64, i64)> = HashMap::new();
    let mut overlaps = 0;
    for event in events {
        let mut end = event.end;
        if let Some(&(day, latest)) = busy_until.get(&event.room) {
            if day == event.day {
                if event.minute < latest {
                    overlaps += 1;
                }
                end = end.max(latest);
            }
        }
        busy_until.insert(event.room.clone(), (event.day, end));
    }
    overlaps
}

fn main() {
    let rules: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: recurring_calendar <rules>");
    let mut rng = Rng { state: 8123 };
    let first_day = days_from_date(Date { year: 2026, month: 1, day: 1 });
    let horizon = first_day + DAYS_AHEAD;
    let mut events = Vec::new();
    let mut skipped = 0;
    let mut failed = 0;
    for _ in 0..rules {
        let line = make_line(&mut rng, first_day);
        match parse_series(&line) {
            Ok(series) => skipped += expand(&series, horizon, &mut events),
            Err(_) => failed += 1,
        }
    }
    events.sort_by_key(|event| (event.day, event.minute));
    let overlaps = count_overlaps(&events);

    let mut by_day = vec![0; DAYS_AHEAD as usize + 1];
    let mut checksum = 0;
    for event in &events {
        by_day[(event.day - first_day) as usize] += 1;
        checksum = (checksum * 31 + event.day * 7 + event.minute + event.end + event.room.len() as i64) % MOD;
    }
    let mut busiest = 0;
    for (day, count) in by_day.iter().enumerate() {
        if *count > by_day[busiest] {
            busiest = day;
        }
    }
    println!(
        "recurring_calendar rules={rules} failed={failed} events={} excluded={skipped} overlaps={overlaps} busiest={}:{} checksum={checksum}",
        events.len(),
        show_date(first_day + busiest as i64),
        by_day[busiest]
    );
}
