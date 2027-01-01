use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}
impl Rect {
    pub fn bottom(self) -> usize {
        self.y + self.h
    }
    pub fn right(self) -> usize {
        self.x + self.w
    }
    pub fn has(self, x: usize, y: usize) -> bool {
        self.x <= x && x < self.right() && self.y <= y && y < self.bottom()
    }
    pub fn inside(self, r: Rect) -> bool {
        self.x >= r.x && self.y >= r.y && self.right() <= r.right() && self.bottom() <= r.bottom()
    }
}
#[derive(Clone, Copy)]
pub struct Location {
    pub page: usize,
    pub column: usize,
    pub block: usize,
}
pub struct Panel {
    pub loc: Location,
    pub rect: Rect,
    pub kind: &'static str,
}
pub struct Line {
    pub loc: Location,
    pub rect: Rect,
    pub start: usize,
    pub end: usize,
    pub cell: Option<usize>,
}
pub struct Word<'a> {
    pub line: usize,
    pub rect: Rect,
    pub token: Token<'a>,
}
pub struct Heading<'a> {
    pub anchor: &'a str,
    pub level: usize,
    pub first: usize,
    pub last: usize,
}
#[derive(Clone, Copy)]
pub enum Paint {
    Page(usize),
    Box(usize),
    Line(usize),
    Word(usize),
}
pub struct Display<'a> {
    pub paper: Paper,
    pub blocks: usize,
    pub pages: usize,
    pub boxes: Vec<Panel>,
    pub lines: Vec<Line>,
    pub words: Vec<Word<'a>>,
    pub headings: Vec<Heading<'a>>,
    pub targets: HashMap<&'a str, usize>,
    pub paint: Vec<Paint>,
}
impl<'a> Display<'a> {
    fn new(paper: Paper, blocks: usize) -> Self {
        Self {
            paper,
            blocks,
            pages: 1,
            boxes: Vec::new(),
            lines: Vec::new(),
            words: Vec::new(),
            headings: Vec::new(),
            targets: HashMap::new(),
            paint: vec![Paint::Page(1)],
        }
    }
    pub fn location(&self, w: usize) -> Location {
        self.lines[self.words[w].line].loc
    }
    pub fn page(&self, p: Paint) -> usize {
        match p {
            Paint::Page(page) => page,
            Paint::Word(i) => self.location(i).page,
            Paint::Line(i) => self.lines[i].loc.page,
            Paint::Box(i) => self.boxes[i].loc.page,
        }
    }
    pub fn title(&self, h: &Heading) -> String {
        self.words[self.lines[h.first].start..self.lines[h.last].end]
            .iter()
            .map(|w| w.token.text)
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn panel(&mut self, loc: Location, rect: Rect, kind: &'static str) -> usize {
        let i = self.boxes.len();
        self.boxes.push(Panel { loc, rect, kind });
        self.paint.push(Paint::Box(i));
        i
    }
    fn word(&mut self, line: usize, token: Token<'a>, x: usize, y: usize, h: usize) {
        self.paint.push(Paint::Word(self.words.len()));
        self.words.push(Word {
            line,
            rect: Rect {
                x,
                y,
                w: token.width,
                h,
            },
            token,
        });
    }
}

struct Fragment {
    first: usize,
    end: usize,
    offset: usize,
    space: usize,
    extra: usize,
}
fn wrap(
    words: &[Token],
    style: Style,
    width: usize,
    marker: Option<usize>,
) -> Result<Vec<Fragment>> {
    let inset = marker.map_or(0, |w| w + style.space());
    let usable = width.saturating_sub(style.pad * 2 + inset);
    require(usable > style.indent, "overflow")?;
    let n = words.len();
    if crate::FAST {
        let available = usable - style.indent;
        let used = words.iter().map(|w| w.width).sum::<usize>() + (n - 1) * style.space();
        if used <= available {
            // An unsplit final line has zero penalty, and wins every tie.
            return Ok(vec![Fragment {
                first: 0,
                end: n,
                offset: style.pad + inset + style.indent + style.align.offset(available - used),
                space: style.space(),
                extra: 0,
            }]);
        }
    }
    let mut penalties = vec![usize::MAX; n + 1];
    penalties[n] = 0;
    let mut breaks = vec![(0, 0); n];
    for first in (0..n).rev() {
        let available = if first == 0 {
            usable - style.indent
        } else {
            usable
        };
        let mut used = 0;
        for i in first..n {
            if i > first {
                used += style.space()
            }
            used += words[i].width;
            if used > available {
                break;
            }
            let spare = available - used;
            let cost = if i + 1 == n {
                0
            } else {
                spare * spare + penalties[i + 1]
            };
            // Consider every fitting end. A tie replaces the shorter candidate.
            if cost <= penalties[first] {
                penalties[first] = cost;
                breaks[first] = (i + 1, spare)
            }
        }
        require(penalties[first] != usize::MAX, "overflow")?;
    }
    let mut out = Vec::new();
    let mut first = 0;
    while first < n {
        let (end, spare) = breaks[first];
        let gaps = end - first - 1;
        let offset = style.pad
            + inset
            + if first == 0 { style.indent } else { 0 }
            + style.align.offset(spare);
        let justify = style.align == Align::Justify && end < n && gaps != 0;
        let (space, extra) = if justify {
            (style.space() + spare / gaps, spare % gaps)
        } else {
            (style.space(), 0)
        };
        out.push(Fragment {
            first,
            end,
            offset,
            space,
            extra,
        });
        first = end;
    }
    Ok(out)
}

struct Composer<'a> {
    display: Display<'a>,
    col: usize,
    y: usize,
    block: usize,
}
impl<'a> Composer<'a> {
    fn paper(&self) -> Paper {
        self.display.paper
    }
    fn x(&self) -> usize {
        self.paper().left(self.col)
    }
    fn loc(&self) -> Location {
        Location {
            page: self.display.pages,
            column: self.col,
            block: self.block,
        }
    }
    fn next(&mut self, page: bool) {
        if page || self.col == self.paper().columns {
            self.display.pages += 1;
            self.display.paint.push(Paint::Page(self.display.pages));
            self.col = 1;
        } else {
            self.col += 1
        }
        self.y = self.paper().margin;
    }
    fn fit(&mut self, height: usize) -> Result<()> {
        require(height <= self.paper().capacity(), "overflow")?;
        if self.y + height > self.paper().bottom() {
            self.next(false)
        }
        Ok(())
    }
    fn line(
        &mut self,
        fragment: &Fragment,
        words: &[Token<'a>],
        style: Style,
        marker: Option<Token<'a>>,
        left: usize,
        y: usize,
        cell: Option<usize>,
    ) {
        let loc = self.loc();
        let display = &mut self.display;
        let index = display.lines.len();
        let start = display.words.len();
        display.paint.push(Paint::Line(index));
        if let Some(mark) = marker.filter(|_| fragment.first == 0) {
            display.word(index, mark, left + style.pad, y, style.scale * 3)
        }
        let mut x = left + fragment.offset;
        for (offset, &word) in words[fragment.first..fragment.end].iter().enumerate() {
            if offset > 0 {
                x += fragment.space + usize::from(offset <= fragment.extra)
            }
            display.word(index, word, x, y, style.scale * 3);
            x += word.width;
        }
        let origin = display.words[start].rect.x;
        let rect = Rect {
            x: origin,
            y,
            w: x - origin,
            h: style.height(),
        };
        display.lines.push(Line {
            loc,
            rect,
            start,
            end: display.words.len(),
            cell,
        });
    }
    fn paragraph(
        &mut self,
        style: Style,
        words: &[Token<'a>],
        marker: Option<Token<'a>>,
        heading: Option<(usize, &'a str)>,
    ) -> Result<()> {
        let paper = self.paper();
        let height = style.height();
        require(height <= paper.capacity(), "overflow")?;
        let lines = wrap(words, style, paper.span, marker.map(|m| m.width))?;
        let first = self.display.lines.len();
        if self.y != paper.margin {
            self.y = (self.y + style.before).min(paper.bottom())
        }
        let mut index = 0;
        while index < lines.len() {
            let fit = (paper.bottom() - self.y) / height;
            let remaining = lines.len() - index;
            let take = if fit >= remaining {
                remaining
            } else if fit == 0 || (style.keep && lines.len() * height <= paper.capacity()) {
                self.next(false);
                continue;
            } else {
                let split = fit.min(remaining.saturating_sub(style.minimum));
                if split >= style.minimum {
                    split
                } else if self.y == paper.margin {
                    fit
                } else {
                    self.next(false);
                    continue;
                }
            };
            for fragment in &lines[index..index + take] {
                self.line(fragment, words, style, marker, self.x(), self.y, None);
                self.y += height
            }
            index += take;
            if index < lines.len() {
                self.next(false)
            }
        }
        self.y = (self.y + style.after).min(paper.bottom());
        if let Some((level, anchor)) = heading {
            self.display.targets.insert(anchor, first);
            self.display.headings.push(Heading {
                anchor,
                level,
                first,
                last: self.display.lines.len() - 1,
            });
        }
        Ok(())
    }
    fn table(&mut self, mut style: Style, weights: &[usize], rows: &[Row<'a>]) -> Result<()> {
        style.pad = 0;
        style.indent = 0;
        let span = self.paper().span;
        let sum: usize = weights.iter().sum();
        let mut cumulative = 0;
        let mut edges = vec![0];
        for weight in weights {
            cumulative += weight;
            edges.push(span * cumulative / sum)
        }
        for row in rows {
            let mut cells = Vec::with_capacity(row.len());
            let mut height = 0;
            for (i, words) in row.iter().enumerate() {
                let width = edges[i + 1] - edges[i];
                let fragments = wrap(words, style, width.saturating_sub(2), None)?;
                height = height.max(2 + fragments.len() * style.height());
                cells.push(fragments);
            }
            self.fit(height)?;
            for (i, fragments) in cells.iter().enumerate() {
                let rect = Rect {
                    x: self.x() + edges[i],
                    y: self.y,
                    w: edges[i + 1] - edges[i],
                    h: height,
                };
                let cell = self.display.panel(self.loc(), rect, "cell");
                for (j, fragment) in fragments.iter().enumerate() {
                    self.line(
                        fragment,
                        &row[i],
                        style,
                        None,
                        rect.x + 1,
                        self.y + 1 + j * style.height(),
                        Some(cell),
                    );
                }
            }
            self.y += height;
        }
        Ok(())
    }
    fn place(&mut self, block: &Block<'a>) -> Result<()> {
        match block {
            Block::Paragraph(style, words, marker, heading) => {
                self.paragraph(*style, words, *marker, *heading)
            }
            Block::Table(style, weights, rows) => self.table(*style, weights, rows),
            _ => {
                let span = self.paper().span;
                let (w, h, align, kind) = match *block {
                    Block::Rule(h) => (span, h, Align::Left, "rule"),
                    Block::Figure(w, h, a) => (w, h, a, "figure"),
                    _ => unreachable!(),
                };
                require(w <= span, "overflow")?;
                self.fit(h)?;
                let rect = Rect {
                    x: self.x() + align.offset(span - w),
                    y: self.y,
                    w,
                    h,
                };
                self.display.panel(self.loc(), rect, kind);
                self.y += h;
                Ok(())
            }
        }
    }
}
pub fn layout<'a>(doc: &Document<'a>) -> Result<Display<'a>> {
    let mut state = Composer {
        display: Display::new(doc.paper, doc.blocks.len()),
        col: 1,
        y: doc.paper.margin,
        block: 0,
    };
    for op in &doc.order {
        match *op {
            Op::Page => state.next(true),
            Op::Next => state.next(false),
            Op::Place(index) => {
                state.block = index + 1;
                state.place(&doc.blocks[index])?
            }
        }
    }
    Ok(state.display)
}
