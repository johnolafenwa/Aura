//! Tables, written as CSV or HTML.

use crate::value::escaped;

pub struct Table {
    pub names: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

impl Table {
    pub fn new<T: Into<String>>(names: impl IntoIterator<Item = T>) -> Table {
        Table {
            names: names.into_iter().map(Into::into).collect(),
            rows: Vec::new(),
        }
    }

    pub fn csv(&self) -> String {
        let mut out = String::new();
        csv_line(&mut out, self.names.iter().map(|name| Some(name.as_str())));
        for row in &self.rows {
            csv_line(&mut out, row.iter().map(Option::as_deref));
        }
        out
    }

    pub fn html(&self) -> String {
        let mut out = String::from("<table>\n<tr>");
        for name in &self.names {
            out += &format!("<th>{}</th>", escaped(name));
        }
        out += "</tr>\n";
        for row in &self.rows {
            out += "<tr>";
            for value in row {
                out += &format!("<td>{}</td>", escaped(value.as_deref().unwrap_or("")));
            }
            out += "</tr>\n";
        }
        out += "</table>\n";
        out
    }
}

fn csv_line<'a>(out: &mut String, fields: impl Iterator<Item = Option<&'a str>>) {
    for (i, field) in fields.enumerate() {
        if i > 0 {
            out.push(',');
        }
        let Some(text) = field else { continue };
        if text.is_empty() || text.contains([',', '"', '\n', '\r']) {
            out.push('"');
            out.push_str(&text.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(text);
        }
    }
    out.push('\n');
}
