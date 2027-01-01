use super::*;
const INVALID: &str = "overflow";
impl Display<'_> {
    fn bounds(&self, loc: Location, rect: Rect, page: usize) -> Result<()> {
        require(
            loc.page == page && (1..=self.paper.columns).contains(&loc.column),
            INVALID,
        )?;
        let outer = Rect {
            x: self.paper.left(loc.column),
            y: self.paper.margin,
            w: self.paper.span,
            h: self.paper.capacity(),
        };
        require(rect.w > 0 && rect.h > 0 && rect.inside(outer), INVALID)
    }
    pub fn validate(&self, doc: &Document) -> Result<()> {
        // Check that the paint sequence addresses every stored record in
        // order and that words are painted inside their own line and cell.
        let (mut page, mut panels, mut lines, mut words) = (0, 0, 0, 0);
        for &paint in &self.paint {
            match paint {
                Paint::Page(p) => {
                    page += 1;
                    require(page == p, INVALID)?
                }
                Paint::Box(i) => {
                    require(i == panels, INVALID)?;
                    panels += 1;
                    let b = &self.boxes[i];
                    self.bounds(b.loc, b.rect, page)?;
                }
                Paint::Line(i) => {
                    require(i == lines, INVALID)?;
                    lines += 1;
                    let line = &self.lines[i];
                    self.bounds(line.loc, line.rect, page)?;
                    require(
                        line.start == words
                            && line.start < line.end
                            && line.end <= self.words.len(),
                        INVALID,
                    )?;
                    require(
                        self.words[line.start].rect.x == line.rect.x
                            && self.words[line.end - 1].rect.right() == line.rect.right(),
                        INVALID,
                    )?;
                    if let Some(cell) = line.cell {
                        let panel = &self.boxes[cell];
                        require(
                            cell + 1 == panels
                                && panel.kind == "cell"
                                && panel.loc.block == line.loc.block,
                            INVALID,
                        )?;
                        require(
                            line.rect.x > panel.rect.x
                                && line.rect.right() < panel.rect.right()
                                && line.rect.y > panel.rect.y
                                && line.rect.bottom() < panel.rect.bottom(),
                            INVALID,
                        )?;
                    }
                }
                Paint::Word(i) => {
                    let word = &self.words[i];
                    require(i == words && word.line + 1 == lines, INVALID)?;
                    words += 1;
                    let line = &self.lines[word.line];
                    require(
                        i < line.end && word.rect.inside(line.rect) && word.rect.y == line.rect.y,
                        INVALID,
                    )?;
                    if i > line.start {
                        require(self.words[i - 1].rect.right() < word.rect.x, INVALID)?
                    }
                    if word.token.link != "-" {
                        require(self.targets.contains_key(word.token.link), "link")?
                    }
                }
            }
        }
        require(
            (page, panels, lines, words)
                == (
                    self.pages,
                    self.boxes.len(),
                    self.lines.len(),
                    self.words.len(),
                ),
            INVALID,
        )?;
        let (mut index, mut panel) = (0, 0);
        for (i, block) in doc.blocks.iter().enumerate() {
            let check = |cursor: &mut usize,
                         token: &Token,
                         style: Style,
                         cell: Option<usize>|
             -> Result<()> {
                let word = self.words.get(*cursor).ok_or(INVALID)?;
                let line = &self.lines[word.line];
                require(
                    line.loc.block == i + 1 && line.cell == cell && line.rect.h == style.height(),
                    INVALID,
                )?;
                require(
                    word.token == *token
                        && word.rect.w == token.width
                        && word.rect.h == 3 * style.scale,
                    INVALID,
                )?;
                *cursor += 1;
                Ok(())
            };
            match block {
                Block::Paragraph(style, tokens, marker, heading) => {
                    if let Some((_, anchor)) = heading {
                        require(
                            self.targets.get(anchor) == Some(&self.words[index].line),
                            "link",
                        )?;
                    }
                    if let Some(m) = marker {
                        check(&mut index, m, *style, None)?
                    }
                    for word in tokens {
                        check(&mut index, word, *style, None)?
                    }
                }
                Block::Table(style, weights, rows) => {
                    let total: usize = weights.iter().sum();
                    for row in rows {
                        let mut weight = 0;
                        let first = &self.boxes[panel];
                        for (j, cell) in row.iter().enumerate() {
                            let b = &self.boxes[panel];
                            let start = self.paper.span * weight / total;
                            weight += weights[j];
                            let end = self.paper.span * weight / total;
                            require(
                                b.rect.x == self.paper.left(first.loc.column) + start
                                    && b.rect.w == end - start
                                    && b.rect.y == first.rect.y
                                    && b.rect.h == first.rect.h
                                    && b.loc.page == first.loc.page,
                                INVALID,
                            )?;
                            for word in cell {
                                check(&mut index, word, *style, Some(panel))?
                            }
                            panel += 1;
                        }
                    }
                }
                Block::Rule(h) => {
                    let b = &self.boxes[panel];
                    require(
                        b.loc.block == i + 1
                            && b.kind == "rule"
                            && b.rect.w == self.paper.span
                            && b.rect.h == *h,
                        INVALID,
                    )?;
                    panel += 1
                }
                Block::Figure(w, h, align) => {
                    let b = &self.boxes[panel];
                    require(
                        b.loc.block == i + 1
                            && b.kind == "figure"
                            && b.rect.w == *w
                            && b.rect.h == *h
                            && b.rect.x
                                == self.paper.left(b.loc.column)
                                    + align.offset(self.paper.span - w),
                        INVALID,
                    )?;
                    panel += 1
                }
            }
        }
        require(panel == panels && index == words, INVALID)
    }
}
