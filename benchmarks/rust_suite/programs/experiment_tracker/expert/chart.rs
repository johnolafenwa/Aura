//! Line charts as SVG.

use crate::ast::Chart;
use crate::error::{Fault, Result};
use crate::expr::{bind_filter, Evaluator};
use crate::number::{push_place, r9, real_text};
use crate::query::group;
use crate::series::{smooth, thin};
use crate::tracker::Run;
use crate::value::{escaped, Value};
use std::fmt::Write;

const COLOURS: [&str; 10] = [
    "#4477aa", "#ee6677", "#228833", "#ccbb44", "#66ccee", "#aa3377", "#bbbbbb", "#222255",
    "#225522", "#663333",
];
/// How many lines get a label.
const LABELS: usize = 12;
const LEFT: f64 = 60.0;
const TOP: f64 = 40.0;
/// 2^53. Reals from here on are further apart than 1.
const SPARSE: f64 = 9_007_199_254_740_992.0;

/// A point of a line with the edges of its band.
#[derive(Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    low: f64,
    high: f64,
}

struct Line {
    label: String,
    places: Vec<Place>,
}

pub struct Drawing {
    pub svg: String,
    pub lines: usize,
    pub points: usize,
}

/// Draws the chart of some runs. Without anything to draw it is `empty`.
pub fn draw(evaluator: Evaluator, runs: &[&Run], chart: &Chart) -> Result<Drawing> {
    let mut lines = Vec::new();
    if let Some(band) = bind_filter(&chart.band)? {
        let keys = [band];
        for runs in group(evaluator, runs, &keys)? {
            let label = match evaluator.group(&keys[0], &runs)? {
                Value::Missing => "missing".to_string(),
                value => value.cell().unwrap_or_default(),
            };
            let places = band_places(evaluator, &runs, chart)?;
            lines.extend(finish_line(label, places, chart));
        }
    } else {
        for run in runs {
            let places = run_places(evaluator, run, chart)?;
            lines.extend(finish_line(
                format!("{} {}", run.id, run.name),
                places,
                chart,
            ));
        }
    }
    if lines.is_empty() {
        return Err(Fault::Empty);
    }
    Ok(Drawing {
        svg: Plot::new(&lines, chart).svg(&lines, chart),
        lines: lines.len(),
        points: lines.iter().map(|line| line.places.len()).sum(),
    })
}

/// The smoothed points of a run.
fn run_places(evaluator: Evaluator, run: &Run, chart: &Chart) -> Result<Vec<Place>> {
    let Some(series) = run.metrics.get(&chart.metric) else {
        return Ok(Vec::new());
    };
    let points = evaluator.store.good_points(series)?;
    let values = smooth(&points.values, chart.smooth);
    let place = |(step, y): (&u64, f64)| Place {
        x: *step as f64,
        y,
        low: y,
        high: y,
    };
    Ok(points.steps.iter().zip(values).map(place).collect())
}

/// The mean, the lowest and the highest of some runs at each of their steps.
fn band_places(evaluator: Evaluator, runs: &[&Run], chart: &Chart) -> Result<Vec<Place>> {
    let mut columns = Vec::with_capacity(runs.len());
    for run in runs {
        if let Some(series) = run.metrics.get(&chart.metric) {
            let points = evaluator.store.good_points(series)?;
            let values = smooth(&points.values, chart.smooth);
            columns.push((points.steps.clone(), values));
        }
    }
    let count: usize = columns.iter().map(|(steps, _)| steps.len()).sum();
    let last = columns.iter().filter_map(|(steps, _)| steps.last()).max();
    let Some(last) = last.map(|last| *last as usize) else {
        return Ok(Vec::new());
    };
    // Each step has a slot if that is not much more than there are points, else those that
    // are there share a sorted list.
    let mut known: Vec<u64> = Vec::new();
    if last / 4 > count {
        known = columns
            .iter()
            .flat_map(|(steps, _)| steps)
            .copied()
            .collect();
        known.sort_unstable();
        known.dedup();
    }
    let is_dense = known.is_empty();
    let empty = Slot {
        sum: 0.0,
        count: 0,
        low: f64::INFINITY,
        high: f64::NEG_INFINITY,
    };
    let mut slots = vec![empty; if is_dense { last + 1 } else { known.len() }];
    for (steps, values) in &columns {
        let mut next = 0;
        for (step, value) in steps.iter().zip(values) {
            next = if is_dense {
                *step as usize
            } else {
                next + known[next..].partition_point(|other| other < step)
            };
            let slot = &mut slots[next];
            slot.sum += value;
            slot.count += 1;
            slot.low = slot.low.min(*value);
            slot.high = slot.high.max(*value);
        }
    }
    let used = slots.iter().enumerate().filter(|(_, slot)| slot.count > 0);
    let places = used.map(|(i, slot)| Place {
        x: if is_dense { i as f64 } else { known[i] as f64 },
        y: slot.sum / slot.count as f64,
        low: slot.low,
        high: slot.high,
    });
    Ok(places.collect())
}

