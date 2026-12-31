//! Builds a page in a text that is a field of an object.
struct Page {
    body: String,
    rows: i64,
}

impl Page {
    fn row(&mut self, name: &str, value: i64) {
        self.body += "<td>";
        self.body += name;
        self.body += &format!("</td>{value}\n");
        self.rows += 1;
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut page = Page {
        body: String::new(),
        rows: 0,
    };
    for i in 0..n {
        page.row("cell", i % 100);
    }
    println!(
        "text_field_append n={n} bytes={} rows={} hits={}",
        page.body.len(),
        page.rows,
        page.body.matches("99").count()
    );
}
