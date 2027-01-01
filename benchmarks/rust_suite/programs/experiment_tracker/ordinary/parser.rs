//! Reads the tokens of a statement.

use crate::ast::*;
use crate::error::{Fault, Result};
use crate::lexer::Token;
use crate::number::{real, Number, LIMIT, UNIT};
use crate::statistics::Statistic;
use crate::value::Literal;

const MAX_DEPTH: usize = 100;
const MAX_TRIALS: u64 = 100_000;
const DEFAULT_CHART_POINTS: usize = 200;

pub fn parse(tokens: &[Token]) -> Result<Statement> {
    let mut parser = Parser {
        tokens,
        at: 0,
        depth: 0,
    };
    let statement = parser.statement()?;
    match parser.peek() {
        Token::End => Ok(statement),
        _ => Err(Fault::Syntax),
    }
}

struct Parser<'a> {
    /// The last one is `End`, which is never taken.
    tokens: &'a [Token],
    at: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &'a Token {
        &self.tokens[self.at]
    }

    fn accept_symbol(&mut self, symbol: &str) -> bool {
        let found = matches!(self.peek(), Token::Symbol(s) if *s == symbol);
        self.at += usize::from(found);
        found
    }

    fn accept_word(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Token::Name(name) if name == word);
        self.at += usize::from(found);
        found
    }

    fn symbol(&mut self, symbol: &str) -> Result<()> {
        self.accept_symbol(symbol)
            .then_some(())
            .ok_or(Fault::Syntax)
    }

    fn word(&mut self, word: &str) -> Result<()> {
        self.accept_word(word).then_some(()).ok_or(Fault::Syntax)
    }

    fn name(&mut self) -> Result<String> {
        let Token::Name(name) = self.peek() else {
            return Err(Fault::Syntax);
        };
        self.at += 1;
        Ok(name.clone())
    }

    fn text(&mut self) -> Result<String> {
        let Token::Text(text) = self.peek() else {
            return Err(Fault::Syntax);
        };
        self.at += 1;
        Ok(text.clone())
    }

    fn number(&mut self) -> Result<Number> {
        let Token::Number(number) = self.peek() else {
            return Err(Fault::Syntax);
        };
        self.at += 1;
        Ok(*number)
    }

    fn whole(&mut self, low: u64, high: u64) -> Result<u64> {
        match self.number()? {
            Number::Whole(n) if (low..=high).contains(&n) => Ok(n),
            Number::Whole(_) => Err(Fault::Range),
            Number::Units(_) => Err(Fault::Syntax),
        }
    }

    fn any_whole(&mut self) -> Result<u64> {
        self.whole(0, LIMIT)
    }

    /// `[-] number` in units.
    fn units(&mut self) -> Result<i64> {
        let negative = self.accept_symbol("-");
        let units = self.number()?.units()?;
        Ok(if negative { -units } else { units })
    }

    fn literal(&mut self) -> Result<Literal> {
        if let Token::Text(_) = self.peek() {
            return self.text().map(Literal::Text);
        }
        if self.accept_word("true") {
            return Ok(Literal::Bool(true));
        }
        if self.accept_word("false") {
            return Ok(Literal::Bool(false));
        }
        self.units().map(Literal::Number)
    }

    /// One or more with commas between them.
    fn list<T>(&mut self, mut read: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let mut found = vec![read(self)?];
        while self.accept_symbol(",") {
            found.push(read(self)?);
        }
        Ok(found)
    }

    fn literals(&mut self) -> Result<Vec<Literal>> {
        self.symbol("(")?;
        let found = self.list(Self::literal)?;
        self.symbol(")")?;
        Ok(found)
    }

    /// Reads what follows `word`, if it is there.
    fn after<T>(
        &mut self,
        word: &str,
        read: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<Option<T>> {
        if self.accept_word(word) {
            read(self).map(Some)
        } else {
            Ok(None)
        }
    }

    fn time(&mut self) -> Result<Option<u64>> {
        self.after("at", Self::any_whole)
    }

    fn filter(&mut self) -> Result<Option<Expr>> {
        self.after("where", Self::expr)
    }

    fn points(&mut self) -> Result<Option<usize>> {
        self.after("points", |p| Ok(p.whole(3, 100_000)? as usize))
    }

    fn title(&mut self) -> Result<Option<String>> {
        self.after("title", Self::text)
    }

    fn smooth(&mut self) -> Result<Smooth> {
        if !self.accept_word("smooth") {
            return Ok(Smooth::None);
        }
        if self.accept_word("ema") {
            let weight = self.number()?.units()?;
            return if weight < UNIT {
                Ok(Smooth::Ema(real(weight)))
            } else {
                Err(Fault::Range)
            };
        }
        if self.accept_word("mean") {
            return Ok(Smooth::Mean(self.whole(1, 10_000)? as usize));
        }
        self.word("median")?;
        Ok(Smooth::Median(self.whole(1, 10_000)? as usize))
    }

    fn statement(&mut self) -> Result<Statement> {
        let word = self.name()?;
        Ok(match word.as_str() {
            "project" => Statement::Project(self.name()?),
            "start" => Statement::Start {
                project: self.name()?,
                name: self.text()?,
                parent: self.after("in", Self::any_whole)?,
                time: self.time()?,
            },
            "set" => self.set()?,
            "log" => {
                let run = self.any_whole()?;
                self.word("step")?;
                Statement::Log {
                    run,
                    step: self.any_whole()?,
                    values: self.list(Self::logged)?,
                }
            }
            "finish" => Statement::Finish {
                run: self.any_whole()?,
                state: if self.accept_word("failed") {
                    State::Failed
                } else if self.accept_word("killed") {
                    State::Killed
                } else {
                    State::Finished
                },
                time: self.time()?,
            },
            "delete" => Statement::Delete(self.any_whole()?),
            "artefact" => {
                let (run, name) = (self.any_whole()?, self.text()?);
                let contents = if self.accept_word("from") {
                    Contents::File(self.text()?)
                } else {
                    self.word("text")?;
                    Contents::Text(self.text()?)
                };
                Statement::Artefact(run, name, contents)
            }
            "fetch" => {
                let (run, name) = (self.any_whole()?, self.text()?);
                let version = self.after("version", |p| p.whole(1, LIMIT))?;
                self.word("to")?;
                Statement::Fetch {
                    run,
                    name,
                    version,
                    file: self.text()?,
                }
            }
            "artefacts" => Statement::Artefacts(self.any_whole()?),
            "show" => Statement::Show(self.any_whole()?),
            "tree" => Statement::Tree(self.name()?),
            "status" => Statement::Status,
            "runs" => Statement::Runs(self.query()?),
            "count" => Statement::Count(self.name()?, self.filter()?),
            "compare" => {
                let runs = self.list(Self::any_whole)?;
                let metrics = self.after("metrics", |p| p.list(Self::name))?;
                Statement::Compare(runs, metrics)
            }
            "importance" => {
                let project = self.name()?;
                self.word("of")?;
                Statement::Importance(project, self.metric()?, self.filter()?)
            }
            "series" => Statement::Series {
                run: self.any_whole()?,
                metric: self.name()?,
                smooth: self.smooth()?,
                points: self.points()?,
            },
            "chart" => self.chart()?,
            "report" => {
                let project = self.name()?;
                self.word("to")?;
                Statement::Report {
                    project,
                    file: self.text()?,
                    title: self.title()?,
                    by: self.after("by", Self::metric)?,
                }
            }
            "export" => {
                let project = self.name()?;
                self.word("to")?;
                Statement::Export {
                    project,
                    file: self.text()?,
                    filter: self.filter()?,
                }
            }
            "import" => {
                let file = self.text()?;
                self.word("into")?;
                Statement::Import {
                    file,
                    project: self.name()?,
                }
            }
            "sweep" => self.sweep()?,
            "trial" => Statement::Trial(self.name()?, self.time()?),
            "advance" => Statement::Advance(self.name()?),
            "trials" => Statement::Trials(self.name()?),
            "checkpoint" => Statement::Checkpoint,
            "compact" => Statement::Compact,
            "gc" => Statement::Gc,
            "reopen" => Statement::Reopen,
            "tear" => Statement::Tear(self.any_whole()?),
            "damage" => Statement::Damage(self.text()?, self.any_whole()?),
            _ => return Err(Fault::Syntax),
        })
    }

    fn set(&mut self) -> Result<Statement> {
        let run = self.any_whole()?;
        if self.accept_word("param") {
            return Ok(Statement::SetParams(
                run,
                self.list(|p| p.pair(Self::literal))?,
            ));
        }
        self.word("tag")?;
        Ok(Statement::SetTags(run, self.list(|p| p.pair(Self::text))?))
    }

    fn pair<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<(String, T)> {
        let name = self.name()?;
        self.symbol("=")?;
        Ok((name, read(self)?))
    }

    fn logged(&mut self) -> Result<(String, Option<i64>)> {
        self.pair(|p| {
            if p.accept_word("nan") {
                Ok(None)
            } else {
                p.units().map(Some)
            }
        })
    }

    fn query(&mut self) -> Result<Query> {
        let project = self.name()?;
        let filter = self.filter()?;
        let group = self.after("group", |p| p.list(Self::item))?;
        let select = self.after("select", |p| p.list(Self::item))?;
        let order = self.after("order", |p| p.list(Self::sort))?;
        let limit = self.after("limit", Self::any_whole)?;
        let offset = match limit {
            Some(_) => self.after("offset", Self::any_whole)?,
            None => None,
        };
        Ok(Query {
            project,
            filter,
            group: group.unwrap_or_default(),
            select: select.unwrap_or_default(),
            order: order.unwrap_or_default(),
            limit: limit.map(|n| n as usize),
            offset: offset.unwrap_or(0) as usize,
        })
    }

    fn item(&mut self) -> Result<Item> {
        Ok(Item {
            expr: self.expr()?,
            name: self.after("as", Self::name)?,
        })
    }

    fn sort(&mut self) -> Result<Sort> {
        Ok(Sort {
            expr: self.expr()?,
            descending: self.accept_word("desc"),
        })
    }

    fn chart(&mut self) -> Result<Statement> {
        let project = self.name()?;
        self.word("metric")?;
        let metric = self.name()?;
        self.word("to")?;
        let file = self.text()?;
        let filter = self.filter()?;
        let band = self.after("band", Self::expr)?;
        let smooth = self.smooth()?;
        let points = self.points()?.unwrap_or(DEFAULT_CHART_POINTS);
        let log = self.accept_word("log");
        let side = |p: &mut Self| p.whole(300, 10_000).map(|n| n as u32);
        let size = self.after("size", |p| Ok((side(p)?, side(p)?)))?;
        let title = self.title()?;
        Ok(Statement::Chart {
            project,
            file,
            filter,
            chart: Chart {
                metric,
                band,
                smooth,
                points,
                log,
                size: size.unwrap_or((640, 400)),
                title,
            },
        })
    }

    fn sweep(&mut self) -> Result<Statement> {
        let name = self.name()?;
        self.word("on")?;
        let project = self.name()?;
        let method = self.method()?;
        self.word("over")?;
        Ok(Statement::Sweep {
            name,
            project,
            method,
            axes: self.list(Self::axis)?,
        })
    }

    fn method(&mut self) -> Result<Method> {
        if self.accept_word("grid") {
            return Ok(Method::Grid);
        }
        let halves = !self.accept_word("random");
        if halves {
            self.word("halving")?;
        }
        let trials = self.whole(1, MAX_TRIALS)?;
        self.word("seed")?;
        let seed = self.whole(1, 2_147_483_646)?;
        let mut halving = None;
        if halves {
            self.word("rounds")?;
            let rounds = self.whole(1, 20)?;
            self.word("keep")?;
            let keep = self.whole(2, 100)?;
            self.word("by")?;
            halving = Some(Halving {
                rounds,
                keep,
                metric: self.metric()?,
                highest: self.accept_word("highest"),
            });
        }
        Ok(Method::Random {
            trials,
            seed,
            halving,
        })
    }

    fn axis(&mut self) -> Result<Axis> {
        let name = self.name()?;
        if self.accept_word("in") {
            let domain = Domain::Choice(self.literals()?);
            return Ok(Axis { name, domain });
        }
        self.word("from")?;
        let low = self.units()?;
        self.word("to")?;
        let high = self.units()?;
        let scale = if self.accept_word("log") {
            Scale::Log
        } else if self.accept_word("whole") {
            Scale::Whole
        } else {
            Scale::Linear
        };
        let domain = Domain::Between(low, high, scale);
        Ok(Axis { name, domain })
    }

    /// `metric.NAME [. STATISTIC]`
    fn metric(&mut self) -> Result<Metric> {
        self.word("metric")?;
        self.symbol(".")?;
        let name = self.name()?;
        if !self.accept_symbol(".") {
            return Ok(Metric {
                name,
                statistic: Statistic::Last,
                written: None,
            });
        }
        let word = self.name()?;
        if word == "at" || word == "tail" {
            self.symbol("(")?;
            let n = self.any_whole()?;
            let statistic = Statistic::with_argument(&word, n)?;
            self.symbol(")")?;
            return Ok(Metric {
                name,
                statistic,
                written: Some(format!("{word}({n})")),
            });
        }
        Ok(Metric {
            name,
            statistic: Statistic::from_name(&word)?,
            written: Some(word),
        })
    }

    /// Reads something one level deeper.
    fn deeper<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Fault::Range);
        }
        let found = read(self)?;
        self.depth -= 1;
        Ok(found)
    }

    fn expr(&mut self) -> Result<Expr> {
        let mut left = self.conjunction()?;
        while self.accept_word("or") {
            left = Expr::Or(Box::new(left), Box::new(self.conjunction()?));
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Result<Expr> {
        let mut left = self.negation()?;
        while self.accept_word("and") {
            left = Expr::And(Box::new(left), Box::new(self.negation()?));
        }
        Ok(left)
    }

    fn negation(&mut self) -> Result<Expr> {
        if self.accept_word("not") {
            let inner = self.deeper(Self::negation)?;
            return Ok(Expr::Not(Box::new(inner)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Expr> {
        let left = Box::new(self.sum()?);
        let comparison = match self.peek() {
            Token::Symbol("==") => Comparison::Equal,
            Token::Symbol("!=") => Comparison::Different,
            Token::Symbol("<") => Comparison::Less,
            Token::Symbol("<=") => Comparison::LessEqual,
            Token::Symbol(">") => Comparison::Greater,
            Token::Symbol(">=") => Comparison::GreaterEqual,
            _ => {
                if self.accept_symbol("~") {
                    return Ok(Expr::Matches(left, self.text()?));
                }
                if self.accept_word("in") {
                    return Ok(Expr::In(left, self.literals()?));
                }
                if self.accept_word("is") {
                    let negated = self.accept_word("not");
                    self.word("missing")?;
                    let missing = Expr::IsMissing(left);
                    return Ok(if negated {
                        Expr::Not(Box::new(missing))
                    } else {
                        missing
                    });
                }
                return Ok(*left);
            }
        };
        self.at += 1;
        Ok(Expr::Compare(comparison, left, Box::new(self.sum()?)))
    }

    fn sum(&mut self) -> Result<Expr> {
        let mut left = self.product()?;
        loop {
            let op = match self.peek() {
                Token::Symbol("+") => Arithmetic::Add,
                Token::Symbol("-") => Arithmetic::Subtract,
                _ => return Ok(left),
            };
            self.at += 1;
            left = Expr::Calculate(op, Box::new(left), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Expr> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Token::Symbol("*") => Arithmetic::Multiply,
                Token::Symbol("/") => Arithmetic::Divide,
                _ => return Ok(left),
            };
            self.at += 1;
            left = Expr::Calculate(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr> {
        if self.accept_symbol("-") {
            let inner = self.deeper(Self::unary)?;
            return Ok(Expr::Negate(Box::new(inner)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr> {
        match self.peek() {
            Token::Number(number) => {
                self.at += 1;
                return Ok(Expr::Number(*number));
            }
            Token::Text(_) => return self.text().map(Expr::Text),
            Token::Name(word) if word == "metric" => return self.metric().map(Expr::Metric),
            _ => {}
        }
        if self.accept_symbol("(") {
            let inner = self.deeper(Self::expr)?;
            self.symbol(")")?;
            return Ok(inner);
        }
        let name = self.name()?;
        match name.as_str() {
            "true" => return Ok(Expr::Bool(true)),
            "false" => return Ok(Expr::Bool(false)),
            "not" => return Err(Fault::Syntax),
            "param" => {
                self.symbol(".")?;
                return self.name().map(Expr::Param);
            }
            "tag" => {
                self.symbol(".")?;
                return self.name().map(Expr::Tag);
            }
            _ => {}
        }
        if !self.accept_symbol("(") {
            return Ok(Expr::Plain(name));
        }
        let arguments = self.deeper(|p| match p.peek() {
            Token::Symbol(")") => Ok(Vec::new()),
            _ => p.list(Self::expr),
        })?;
        self.symbol(")")?;
        Ok(Expr::Call(name, arguments))
    }
}
