//! The commands of a script.

use crate::error::{Error, Result};
use crate::lexer::{self, Token};
use crate::value::{Type, Value};

/// A view by its name, with a version or without one for the newest.
#[derive(Debug)]
pub struct ViewRef {
    pub name: String,
    pub version: Option<i64>,
}

/// A key with its type.
#[derive(Debug)]
pub struct Key {
    pub kind: Type,
    pub value: Value,
}

#[derive(Debug)]
pub enum Described {
    Entity(String),
    Source(String),
    View(ViewRef),
    Service(String),
}

#[derive(Debug)]
pub enum Command {
    Apply {
        file: String,
    },
    Ingest {
        source: String,
        file: String,
    },
    /// `to` is `None` for `closed`.
    Compute {
        view: ViewRef,
        to: Option<i64>,
    },
    Backfill {
        view: ViewRef,
        from: i64,
    },
    Compact {
        view: ViewRef,
    },
    Materialize {
        view: ViewRef,
    },
    Training {
        service: String,
        requests: String,
        name: String,
    },
    Serve {
        service: String,
        requests: String,
        answers: String,
        batch: usize,
    },
    Drift {
        service: String,
        name: String,
    },
    Show {
        view: ViewRef,
        key: Key,
    },
    Online {
        view: ViewRef,
        key: Key,
    },
    Lineage {
        first: ViewRef,
        second: String,
    },
    Describe(Described),
    List,
    Checkpoint,
    Reopen,
    Check,
    Files,
    Print {
        file: String,
    },
    Cut {
        file: String,
        size: usize,
    },
    Flip {
        file: String,
        place: usize,
    },
}

struct Words {
    tokens: std::vec::IntoIter<(Token, usize)>,
}

impl Words {
    fn next(&mut self) -> Result<Token> {
        self.tokens
            .next()
            .map(|(token, _)| token)
            .ok_or(Error::Usage)
    }

    fn name(&mut self) -> Result<String> {
        match self.next()? {
            Token::Name(name) => Ok(name),
            _ => Err(Error::Usage),
        }
    }

    fn expect(&mut self, word: &str) -> Result<()> {
        if self.name()? == word {
            Ok(())
        } else {
            Err(Error::Usage)
        }
    }

    fn text(&mut self) -> Result<String> {
        match self.next()? {
            Token::Text(text) => Ok(text),
            _ => Err(Error::Usage),
        }
    }

    fn number(&mut self) -> Result<i64> {
        match self.next()? {
            Token::Number(number) => Ok(number),
            _ => Err(Error::Usage),
        }
    }

    fn time(&mut self) -> Result<i64> {
        match self.next()? {
            Token::Time(time) => Ok(time),
            _ => Err(Error::Usage),
        }
    }

    fn view(&mut self) -> Result<ViewRef> {
        let name = self.name()?;
        let version = match self.tokens.as_slice().first() {
            Some(&(Token::Version(version), _)) => {
                self.tokens.next();
                Some(version)
            }
            _ => None,
        };
        Ok(ViewRef { name, version })
    }

    fn key(&mut self) -> Result<Key> {
        let (kind, value) = match self.next()? {
            Token::Text(text) => (Type::Str, Value::Text(text)),
            Token::Number(number) => (Type::Int, Value::Number(number)),
            Token::Symbol("-") => (Type::Int, Value::Number(-self.number()?)),
            _ => return Err(Error::Usage),
        };
        Ok(Key { kind, value })
    }
}

pub fn parse(line: &str) -> Result<Command> {
    let tokens = lexer::tokenize(line).map_err(|_| Error::Token)?.tokens;
    let mut words = Words {
        tokens: tokens.into_iter(),
    };
    let command = match words.name()?.as_str() {
        "apply" => Command::Apply {
            file: words.text()?,
        },
        "ingest" => Command::Ingest {
            source: words.name()?,
            file: words.text()?,
        },
        "compute" => {
            let view = words.view()?;
            words.expect("to")?;
            let to = match words.next()? {
                Token::Time(time) => Some(time),
                Token::Name(name) if name == "closed" => None,
                _ => return Err(Error::Usage),
            };
            Command::Compute { view, to }
        }
        "backfill" => {
            let view = words.view()?;
            words.expect("from")?;
            let from = words.time()?;
            Command::Backfill { view, from }
        }
        "compact" => Command::Compact {
            view: words.view()?,
        },
        "materialize" => Command::Materialize {
            view: words.view()?,
        },
        "training" => {
            let (service, requests) = (words.name()?, words.text()?);
            words.expect("to")?;
            Command::Training {
                service,
                requests,
                name: words.text()?,
            }
        }
        "serve" => {
            let (service, requests) = (words.name()?, words.text()?);
            words.expect("to")?;
            let answers = words.text()?;
            words.expect("batch")?;
            let batch = words.number()?;
            if !(1..=10_000).contains(&batch) {
                return Err(Error::Usage);
            }
            Command::Serve {
                service,
                requests,
                answers,
                batch: batch as usize,
            }
        }
        "drift" => Command::Drift {
            service: words.name()?,
            name: words.text()?,
        },
        "show" => Command::Show {
            view: words.view()?,
            key: words.key()?,
        },
        "online" => Command::Online {
            view: words.view()?,
            key: words.key()?,
        },
        "lineage" => {
            let first = words.view()?;
            if words.next()? != Token::Symbol(".") {
                return Err(Error::Usage);
            }
            let second = words.name()?;
            Command::Lineage { first, second }
        }
        "describe" => Command::Describe(match words.name()?.as_str() {
            "entity" => Described::Entity(words.name()?),
            "source" => Described::Source(words.name()?),
            "view" => Described::View(words.view()?),
            "service" => Described::Service(words.name()?),
            _ => return Err(Error::Usage),
        }),
        "list" => Command::List,
        "checkpoint" => Command::Checkpoint,
        "reopen" => Command::Reopen,
        "check" => Command::Check,
        "files" => Command::Files,
        "print" => Command::Print {
            file: words.text()?,
        },
        "cut" => Command::Cut {
            file: words.text()?,
            size: words.number()? as usize,
        },
        "flip" => Command::Flip {
            file: words.text()?,
            place: words.number()? as usize,
        },
        _ => return Err(Error::Usage),
    };
    match words.next() {
        Ok(_) => Err(Error::Usage),
        Err(_) => Ok(command),
    }
}
