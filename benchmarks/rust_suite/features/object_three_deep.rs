//! Updates numbers three objects and two lists deep.
struct Cell {
    value: i64,
    writes: i64,
}

struct Row {
    cells: Vec<Cell>,
}

struct Sheet {
    rows: Vec<Row>,
    title: String,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut sheet = Sheet {
        rows: Vec::new(),
        title: "numbers".to_string(),
    };
    for i in 0..n {
        sheet.rows.push(Row {
            cells: (0..10)
                .map(|k| Cell {
                    value: i + k,
                    writes: 0,
                })
                .collect(),
        });
    }
    let mut seed = 19;
    for _ in 0..n * 20 {
        seed = step(seed);
        let row = (seed % n) as usize;
        let column = (seed / 65536 % 10) as usize;
        sheet.rows[row].cells[column].value += seed % 9;
        sheet.rows[row].cells[column].writes += 1;
    }
    let mut total = 0;
    let mut untouched = 0;
    for row in &sheet.rows {
        for cell in &row.cells {
            total += cell.value;
            if cell.writes == 0 {
                untouched += 1;
            }
        }
    }
    println!(
        "object_three_deep n={n} total={total} untouched={untouched} title={}",
        sheet.title
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
