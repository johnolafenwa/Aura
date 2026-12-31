//! Edits documents and keeps a copy of each before every change, so that changes can be
//! taken back.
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

#[derive(Clone)]
struct Paragraph {
    text: String,
    style: i64,
    links: Vec<String>,
}

#[derive(Clone)]
struct Document {
    title: String,
    paragraphs: Vec<Paragraph>,
}

struct Editor {
    document: Document,
    history: Vec<Document>,
}

impl Editor {
    fn save(&mut self) {
        if self.history.len() == KEPT {
            self.history.remove(0);
        }
        self.history.push(self.document.clone());
    }

    fn undo(&mut self) -> bool {
        match self.history.pop() {
            Some(document) => {
                self.document = document;
                true
            }
            None => false,
        }
    }
}

fn make_document(paragraphs: usize, rng: &mut Rng) -> Document {
    let mut out = Vec::new();
    for id in 0..paragraphs {
        let mut links = Vec::new();
        for _ in 0..rng.next() % 3 {
            links.push(format!("https://example.com/{}", rng.next() % 1000));
        }
        let text = format!("Paragraph {id} says something short.");
        out.push(Paragraph {
            text,
            style: rng.next() % 4,
            links,
        });
    }
    Document {
        title: "Notes".to_string(),
        paragraphs: out,
    }
}

fn main() {
    let documents: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let paragraphs: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let edits: i64 = std::env::args().nth(3).unwrap().parse().unwrap();
    let mut rng = Rng { state: 251 };
    let mut undone = 0;
    let mut left = 0;
    let mut bytes = 0;
    let mut styles = 0;
    let mut links = 0;
    for _ in 0..documents {
        let document = make_document(paragraphs, &mut rng);
        let mut editor = Editor {
            document,
            history: Vec::new(),
        };
        for edit in 0..edits {
            let action = rng.next() % 10;
            if action < 3 {
                if editor.undo() {
                    undone += 1;
                }
                continue;
            }
            editor.save();
            let paragraphs = &mut editor.document.paragraphs;
            let at = rng.next() as usize % paragraphs.len();
            match action {
                3..7 => paragraphs[at].text += &format!(" Edit {edit}."),
                7 => paragraphs[at].style = edit % 4,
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
                }
                _ => {
                    paragraphs.remove(at);
                }
            }
        }
        bytes += editor.document.title.chars().count();
        left += editor.document.paragraphs.len();
        for paragraph in &editor.document.paragraphs {
            bytes += paragraph.text.len();
            styles += paragraph.style;
            links += paragraph.links.len();
        }
    }
    println!(
        "undo_history documents={documents} paragraphs={paragraphs} edits={edits} undone={undone} left={left} bytes={bytes} styles={styles} links={links}"
    );
}
