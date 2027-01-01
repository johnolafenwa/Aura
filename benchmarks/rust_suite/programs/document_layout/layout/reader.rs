use super::*;

fn point(args: &[String]) -> Result<(usize, usize)> {
    Ok((
        number(&args[1], 0, 1_000_000)?,
        number(&args[2], 0, 1_000_000)?,
    ))
}

impl Display<'_> {
    pub fn query(&self, mode: &str, args: &[String]) -> Result<String> {
        let mut result = String::new();
        match mode {
            "text" => {
                for line in &self.lines {
                    let row = self.words[line.start..line.end]
                        .iter()
                        .map(|w| w.token.text)
                        .collect::<Vec<_>>();
                    writeln!(result, "{}", row.join(" ")).unwrap();
                }
            }
            "outline" => {
                for h in &self.headings {
                    let first = &self.lines[h.first];
                    writeln!(
                        result,
                        "{} {} {} {} {}",
                        h.level,
                        h.anchor,
                        first.loc.page,
                        first.rect.y,
                        self.title(h)
                    )
                    .unwrap();
                }
            }
            "links" => {
                for (i, w) in self.words.iter().enumerate() {
                    if w.token.link != "-" {
                        let target = &self.lines[self.targets[w.token.link]];
                        writeln!(
                            result,
                            "{} {} {} {} {}",
                            i + 1,
                            self.location(i).page,
                            w.token.link,
                            target.loc.page,
                            target.rect.y
                        )
                        .unwrap()
                    }
                }
            }
            "find" => return Ok(self.find(args)),
            "select" => {
                let first = number(&args[0], 1, self.words.len())? - 1;
                let end = number(&args[1], first + 1, self.words.len())?;
                for i in self.words[first].line..=self.words[end - 1].line {
                    let l = &self.lines[i];
                    let a = self.words[first.max(l.start)].rect;
                    let b = self.words[end.min(l.end) - 1].rect;
                    writeln!(
                        result,
                        "{} {} {} {} {} {}",
                        l.loc.page,
                        i + 1,
                        a.x,
                        a.y,
                        b.right() - a.x,
                        a.h
                    )
                    .unwrap();
                }
            }
            "inspect" | "coverage" | "svg" | "hit" | "caret" => {
                let page = number(&args[0], 1, self.pages)?;
                return Ok(match mode {
                    "svg" => self.svg(page),
                    "hit" => {
                        let (x, y) = point(args)?;
                        self.hit(page, x, y)
                    }
                    "caret" => {
                        let (x, y) = point(args)?;
                        self.caret(page, x, y)
                    }
                    "inspect" => self.inspect(page),
                    _ => self.coverage(page, number(&args[1], 1, 2000)?),
                });
            }
            _ => return self.edit(mode, args),
        }
        Ok(result)
    }

    fn find(&self, query: &[String]) -> String {
        let mut out = String::new();
        for (i, words) in self.words.windows(query.len()).enumerate() {
            let first = self.location(i);
            if first.block != self.location(i + query.len() - 1).block {
                continue;
            }
            if words
                .iter()
                .zip(query)
                .all(|(w, q)| w.token.text.eq_ignore_ascii_case(q))
            {
                writeln!(out, "{} {} {}", i + 1, i + query.len(), first.page).unwrap()
            }
        }
        out
    }

    fn hit(&self, page: usize, x: usize, y: usize) -> String {
        for (i, w) in self.words.iter().enumerate() {
            if self.location(i).page == page && w.rect.has(x, y) {
                return format!("word {} {}\n", i + 1, w.token.text);
            }
        }
        for b in self.boxes.iter().rev() {
            if b.loc.page == page && b.rect.has(x, y) {
                return format!("box {} {}\n", b.loc.block, b.kind);
            }
        }
        "none\n".into()
    }

    fn caret(&self, page: usize, x: usize, y: usize) -> String {
        let mut best = None;
        for (i, w) in self.words.iter().enumerate() {
            if self.location(i).page != page {
                continue;
            }
            let r = w.rect;
            let dy = y.abs_diff(y.clamp(r.y, r.bottom()));
            for (edge, px) in [r.x, r.right()].into_iter().enumerate() {
                let dx = x.abs_diff(px);
                let candidate = (dx * dx + dy * dy, i, edge, px);
                if best.is_none_or(|t| candidate < t) {
                    best = Some(candidate)
                }
            }
        }
        let Some((_, i, edge, px)) = best else {
            return "none\n".into();
        };
        let r = self.words[i].rect;
        let position = if edge == 0 { "before" } else { "after" };
        format!("{} {position} {px} {} {}\n", i + 1, r.y, r.h)
    }

    // A page bitmap counts overlapping cell ink and word ink once.
    fn mask(&self, page: usize) -> Vec<bool> {
        let width = self.paper.width;
        let mut mask = vec![false; width * self.paper.height];
        let mut fill = |r: Rect| {
            for row in r.y..r.bottom() {
                let start = row * width + r.x;
                mask[start..start + r.w].fill(true);
            }
        };
        for b in &self.boxes {
            if b.loc.page == page {
                fill(b.rect)
            }
        }
        for w in &self.words {
            if self.lines[w.line].loc.page == page {
                fill(w.rect)
            }
        }
        mask
    }
    fn area(&self, mask: &[bool], rect: Rect) -> usize {
        let mut area = 0;
        for y in rect.y..rect.bottom() {
            let start = y * self.paper.width + rect.x;
            area += mask[start..start + rect.w].iter().filter(|&&b| b).count();
        }
        area
    }

    fn inspect(&self, page: usize) -> String {
        let mask = self.mask(page);
        let mut out = String::new();
        for col in 1..=self.paper.columns {
            let (mut lines, mut words, mut boxes, mut bottom) = (0, 0, 0, self.paper.margin);
            for l in &self.lines {
                if l.loc.page == page && l.loc.column == col {
                    lines += 1;
                    words += l.end - l.start;
                    bottom = bottom.max(l.rect.bottom())
                }
            }
            for b in &self.boxes {
                if b.loc.page == page && b.loc.column == col {
                    boxes += 1;
                    bottom = bottom.max(b.rect.bottom())
                }
            }
            let bounds = Rect {
                x: self.paper.left(col),
                y: self.paper.margin,
                w: self.paper.span,
                h: self.paper.capacity(),
            };
            let area = self.area(&mask, bounds);
            writeln!(
                out,
                "{col} lines={lines} words={words} boxes={boxes} bottom={bottom} area={area}"
            )
            .unwrap();
        }
        out
    }
    fn coverage(&self, page: usize, step: usize) -> String {
        let mask = self.mask(page);
        let mut out = String::new();
        let paper = self.paper;
        for y in (0..paper.height).step_by(step) {
            for x in (0..paper.width).step_by(step) {
                let rect = Rect {
                    x,
                    y,
                    w: step.min(paper.width - x),
                    h: step.min(paper.height - y),
                };
                let n = self.area(&mask, rect);
                let full = rect.w * rect.h;
                out.push(if n == 0 {
                    '.'
                } else if n == full {
                    '#'
                } else if n * 2 >= full {
                    '+'
                } else {
                    '-'
                });
            }
            out.push('\n');
        }
        out
    }
}
