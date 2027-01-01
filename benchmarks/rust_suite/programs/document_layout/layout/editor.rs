use super::*;
impl Display<'_> {
    pub fn edit(&self, mode: &str, args: &[String]) -> Result<String> {
        match mode {
            "navigate" => {
                let mut i = number(&args[0], 1, self.words.len())? - 1;
                let mut out = String::new();
                for step in &args[1..] {
                    i = self.navigate(i, step)?.unwrap_or(i);
                    let w = &self.words[i];
                    writeln!(
                        out,
                        "{} {} {} {}",
                        i + 1,
                        self.location(i).page,
                        w.line + 1,
                        w.token.text
                    )
                    .unwrap()
                }
                Ok(out)
            }
            "expand" => {
                let i = number(&args[0], 1, self.words.len())? - 1;
                let (a, b) = self.expand(i, &args[1])?;
                Ok(format!("{} {}\n", a + 1, b + 1))
            }
            "impose" => {
                let size = number(&args[0], 4, 64)?;
                require(size % 4 == 0, "range")?;
                Ok(self.impose(size))
            }
            "contents" => self.contents(number(&args[0], 8, 256)?),
            "preflight" => Ok(self.preflight()),
            _ => Err("syntax"),
        }
    }
    fn navigate(&self, i: usize, step: &str) -> Result<Option<usize>> {
        let word = &self.words[i];
        let line = &self.lines[word.line];
        let destination = match step {
            "left" => i.checked_sub(1),
            "right" => (i + 1 < self.words.len()).then_some(i + 1),
            "home" => Some(line.start),
            "end" => Some(line.end - 1),
            "up" | "down" => {
                let index = if step == "up" {
                    word.line.checked_sub(1)
                } else {
                    Some(word.line + 1)
                };
                index.and_then(|j| self.lines.get(j)).and_then(|target| {
                    let center = 2 * word.rect.x + word.rect.w;
                    (target.start..target.end).min_by_key(|&k| {
                        let r = self.words[k].rect;
                        center.abs_diff(2 * r.x + r.w)
                    })
                })
            }
            "next" | "prev" | "pagedown" | "pageup" => {
                let page = step.starts_with("page");
                let ordinal = |j| {
                    let loc = self.location(j);
                    if page {
                        loc.page
                    } else {
                        loc.block
                    }
                };
                if step == "next" || step == "pagedown" {
                    (i + 1..self.words.len()).find(|&j| ordinal(j) != ordinal(i))
                } else {
                    (0..i)
                        .rev()
                        .find(|&j| ordinal(j) != ordinal(i))
                        .and_then(|j| (0..=j).find(|&k| ordinal(k) == ordinal(j)))
                }
            }
            "link" => self
                .targets
                .get(word.token.link)
                .map(|&j| self.lines[j].start),
            "parent" => {
                let level = self
                    .headings
                    .iter()
                    .find(|h| self.lines[h.first].loc.block == line.loc.block)
                    .map_or(7, |h| h.level);
                self.headings
                    .iter()
                    .rev()
                    .find(|h| h.level < level && self.lines[h.first].loc.block < line.loc.block)
                    .map(|h| self.lines[h.first].start)
            }
            _ => return Err("syntax"),
        };
        Ok(destination)
    }
    fn expand(&self, i: usize, unit: &str) -> Result<(usize, usize)> {
        let current = &self.lines[self.words[i].line];
        if unit == "document" {
            return Ok((0, self.words.len() - 1));
        }
        if unit == "line" {
            return Ok((current.start, current.end - 1));
        }
        if unit == "section" {
            let (mut start, mut level) = (0, usize::MAX);
            for h in &self.headings {
                let first = self.lines[h.first].start;
                if first <= i {
                    start = first;
                    level = h.level
                } else if h.level <= level {
                    return Ok((start, first - 1));
                }
            }
            return Ok((start, self.words.len() - 1));
        }
        if unit == "cell" && current.cell.is_none() {
            return Ok((i, i));
        }
        require(
            matches!(unit, "cell" | "column" | "page" | "block" | "sentence"),
            "syntax",
        )?;
        let same = |j: usize| {
            let line = &self.lines[self.words[j].line];
            match unit {
                "cell" => line.cell == current.cell,
                "column" => {
                    line.loc.page == current.loc.page && line.loc.column == current.loc.column
                }
                "page" => line.loc.page == current.loc.page,
                _ => line.loc.block == current.loc.block,
            }
        };
        let ends =
            |j: usize| unit == "sentence" && self.words[j].token.text.ends_with(['.', '!', '?']);
        let (mut first, mut last) = (i, i);
        while first > 0 && same(first - 1) && !ends(first - 1) {
            first -= 1
        }
        while last + 1 < self.words.len() && same(last + 1) && !ends(last) {
            last += 1
        }
        Ok((first, last))
    }
    fn impose(&self, size: usize) -> String {
        let mut out = String::new();
        let label = |p: usize| {
            if p > self.pages {
                "-".to_owned()
            } else {
                p.to_string()
            }
        };
        for (group, start) in (1..=self.pages).step_by(size).enumerate() {
            for sheet in 0..size / 4 {
                let first = start + 2 * sheet;
                let last = start + size - 1 - 2 * sheet;
                writeln!(
                    out,
                    "{} {} front {} {}",
                    group + 1,
                    sheet + 1,
                    label(last),
                    label(first)
                )
                .unwrap();
                writeln!(
                    out,
                    "{} {} back {} {}",
                    group + 1,
                    sheet + 1,
                    label(first + 1),
                    label(last - 1)
                )
                .unwrap();
            }
        }
        out
    }
    fn contents(&self, width: usize) -> Result<String> {
        let mut out = String::new();
        for h in &self.headings {
            let page = self.lines[h.first].loc.page.to_string();
            let prefix = " ".repeat(2 * (h.level - 1));
            let mut title = self.title(h);
            let limit = width.saturating_sub(prefix.len() + page.len() + 3);
            require(limit > 0, "overflow")?;
            if title.len() > limit {
                title.truncate(limit - 1);
                title.push('~');
            }
            let dots = ".".repeat(1 + limit - title.len());
            writeln!(out, "{prefix}{title} {dots} {page}").unwrap()
        }
        Ok(out)
    }
    fn preflight(&self) -> String {
        let mut blank = vec![true; self.pages + 1];
        let mut last = HashMap::new();
        let mut totals = vec![0; self.blocks + 1];
        let mut fragments = HashMap::new();
        for &paint in &self.paint {
            let (loc, index) = match paint {
                Paint::Line(i) => {
                    let loc = self.lines[i].loc;
                    totals[loc.block] += 1;
                    *fragments
                        .entry((loc.page, loc.column, loc.block))
                        .or_insert(0) += 1;
                    (loc, Some(i))
                }
                Paint::Box(i) => (self.boxes[i].loc, None),
                _ => continue,
            };
            blank[loc.page] = false;
            last.insert((loc.page, loc.column), index);
        }
        let mut warnings = Vec::new();
        for (p, &empty) in blank.iter().enumerate().skip(1) {
            if empty {
                warnings.push((p, 0, format!("blank {p}")))
            }
        }
        let mut previous = 0;
        for h in &self.headings {
            let start = self.lines[h.first].loc;
            let end = self.lines[h.last].loc;
            if h.level > previous + 1 {
                warnings.push((start.page, 1, format!("level {} {}", start.page, h.anchor)))
            }
            if end.block < self.blocks && last.get(&(end.page, end.column)) == Some(&Some(h.last)) {
                warnings.push((end.page, 2, format!("stranded {} {}", end.page, h.anchor)))
            }
            previous = h.level;
        }
        for (i, l) in self.lines.iter().enumerate() {
            let loc = l.loc;
            if l.cell.is_none()
                && totals[loc.block] > 1
                && fragments[&(loc.page, loc.column, loc.block)] == 1
            {
                warnings.push((loc.page, 3, format!("single {} {}", loc.page, i + 1)))
            }
        }
        for i in 1..self.words.len() {
            let loc = self.location(i);
            if self.location(i - 1).block == loc.block
                && self.words[i - 1]
                    .token
                    .text
                    .eq_ignore_ascii_case(self.words[i].token.text)
            {
                warnings.push((loc.page, 4, format!("repeat {} {}", loc.page, i + 1)))
            }
        }
        warnings.sort_by_key(|(page, kind, _)| (*page, *kind));
        let mut out = String::new();
        for (_, _, warning) in warnings {
            writeln!(out, "{warning}").unwrap()
        }
        out
    }
}
