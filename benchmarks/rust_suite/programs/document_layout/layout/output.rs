use super::*;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn styled(word: &Token) -> String {
    let text = escape(word.text);
    let body = match word.face {
        Face::Regular => text,
        Face::Bold => format!("<b>{text}</b>"),
        Face::Mono => format!("<code>{text}</code>"),
    };
    if word.link == "-" {
        body
    } else {
        format!("<a href=\"#{}\">{body}</a>", word.link)
    }
}
fn span(words: &[Token]) -> String {
    words.iter().map(styled).collect::<Vec<_>>().join(" ")
}
impl Document<'_> {
    pub fn html(&self) -> String {
        let mut out = String::from("<article>\n");
        for op in &self.order {
            match *op {
                Op::Page => out.push_str("<br data-break=\"page\">\n"),
                Op::Next => out.push_str("<br data-break=\"column\">\n"),
                Op::Place(i) => match &self.blocks[i] {
                    Block::Paragraph(_, words, marker, heading) => {
                        let text = span(words);
                        if let Some((level, key)) = heading {
                            writeln!(out, "<h{level} id=\"{key}\">{text}</h{level}>").unwrap();
                        } else if let Some(token) = marker {
                            let label = styled(token);
                            writeln!(out, "<dl><dt>{label}</dt><dd>{text}</dd></dl>").unwrap();
                        } else {
                            writeln!(out, "<p>{text}</p>").unwrap();
                        }
                    }
                    Block::Rule(h) => writeln!(out, "<hr data-height=\"{h}\">").unwrap(),
                    Block::Figure(w, h, a) => {
                        let align = a.name();
                        write!(out, "<figure data-width=\"{w}\" data-height=\"{h}\"").unwrap();
                        writeln!(out, " data-align=\"{align}\"></figure>").unwrap();
                    }
                    Block::Table(_, _, rows) => {
                        out.push_str("<table>\n");
                        for row in rows {
                            out.push_str("<tr>");
                            for cell in row {
                                write!(out, "<td>{}</td>", span(cell)).unwrap();
                            }
                            out.push_str("</tr>\n");
                        }
                        out.push_str("</table>\n");
                    }
                },
            }
        }
        out.push_str("</article>\n");
        out
    }
}
impl Display<'_> {
    fn record(&self, p: Paint, out: &mut String) {
        match p {
            Paint::Page(page) => writeln!(
                out,
                "PAGE {page} {} {}",
                self.paper.width, self.paper.height
            )
            .unwrap(),
            Paint::Box(i) => {
                let b = &self.boxes[i];
                let r = b.rect;
                writeln!(
                    out,
                    "BOX {} {} {} {} {} {} {}",
                    b.loc.block, b.loc.column, r.x, r.y, r.w, r.h, b.kind
                )
                .unwrap()
            }
            Paint::Line(i) => {
                let l = &self.lines[i];
                let r = l.rect;
                writeln!(
                    out,
                    "LINE {} {} {} {} {} {} {}",
                    i + 1,
                    l.loc.block,
                    l.loc.column,
                    r.x,
                    r.y,
                    r.w,
                    r.h
                )
                .unwrap()
            }
            Paint::Word(i) => {
                let w = &self.words[i];
                let r = w.rect;
                let t = w.token;
                writeln!(
                    out,
                    "WORD {} {} {} {} {} {} {} {}",
                    i + 1,
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    t.face.name(),
                    t.link,
                    t.text
                )
                .unwrap()
            }
        }
    }
    pub fn render(&self) -> String {
        let mut out = String::new();
        for &p in &self.paint {
            self.record(p, &mut out)
        }
        out
    }
    pub fn summary(&self) -> String {
        let checksum = crate::checksum(self);
        format!(
            "document_layout pages={} blocks={} lines={} words={} boxes={} checksum={checksum}\n",
            self.pages,
            self.blocks,
            self.lines.len(),
            self.words.len(),
            self.boxes.len()
        )
    }
    fn page_text(&self) -> Vec<String> {
        let mut pages = vec![String::new(); self.pages];
        for &p in &self.paint {
            self.record(p, &mut pages[self.page(p) - 1]);
        }
        pages
    }
    pub fn compare(&self, other: &Display) -> String {
        let a = self.page_text();
        let b = other.page_text();
        let mut out = String::new();
        for i in 0..a.len().max(b.len()) {
            let change = match (a.get(i), b.get(i)) {
                (None, Some(_)) => "added",
                (Some(_), None) => "removed",
                (Some(left), Some(right)) if left != right => "changed",
                _ => continue,
            };
            writeln!(out, "{} {change}", i + 1).unwrap();
        }
        out
    }
    pub fn svg(&self, page: usize) -> String {
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\">\n",
            self.paper.width, self.paper.height
        );
        for &p in &self.paint {
            if self.page(p) != page {
                continue;
            }
            match p {
                Paint::Box(i) => {
                    let b = &self.boxes[i];
                    let r = b.rect;
                    let fill = match b.kind {
                        "rule" => "black",
                        "figure" => "silver",
                        _ => "whitesmoke",
                    };
                    writeln!(
                        out,
                        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{fill}\"/>",
                        r.x, r.y, r.w, r.h
                    )
                    .unwrap()
                }
                Paint::Word(i) => {
                    let w = &self.words[i];
                    let r = w.rect;
                    let family = if w.token.face == Face::Mono {
                        "monospace"
                    } else {
                        "sans-serif"
                    };
                    let weight = if w.token.face == Face::Bold {
                        "bold"
                    } else {
                        "normal"
                    };
                    writeln!(out,"<text x=\"{}\" y=\"{}\" font-family=\"{family}\" font-weight=\"{weight}\" font-size=\"{}\" textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\">{}</text>",r.x,r.bottom(),r.h,r.w,escape(w.token.text)).unwrap()
                }
                _ => (),
            }
        }
        out.push_str("</svg>\n");
        out
    }
    pub fn postscript(&self) -> String {
        let mut out = format!(
            "%!PS-Adobe-3.0\n%%Pages: {}\n%%BoundingBox: 0 0 {} {}\n%%EndComments\n",
            self.pages, self.paper.width, self.paper.height
        );
        out.push_str("/F { findfont exch scalefont setfont } bind def\n/S { dup stringwidth pop 3 -1 roll exch div 1 scale show } bind def\n");
        for &p in &self.paint {
            match p {
                Paint::Page(page) => {
                    if page > 1 {
                        out.push_str("showpage\n")
                    }
                    writeln!(out, "%%Page: {page} {page}").unwrap()
                }
                Paint::Box(i) => {
                    let b = &self.boxes[i];
                    let r = b.rect;
                    let gray = match b.kind {
                        "rule" => "0",
                        "figure" => "0.75",
                        _ => "0.95",
                    };
                    writeln!(
                        out,
                        "{gray} setgray {} {} {} {} rectfill",
                        r.x,
                        self.paper.height - r.bottom(),
                        r.w,
                        r.h
                    )
                    .unwrap()
                }
                Paint::Word(i) => {
                    let w = &self.words[i];
                    let r = w.rect;
                    let font = match w.token.face {
                        Face::Regular => "Helvetica",
                        Face::Bold => "Helvetica-Bold",
                        Face::Mono => "Courier",
                    };
                    let text = w
                        .token
                        .text
                        .replace('\\', "\\\\")
                        .replace('(', "\\(")
                        .replace(')', "\\)");
                    writeln!(out,"gsave 0 setgray {} /{font} F {} {} translate 0 0 moveto\n{} ({text}) S grestore",r.h,r.x,self.paper.height-r.bottom(),r.w).unwrap()
                }
                _ => (),
            }
        }
        out.push_str("showpage\n%%EOF\n");
        out
    }
}
