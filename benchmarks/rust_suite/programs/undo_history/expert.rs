//! Edits documents and keeps only what each change replaced, so that changes can be taken
//! back.
use std::collections::VecDeque;
use std::fmt::Write;

const KEPT: usize = 50;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Paragraph {
    text: String,
    style: i64,
    links: Vec<String>,
}

/// How to take a change back.
enum Undo {
    Shorten { at: usize, length: usize },
    Style { at: usize, style: i64 },
    Remove { at: usize },
    Insert { at: usize, paragraph: Paragraph },
}

fn main() {
    let documents: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let count: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let edits: i64 = std::env::args().nth(3).unwrap().parse().unwrap();
    let mut rng = Rng { state: 251 };
    let mut history: VecDeque<Undo> = VecDeque::with_capacity(KEPT);
    let mut undone = 0;
    let mut left = 0;
    let mut bytes = 0;
    let mut styles = 0;
    let mut links = 0;
    for _ in 0..documents {
        let mut paragraphs = Vec::with_capacity(count + 1);
        for id in 0..count {
            let mut links = Vec::new();
            for _ in 0..rng.next() % 3 {
                links.push(format!("https://example.com/{}", rng.next() % 1000));
            }
            let text = format!("Paragraph {id} says something short.");
            paragraphs.push(Paragraph {
                text,
                style: rng.next() % 4,
                links,
            });
        }
        history.clear();
        for edit in 0..edits {
            let action = rng.next() % 10;
            if action < 3 {
                undone += history.len().min(1);
                match history.pop_back() {
                    Some(Undo::Shorten { at, length }) => paragraphs[at].text.truncate(length),
                    Some(Undo::Style { at, style }) => paragraphs[at].style = style,
                    Some(Undo::Remove { at }) => drop(paragraphs.remove(at)),
                    Some(Undo::Insert { at, paragraph }) => paragraphs.insert(at, paragraph),
                    None => {}
                }
                continue;
            }
            if history.len() == KEPT {
                history.pop_front();
            }
            let at = rng.next() as usize % paragraphs.len();
            history.push_back(match action {
                3..7 => {
                    let text = &mut paragraphs[at].text;
                    let length = text.len();
                    write!(text, " Edit {edit}.").unwrap();
                    Undo::Shorten { at, length }
                }
                7 => {
                    let style = std::mem::replace(&mut paragraphs[at].style, edit % 4);
                    Undo::Style { at, style }
                }
                8 => {
                    let text = format!("New {edit}.");
                    paragraphs.insert(
                        at,
                        Paragraph {
                            text,
                            style: 0,
                            links: Vec::new(),
                        },
                    );
                    Undo::Remove { at }
                }
                _ => Undo::Insert {
                    at,
                    paragraph: paragraphs.remove(at),
                },
            });
        }
        bytes += "Notes".len();
        left += paragraphs.len();
        for paragraph in &paragraphs {
            bytes += paragraph.text.len();
            styles += paragraph.style;
            links += paragraph.links.len();
        }
    }
    println!(
        "undo_history documents={documents} paragraphs={count} edits={edits} undone={undone} left={left} bytes={bytes} styles={styles} links={links}"
    );
}
