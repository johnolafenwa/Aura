//! Renders a Markdown document to HTML, giving the same bytes as
//! pulldown-cmark.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn words(rng: &mut Rng, count: i64) -> String {
    let plain = [
        "the", "build", "reads", "every", "module", "once", "and", "keeps", "its", "types", "in",
        "memory",
    ];
    let parts: Vec<String> = (0..count)
        .map(|_| {
            let r = rng.next();
            let word = plain[(r % 12) as usize];
            match r / 12 % 16 {
                0 => format!("**{word} *very* much**"),
                1 => format!("*{word} it*"),
                2 => format!("`{word}<T> && x`"),
                3 => format!(
                    "[{word} **page**](https://example.com/{word}?a={}&b=2)",
                    r % 9
                ),
                4 => format!("{word} < {} & up", r % 100),
                5 => format!("\\*{word}\\*"),
                _ => word.to_string(),
            }
        })
        .collect();
    parts.join(" ")
}

fn generate(rng: &mut Rng, blocks: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for block in 0..blocks {
        let r = rng.next();
        let size = r / 8 % 4;
        match r % 8 {
            0 => lines.push(format!(
                "{} {}",
                "#".repeat(size as usize + 1),
                words(rng, 4)
            )),
            1 => {
                for _ in 0..size + 2 {
                    lines.push(format!("- {}", words(rng, 5)));
                    if rng.next() % 3 == 0 {
                        lines.push(format!("  - {}", words(rng, 3)));
                        lines.push(format!("  - {}", words(rng, 3)));
                    }
                }
            }
            2 => {
                for number in 1..=size + 2 {
                    lines.push(format!("{number}. {}", words(rng, 5)));
                }
            }
            3 => {
                lines.push("```rust".to_string());
                for number in 0..size + 2 {
                    lines.push(format!(
                        "let x{number} = if a < b && c {{ \"yes\" }} else {{ 'n' }};"
                    ));
                }
                lines.push("```".to_string());
            }
            4 => {
                lines.push("| name | count |".to_string());
                lines.push("|------|------:|".to_string());
                for _ in 0..size + 2 {
                    lines.push(format!("| {} | {} |", words(rng, 2), rng.next() % 1000));
                }
            }
            5 => {
                lines.push(format!("> {}", words(rng, 8)));
                lines.push(format!("> {}", words(rng, 8)));
            }
            _ => {
                for _ in 0..size + 1 {
                    lines.push(words(rng, 10));
                }
            }
        }
        lines.push(String::new());
        if block % 40 == 39 {
            lines.push("---".to_string());
            lines.push(String::new());
        }
    }
    lines.join("\n")
}

fn write(out: &mut Vec<u8>, text: &str) {
    out.extend(text.as_bytes());
}

fn write_escaped(out: &mut Vec<u8>, byte: u8) {
    match byte {
        b'&' => write(out, "&amp;"),
        b'<' => write(out, "&lt;"),
        b'>' => write(out, "&gt;"),
        _ => out.push(byte),
    }
}

/// The position of the closing run of stars. A single star skips double ones.
fn find_stars(text: &[u8], start: usize, count: usize) -> Option<usize> {
    let mut at = start;
    while at < text.len() {
        match text[at] {
            b'\\' => at += 2,
            b'`' => {
                let mut end = at + 1;
                while end < text.len() && text[end] != b'`' {
                    end += 1;
                }
                at = end + 1;
            }
            b'*' => {
                let run = text[at..].iter().take_while(|byte| **byte == b'*').count();
                if run == count {
                    return Some(at);
                }
                at += run;
            }
            _ => at += 1,
        }
    }
    None
}

fn find_byte(text: &[u8], start: usize, wanted: u8) -> Option<usize> {
    (start..text.len()).find(|at| text[*at] == wanted)
}

fn render_inline(out: &mut Vec<u8>, text: &[u8]) {
    let mut at = 0;
    while at < text.len() {
        let byte = text[at];
        let next = text.get(at + 1).copied();
        match byte {
            b'\\' if next.is_some_and(|next| next.is_ascii_punctuation()) => {
                write_escaped(out, text[at + 1]);
                at += 2;
                continue;
            }
            b'*' => {
                let count = if next == Some(b'*') { 2 } else { 1 };
                if let Some(end) = find_stars(text, at + count, count) {
                    write(out, if count == 2 { "<strong>" } else { "<em>" });
                    render_inline(out, &text[at + count..end]);
                    write(out, if count == 2 { "</strong>" } else { "</em>" });
                    at = end + count;
                    continue;
                }
            }
            b'`' => {
                if let Some(end) = find_byte(text, at + 1, b'`') {
                    write(out, "<code>");
                    for &inner in &text[at + 1..end] {
                        write_escaped(out, inner);
                    }
                    write(out, "</code>");
                    at = end + 1;
                    continue;
                }
            }
            b'[' => {
                if let Some(label) = find_byte(text, at + 1, b']') {
                    if text.get(label + 1) == Some(&b'(') {
                        if let Some(end) = find_byte(text, label + 2, b')') {
                            write(out, "<a href=\"");
                            for &inner in &text[label + 2..end] {
                                write_escaped(out, inner);
                            }
                            write(out, "\">");
                            render_inline(out, &text[at + 1..label]);
                            write(out, "</a>");
                            at = end + 1;
                            continue;
                        }
                    }
                }
            }
            _ => {}
        }
        write_escaped(out, byte);
        at += 1;
    }
}