/// What the runs of a band have at a step.
#[derive(Clone, Copy)]
struct Slot {
    sum: f64,
    count: u32,
    low: f64,
    high: f64,
}

/// Takes the logarithm if the chart has it, and thins the line out. An empty one is nothing.
fn finish_line(label: String, mut places: Vec<Place>, chart: &Chart) -> Option<Line> {
    if chart.log {
        places.retain(|place| place.low > 0.0);
        for place in &mut places {
            for value in [&mut place.y, &mut place.low, &mut place.high] {
                *value = r9(value.log10());
            }
        }
    }
    if places.is_empty() {
        return None;
    }
    let xs: Vec<f64> = places.iter().map(|place| place.x).collect();
    let ys: Vec<f64> = places.iter().map(|place| place.y).collect();
    let kept = thin(&xs, &ys, chart.points);
    Some(Line {
        label,
        places: kept.into_iter().map(|k| places[k]).collect(),
    })
}

/// How steps and values become coordinates.
struct Plot {
    right: f64,
    bottom: f64,
    x: (f64, f64),
    y: (f64, f64),
}

impl Plot {
    fn new(lines: &[Line], chart: &Chart) -> Plot {
        let places = || lines.iter().flat_map(|line| &line.places);
        let mut x = (f64::INFINITY, f64::NEG_INFINITY);
        let mut y = x;
        for place in places() {
            x = (x.0.min(place.x), x.1.max(place.x));
            y = (y.0.min(place.low), y.1.max(place.high));
        }
        if x.0 == x.1 {
            x.1 += if x.0 < SPARSE { 1.0 } else { 1024.0 };
        }
        if y.0 == y.1 {
            y = (y.0 - 0.5, y.1 + 0.5);
        } else {
            let space = (y.1 - y.0) * 0.05;
            y = (y.0 - space, y.1 + space);
        }
        Plot {
            right: f64::from(chart.size.0 - 160),
            bottom: f64::from(chart.size.1 - 40),
            x,
            y,
        }
    }

    fn push_across(&self, out: &mut String, x: f64) {
        let (low, high) = self.x;
        push_place(out, LEFT + (x - low) / (high - low) * (self.right - LEFT));
    }

    fn push_down(&self, out: &mut String, y: f64) {
        let (low, high) = self.y;
        push_place(
            out,
            self.bottom - (y - low) / (high - low) * (self.bottom - TOP),
        );
    }

    fn across(&self, x: f64) -> String {
        let mut out = String::new();
        self.push_across(&mut out, x);
        out
    }

    fn down(&self, y: f64) -> String {
        let mut out = String::new();
        self.push_down(&mut out, y);
        out
    }

    /// Adds points with spaces between them.
    fn push_points(&self, out: &mut String, points: impl Iterator<Item = (f64, f64)>) {
        for (i, (x, y)) in points.enumerate() {
            if i > 0 {
                out.push(' ');
            }
            self.push_across(out, x);
            out.push(',');
            self.push_down(out, y);
        }
    }

    fn svg(&self, lines: &[Line], chart: &Chart) -> String {
        let mut out = String::new();
        // Writing to a string does not fail.
        let _ = self.write(&mut out, lines, chart);
        out
    }

