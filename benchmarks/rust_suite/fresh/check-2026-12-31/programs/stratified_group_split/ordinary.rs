// Split rows into folds that keep groups whole and labels even. See ../../SPEC.md.
use std::collections::{HashMap, HashSet};

const FOLDS: usize = 5;
const LABELS: usize = 6;
const MOD: usize = 1000000007;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

struct Row {
    identifier: String,
    patient: String,
    label: usize,
}

struct Group {
    name: String,
    label_counts: Vec<i64>,
    unevenness: f64,
}

struct Fold {
    label_counts: Vec<i64>,
    rows: Vec<usize>,
}

fn make_rows(rng: &mut Rng, count: usize) -> Vec<Row> {
    let patients = count / 12 + 1;
    let mut rows = Vec::new();
    for i in 0..count {
        let patient = rng.next() % patients;
        let mut label = rng.next() % LABELS;
        if rng.next() % 3 == 0 {
            label = 0;
        } else if rng.next() % 2 == 0 {
            label = patient % LABELS;
        }
        rows.push(Row { identifier: format!("row-{i:06}"), patient: format!("patient-{patient}"), label });
    }
    rows
}

fn deviation(values: &[f64]) -> f64 {
    let mut total = 0.0;
    for value in values {
        total += value;
    }
    let mean = total / values.len() as f64;
    let mut squares = 0.0;
    for value in values {
        squares += (value - mean) * (value - mean);
    }
    (squares / values.len() as f64).sqrt()
}

fn group_rows(rows: &[Row]) -> Vec<Group> {
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for row in rows {
        match positions.get(&row.patient) {
            Some(&position) => groups[position].label_counts[row.label] += 1,
            None => {
                positions.insert(row.patient.clone(), groups.len());
                let mut label_counts = vec![0; LABELS];
                label_counts[row.label] = 1;
                groups.push(Group { name: row.patient.clone(), label_counts, unevenness: 0.0 });
            }
        }
    }
    for group in &mut groups {
        let counts: Vec<f64> = group.label_counts.iter().map(|&count| count as f64).collect();
        group.unevenness = deviation(&counts);
    }
    groups
}

fn spread_with(folds: &[Fold], group: &Group, chosen: usize, totals: &[i64]) -> f64 {
    let mut spread = 0.0;
    for label in 0..LABELS {
        let mut shares = Vec::new();
        for (number, fold) in folds.iter().enumerate() {
            let mut count = fold.label_counts[label];
            if number == chosen {
                count += group.label_counts[label];
            }
            shares.push(count as f64 / totals[label] as f64);
        }
        spread += deviation(&shares);
    }
    spread / LABELS as f64
}

fn assign(groups: &[Group], folds: &mut [Fold], totals: &[i64]) -> HashMap<String, usize> {
    let mut fold_of = HashMap::new();
    for group in groups {
        let mut best = 0;
        let mut best_spread = f64::INFINITY;
        for number in 0..FOLDS {
            let spread = spread_with(folds, group, number, totals);
            if spread < best_spread {
                best = number;
                best_spread = spread;
            }
        }
        for (label, count) in group.label_counts.iter().enumerate() {
            folds[best].label_counts[label] += count;
        }
        fold_of.insert(group.name.clone(), best);
    }
    fold_of
}

fn groups_cross(rows: &[Row], folds: &[Fold]) -> bool {
    let mut seen: Vec<HashSet<String>> = Vec::new();
    for fold in folds {
        let mut names = HashSet::new();
        for &position in &fold.rows {
            names.insert(rows[position].patient.clone());
        }
        for other in &seen {
            if !names.is_disjoint(other) {
                return true;
            }
        }
        seen.push(names);
    }
    false
}

fn main() {
    let count: usize = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: stratified_group_split <rows>");
    let mut rng = Rng { state: 5521 };
    let rows = make_rows(&mut rng, count);
    let mut totals = vec![0i64; LABELS];
    for row in &rows {
        totals[row.label] += 1;
    }
    let mut groups = group_rows(&rows);
    groups.sort_by(|a, b| b.unevenness.total_cmp(&a.unevenness).then_with(|| a.name.cmp(&b.name)));
    let mut folds: Vec<Fold> = (0..FOLDS).map(|_| Fold { label_counts: vec![0; LABELS], rows: Vec::new() }).collect();
    let fold_of = assign(&groups, &mut folds, &totals);
    for (position, row) in rows.iter().enumerate() {
        folds[fold_of[&row.patient]].rows.push(position);
    }

    let mut widest = 0.0f64;
    let mut checksum = 0;
    for fold in &folds {
        for label in 0..LABELS {
            let share = fold.label_counts[label] as f64 / fold.rows.len() as f64;
            let overall = totals[label] as f64 / count as f64;
            widest = widest.max((share - overall).abs());
        }
        for &position in &fold.rows {
            let row = &rows[position];
            checksum = (checksum * 31 + position + row.identifier.len() + row.label) % MOD;
        }
    }
    let sizes: Vec<String> = folds.iter().map(|fold| fold.rows.len().to_string()).collect();
    println!(
        "stratified_group_split rows={count} groups={} folds={} widest={widest:.5} cross={} checksum={checksum}",
        groups.len(),
        sizes.join("/"),
        groups_cross(&rows, &folds)
    );
}
