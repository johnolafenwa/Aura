use super::*;
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Face {
    Regular,
    Bold,
    Mono,
}
impl Face {
    pub fn name(self) -> &'static str {
        match self {
            Self::Regular => "regular",
            Self::Bold => "bold",
            Self::Mono => "mono",
        }
    }
    pub fn measure(self, text: &str, scale: usize) -> usize {
        const WIDTHS: [usize; 256] = {
            let mut table = [2; 256];
            let mut i = 0;
            while i < 256 {
                table[i] = match i as u8 {
                    b'i' | b'j' | b'l' | b'I' | b'.' | b',' | b':' | b';' | b'!' | 39 => 1,
                    b'm' | b'w' | b'M' | b'W' | b'%' | b'#' => 3,
                    _ => 2,
                };
                i += 1;
            }
            table
        };
        let regular = || {
            if crate::FAST {
                return text.bytes().map(|b| WIDTHS[b as usize]).sum::<usize>();
            }
            text.bytes()
                .map(|b| {
                    if b"ijlI.,:;!'".contains(&b) {
                        1
                    } else if b"mwMW%#".contains(&b) {
                        3
                    } else {
                        2
                    }
                })
                .sum::<usize>()
        };
        let advances = match self {
            Self::Regular => regular(),
            Self::Bold => regular() + text.len(),
            Self::Mono => 2 * text.len(),
        };
        advances * scale
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
    Center,
    Justify,
}
impl Align {
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Center => "center",
            Self::Justify => "justify",
        }
    }
    pub fn offset(self, extra: usize) -> usize {
        match self {
            Self::Right => extra,
            Self::Center => extra / 2,
            _ => 0,
        }
    }
    fn parse(text: &str, figure: bool) -> Result<Self> {
        match text {
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "center" => Ok(Self::Center),
            "justify" if !figure => Ok(Self::Justify),
            _ => Err(if figure { "syntax" } else { "style" }),
        }
    }
}
#[derive(Clone, Copy)]
pub struct Style {
    pub face: Face,
    pub align: Align,
    pub scale: usize,
    pub leading: usize,
    pub pad: usize,
    pub indent: usize,
    pub before: usize,
    pub after: usize,
    pub minimum: usize,
    pub keep: bool,
}
impl Style {
    fn body() -> Self {
        Self {
            face: Face::Regular,
            align: Align::Left,
            scale: 1,
            leading: 1,
            pad: 0,
            indent: 0,
            before: 0,
            after: 0,
            minimum: 1,
            keep: false,
        }
    }
    pub fn height(self) -> usize {
        3 * self.scale + self.leading
    }
    pub fn space(self) -> usize {
        2 * self.scale
    }
    fn derive(mut self, fields: &[&str]) -> Result<Self> {
        let mut seen = HashSet::new();
        for field in fields {
            let (key, value) = field.split_once('=').ok_or("syntax")?;
            require(seen.insert(key), "style")?;
            match key {
                "face" => {
                    self.face = match value {
                        "regular" => Face::Regular,
                        "mono" => Face::Mono,
                        "bold" => Face::Bold,
                        _ => return Err("style"),
                    }
                }
                "align" => self.align = Align::parse(value, false)?,
                "scale" => self.scale = number(value, 1, 4)?,
                "leading" => self.leading = number(value, 0, 16)?,
                "pad" => self.pad = number(value, 0, 128)?,
                "indent" => self.indent = number(value, 0, 128)?,
                "before" => self.before = number(value, 0, 64)?,
                "after" => self.after = number(value, 0, 64)?,
                "keep" => self.keep = number(value, 0, 1)? == 1,
                "minimum" => self.minimum = number(value, 1, 8)?,
                _ => return Err("style"),
            }
        }
        Ok(self)
    }
}
#[derive(Clone, Copy)]
pub struct Paper {
    pub width: usize,
    pub height: usize,
    pub margin: usize,
    pub columns: usize,
    pub gutter: usize,
    pub span: usize,
}
impl Paper {
    pub fn bottom(self) -> usize {
        self.height - self.margin
    }
    pub fn capacity(self) -> usize {
        self.bottom() - self.margin
    }
    pub fn left(self, col: usize) -> usize {
        self.margin + (col - 1) * (self.span + self.gutter)
    }
    fn parse(fields: &[&str]) -> Result<Self> {
        require(fields.len() == 6, "syntax")?;
        let width = number(fields[1], 10, 2000)?;
        let height = number(fields[2], 10, 2000)?;
        let margin = number(fields[3], 0, 500)?;
        let columns = number(fields[4], 1, 4)?;
        let gutter = number(fields[5], 0, 500)?;
        let span = width.saturating_sub(2 * margin + (columns - 1) * gutter) / columns;
        require(span >= 4 && height >= 2 * margin + 4, "range")?;
        Ok(Self {
            width,
            height,
            margin,
            columns,
            gutter,
            span,
        })
    }
}
#[derive(Clone, Copy, PartialEq)]
pub struct Token<'a> {
    pub face: Face,
    pub link: &'a str,
    pub text: &'a str,
    pub width: usize,
}
impl<'a> Token<'a> {
    fn new(face: Face, text: &'a str, link: &'a str, scale: usize) -> Self {
        Self {
            face,
            link,
            text,
            width: face.measure(text, scale),
        }
    }
}
pub type Row<'a> = Vec<Vec<Token<'a>>>;
pub enum Block<'a> {
    Paragraph(
        Style,
        Vec<Token<'a>>,
        Option<Token<'a>>,
        Option<(usize, &'a str)>,
    ),
    Rule(usize),
    Figure(usize, usize, Align),
    Table(Style, Vec<usize>, Vec<Row<'a>>),
}
pub enum Op {
    Next,
    Page,
    Place(usize),
}
pub struct Document<'a> {
    pub paper: Paper,
    pub blocks: Vec<Block<'a>>,
    pub order: Vec<Op>,
}