    fn write(&self, out: &mut String, lines: &[Line], chart: &Chart) -> std::fmt::Result {
        let (width, height) = chart.size;
        writeln!(
            out,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
             viewBox=\"0 0 {width} {height}\" font-family=\"sans-serif\" font-size=\"11\">"
        )?;
        writeln!(
            out,
            "<rect width=\"{width}\" height=\"{height}\" fill=\"#ffffff\"/>"
        )?;
        let title = escaped(chart.title.as_ref().unwrap_or(&chart.metric));
        writeln!(
            out,
            "<text x=\"60\" y=\"24\" font-size=\"15\">{title}</text>"
        )?;
        self.write_axes(out, chart.log)?;
        for (line, colour) in lines.iter().zip(COLOURS.iter().cycle()) {
            self.write_line(out, line, colour, chart.band.is_some())?;
        }
        let right = self.right;
        for (i, (line, colour)) in lines
            .iter()
            .zip(COLOURS.iter().cycle())
            .take(LABELS)
            .enumerate()
        {
            let y = TOP + 8.0 + 16.0 * i as f64;
            writeln!(
                out,
                "<line x1=\"{}\" y1=\"{y}\" x2=\"{}\" y2=\"{y}\" stroke=\"{colour}\" stroke-width=\"3\"/>",
                right + 12.0,
                right + 28.0
            )?;
            writeln!(
                out,
                "<text x=\"{}\" y=\"{y}\" dominant-baseline=\"middle\">{}</text>",
                right + 34.0,
                escaped(&line.label)
            )?;
        }
        if lines.len() > LABELS {
            let more = lines.len() - LABELS;
            writeln!(
                out,
                "<text x=\"{}\" y=\"240\">+{more} more</text>",
                right + 12.0
            )?;
        }
        writeln!(out, "</svg>")
    }

    fn write_axes(&self, out: &mut String, log: bool) -> std::fmt::Result {
        let (right, bottom) = (self.right, self.bottom);
        let marks: Vec<(f64, String)> = if log {
            let powers = self.y.0.ceil() as i64..=self.y.1.floor() as i64;
            powers.map(|k| (k as f64, format!("1e{k}"))).collect()
        } else {
            ticks(self.y.0, self.y.1)
                .into_iter()
                .map(|y| (y, real_text(y)))
                .collect()
        };
        for (y, label) in marks {
            let y = self.down(y);
            writeln!(
                out,
                "<line x1=\"60\" y1=\"{y}\" x2=\"{right}\" y2=\"{y}\" stroke=\"#dddddd\"/>"
            )?;
            writeln!(
                out,
                "<text x=\"54\" y=\"{y}\" text-anchor=\"end\" dominant-baseline=\"middle\">{label}</text>"
            )?;
        }
        for x in ticks(self.x.0, self.x.1) {
            let (x, label) = (self.across(x), real_text(x));
            writeln!(
                out,
                "<line x1=\"{x}\" y1=\"{bottom}\" x2=\"{x}\" y2=\"{}\" stroke=\"#888888\"/>",
                bottom + 4.0
            )?;
            writeln!(
                out,
                "<text x=\"{x}\" y=\"{}\" text-anchor=\"middle\">{label}</text>",
                bottom + 18.0
            )?;
        }
        writeln!(
            out,
            "<path d=\"M60,40V{bottom}H{right}\" fill=\"none\" stroke=\"#888888\"/>"
        )
    }

    fn write_line(
        &self,
        out: &mut String,
        line: &Line,
        colour: &str,
        band: bool,
    ) -> std::fmt::Result {
        let places = &line.places;
        if band {
            let upper = places.iter().map(|place| (place.x, place.high));
            let lower = places.iter().rev().map(|place| (place.x, place.low));
            out.push_str("<polygon points=\"");
            self.push_points(out, upper.chain(lower));
            writeln!(out, "\" fill=\"{colour}\" fill-opacity=\"0.15\"/>")?;
        }
        out.push_str("<polyline points=\"");
        self.push_points(out, places.iter().map(|place| (place.x, place.y)));
        writeln!(
            out,
            "\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"1.5\"/>"
        )
    }
}

/// Round numbers between `low` and `high`, about five of them.
fn ticks(low: f64, high: f64) -> Vec<f64> {
    let least = (high - low) / 5.0;
    let mut power = 1.0;
    while power * 10.0 <= least {
        power *= 10.0;
    }
    while power > least {
        power /= 10.0;
    }
    let steps = [power, power * 2.0, power * 5.0];
    let step = steps
        .into_iter()
        .find(|step| *step >= least)
        .unwrap_or(power * 10.0);
    let count = (low / step).ceil() as i64..=(high / step).floor() as i64;
    count.map(|k| k as f64 * step).collect()
}