/// The width of a list marker such as "- " or "12. ", or 0.
fn marker_width(line: &str) -> usize {
    if line.starts_with("- ") {
        return 2;
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(". ") {
        digits + 2
    } else {
        0
    }
}

fn starts_block(line: &str) -> bool {
    line.is_empty()
        || line.starts_with('#')
        || line.starts_with("```")
        || line.starts_with('>')
        || line.starts_with('|')
        || line == "---"
        || marker_width(line) > 0
}

/// Whether a list goes on after the blank lines at `at`.
fn list_goes_on(lines: &[&str], at: usize, bullets: bool) -> bool {
    lines[at..]
        .iter()
        .find(|line| !line.is_empty())
        .is_some_and(|line| marker_width(line) > 0 && line.starts_with("- ") == bullets)
}

fn render_list(out: &mut Vec<u8>, lines: &[&str], first: usize) -> usize {
    let bullets = lines[first].starts_with("- ");
    let mut items = Vec::new();
    // A blank line between two items makes the list loose, and its items get
    // paragraphs.
    let mut loose = false;
    let mut at = first;
    while at < lines.len() {
        if lines[at].is_empty() {
            if !list_goes_on(lines, at, bullets) {
                break;
            }
            loose = true;
            at += 1;
            continue;
        }
        let width = marker_width(lines[at]);
        if width == 0 || lines[at].starts_with("- ") != bullets {
            break;
        }
        let mut item = vec![&lines[at][width..]];
        at += 1;
        let indent = " ".repeat(width);
        while at < lines.len() {
            let Some(inner) = lines[at].strip_prefix(&indent) else {
                break;
            };
            item.push(inner);
            at += 1;
        }
        items.push(item);
    }
    write(out, if bullets { "<ul>\n" } else { "<ol>\n" });
    for item in &items {
        write(out, if loose { "<li>\n" } else { "<li>" });
        render_blocks(out, item, !loose);
        write(out, "</li>\n");
    }
    write(out, if bullets { "</ul>\n" } else { "</ol>\n" });
    at
}

fn cells(row: &str) -> Vec<&str> {
    let inner = row.trim();
    inner[1..inner.len() - 1]
        .split('|')
        .map(str::trim)
        .collect()
}

fn render_row(out: &mut Vec<u8>, row: &str, tag: &str, right: &[bool]) {
    write(out, "<tr>");
    for (column, cell) in cells(row).into_iter().enumerate() {
        if right[column] {
            write(out, &format!("<{tag} style=\"text-align: right\">"));
        } else {
            write(out, &format!("<{tag}>"));
        }
        render_inline(out, cell.as_bytes());
        write(out, &format!("</{tag}>"));
    }
    write(out, "</tr>");
}

fn render_table(out: &mut Vec<u8>, lines: &[&str], first: usize) -> usize {
    let right: Vec<bool> = cells(lines[first + 1])
        .iter()
        .map(|cell| cell.ends_with(':'))
        .collect();
    write(out, "<table><thead>");
    render_row(out, lines[first], "th", &right);
    write(out, "</thead><tbody>\n");
    let mut at = first + 2;
    while at < lines.len() && lines[at].starts_with('|') {
        render_row(out, lines[at], "td", &right);
        out.push(b'\n');
        at += 1;
    }
    write(out, "</tbody></table>\n");
    at
}

/// Renders lines of blocks. Paragraphs in a tight list item get no `<p>`.
fn render_blocks(out: &mut Vec<u8>, lines: &[&str], tight: bool) {
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        if line.is_empty() {
            at += 1;
        } else if line.starts_with('#') {
            let level = line.bytes().take_while(|byte| *byte == b'#').count();
            write(out, &format!("<h{level}>"));
            render_inline(out, line[level + 1..].as_bytes());
            write(out, &format!("</h{level}>\n"));
            at += 1;
        } else if let Some(language) = line.strip_prefix("```") {
            write(out, &format!("<pre><code class=\"language-{language}\">"));
            at += 1;
            while at < lines.len() && lines[at] != "```" {
                for byte in lines[at].bytes() {
                    write_escaped(out, byte);
                }
                out.push(b'\n');
                at += 1;
            }
            write(out, "</code></pre>\n");
            at += 1;
        } else if line == "---" {
            write(out, "<hr />\n");
            at += 1;
        } else if line.starts_with('>') {
            let mut quoted = Vec::new();
            while at < lines.len() && lines[at].starts_with('>') {
                quoted.push(lines[at][1..].trim_start());
                at += 1;
            }
            write(out, "<blockquote>\n");
            render_blocks(out, &quoted, false);
            write(out, "</blockquote>\n");
        } else if line.starts_with('|') {
            at = render_table(out, lines, at);
        } else if marker_width(line) > 0 {
            if tight {
                out.push(b'\n');
            }
            at = render_list(out, lines, at);
        } else {
            let mut paragraph = vec![line];
            at += 1;
            while at < lines.len() && !starts_block(lines[at]) {
                paragraph.push(lines[at].trim_start());
                at += 1;
            }
            if !tight {
                write(out, "<p>");
            }
            render_inline(out, paragraph.join("\n").as_bytes());
            if !tight {
                write(out, "</p>\n");
            }
        }
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 109 };
    let documents: Vec<String> = (0..10).map(|_| generate(&mut rng, 200)).collect();
    let mut read = 0;
    let mut written = 0;
    let mut checksum: u64 = 0;
    for turn in 0..count {
        let text = &documents[turn % 10];
        read += text.len();
        let mut html = Vec::new();
        let lines: Vec<&str> = text.split('\n').collect();
        render_blocks(&mut html, &lines, false);
        written += html.len();
        if turn < 10 {
            for &byte in &html {
                checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
            }
        }
    }
    println!("markdown_html documents={count} read={read} written={written} checksum={checksum}");
}