fn name(text: &str) -> Result<&str> {
    require(
        (1..=48).contains(&text.len())
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        "syntax",
    )?;
    Ok(text)
}
fn anchor(text: &str) -> Result<&str> {
    require(text != "-", "syntax")?;
    name(text)
}
fn plain(text: &str) -> Result<&str> {
    require(
        (1..=128).contains(&text.len())
            && text
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'@' | b'$')),
        "syntax",
    )?;
    Ok(text)
}
struct Parser<'a> {
    styles: HashMap<&'a str, Style>,
    vars: HashMap<&'a str, &'a str>,
    anchors: HashSet<&'a str>,
    links: Vec<&'a str>,
}
impl<'a> Parser<'a> {
    fn style(&self, key: &str) -> Result<Style> {
        self.styles.get(name(key)?).copied().ok_or("unknown")
    }
    fn words(&mut self, input: &[&'a str], style: Style) -> Result<Vec<Token<'a>>> {
        require(!input.is_empty(), "syntax")?;
        require(input.len() <= 256, "range")?;
        let mut words = Vec::with_capacity(input.len());
        for &token in input {
            let (face, raw) = match token.as_bytes()[0] {
                b'*' => (Face::Bold, &token[1..]),
                b'=' => (Face::Mono, &token[1..]),
                b'+' => (Face::Regular, &token[1..]),
                _ => (style.face, token),
            };
            let (key, link) = if let Some((word, target)) = raw.split_once('@') {
                self.links.push(anchor(target)?);
                (word, target)
            } else {
                (raw, "-")
            };
            let text = if let Some(var) = key.strip_prefix('$') {
                *self.vars.get(name(var)?).ok_or("unknown")?
            } else {
                plain(key)?
            };
            words.push(Token::new(face, text, link, style.scale));
        }
        Ok(words)
    }
    fn table(
        &mut self,
        style: Style,
        weight_text: &str,
        lines: &mut impl Iterator<Item = Vec<&'a str>>,
    ) -> Result<Block<'a>> {
        let weights = weight_text
            .split(',')
            .map(|s| number(s, 1, 100))
            .collect::<Result<Vec<_>>>()?;
        require((1..=8).contains(&weights.len()), "range")?;
        let mut rows = Vec::new();
        for line in lines {
            if line == ["END"] {
                require(!rows.is_empty(), "table")?;
                return Ok(Block::Table(style, weights, rows));
            }
            require(line[0] == "ROW", "table")?;
            let mut row = Vec::new();
            for cell in line[1..].split(|w| *w == "|") {
                require(!cell.is_empty(), "table")?;
                row.push(self.words(cell, style)?);
            }
            require(row.len() == weights.len(), "table")?;
            rows.push(row);
        }
        Err("table")
    }
}
pub fn parse(source: &str) -> Result<Document<'_>> {
    let mut lines = source
        .lines()
        .map(|l| l.split_ascii_whitespace().collect::<Vec<_>>())
        .filter(|l| !l.is_empty() && !l[0].starts_with(';'));
    let page = lines.next().ok_or("empty")?;
    require(page[0] == "PAGE", "empty")?;
    let paper = Paper::parse(&page)?;
    let mut state = Parser {
        styles: HashMap::from([("body", Style::body())]),
        vars: HashMap::new(),
        anchors: HashSet::new(),
        links: Vec::new(),
    };
    let mut blocks = Vec::new();
    let mut order = Vec::new();
    while let Some(line) = lines.next() {
        if matches!(line[0], "STYLE" | "SET") && !order.is_empty() {
            return Err("order");
        }
        let block = match line.as_slice() {
            ["PAGE", ..] => return Err("order"),
            ["SET", id, token] => {
                require(
                    state.vars.insert(name(id)?, plain(token)?).is_none(),
                    "duplicate",
                )?;
                continue;
            }
            ["STYLE", id, parent, fields @ ..] if !fields.is_empty() => {
                let key = name(id)?;
                require(!state.styles.contains_key(key), "duplicate")?;
                let style = state.style(parent)?.derive(fields)?;
                state.styles.insert(key, style);
                continue;
            }
            ["NEXT"] => {
                order.push(Op::Next);
                continue;
            }
            ["BREAK"] => {
                order.push(Op::Page);
                continue;
            }
            ["P", id, text @ ..] => {
                let style = state.style(id)?;
                Block::Paragraph(style, state.words(text, style)?, None, None)
            }
            ["H", level, key, id, text @ ..] => {
                let style = state.style(id)?;
                let level = number(level, 1, 6)?;
                require(state.anchors.insert(anchor(key)?), "duplicate")?;
                Block::Paragraph(style, state.words(text, style)?, None, Some((level, *key)))
            }
            ["ITEM", id, tag, text @ ..] => {
                let mut style = state.style(id)?;
                style.align = Align::Left;
                style.indent = 0;
                let marker = Token::new(style.face, plain(tag)?, "-", style.scale);
                Block::Paragraph(style, state.words(text, style)?, Some(marker), None)
            }
            ["RULE", height] => Block::Rule(number(height, 1, 500)?),
            ["FIGURE", width, height, alignment] => Block::Figure(
                number(width, 1, 2000)?,
                number(height, 1, 2000)?,
                Align::parse(alignment, true)?,
            ),
            ["TABLE", id, weights] => state.table(state.style(id)?, weights, &mut lines)?,
            ["ROW" | "END", ..] => return Err("table"),
            _ => return Err("syntax"),
        };
        order.push(Op::Place(blocks.len()));
        blocks.push(block)
    }
    require(!blocks.is_empty(), "empty")?;
    require(
        state.links.iter().all(|key| state.anchors.contains(key)),
        "link",
    )?;
    Ok(Document {
        paper,
        blocks,
        order,
    })
}
