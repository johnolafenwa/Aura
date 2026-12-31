//! Turns the tokens of a statement into its syntax.

use crate::error::{ensure, Fault, Result};
use crate::hnsw::HnswOptions;
use crate::ivf::IvfOptions;
use crate::lexer::Token;
use crate::syntax::{
    Comparison, Filter, Method, NewIndex, NewPoint, OldIndex, Search, Select, Statement, Target,
};
use crate::value::Value;

const LARGEST_COMPONENT: u64 = 1_000_000;

pub fn parse(tokens: Vec<Token>) -> Result<Statement> {
    let mut parser = Parser {
        tokens: tokens.into_iter().peekable(),
    };
    let statement = parser.statement()?;
    ensure(parser.tokens.next().is_none(), Fault::Syntax)?;
    Ok(statement)
}

struct Parser {
    tokens: std::iter::Peekable<std::vec::IntoIter<Token>>,
}

impl Parser {
    fn next(&mut self) -> Result<Token> {
        self.tokens.next().ok_or(Fault::Syntax)
    }

    fn accept_symbol(&mut self, symbol: &str) -> bool {
        self.tokens
            .next_if(|token| matches!(token, Token::Symbol(s) if *s == symbol))
            .is_some()
    }

    fn accept_reserved(&mut self, word: &str) -> bool {
        self.tokens
            .next_if(|token| matches!(token, Token::Reserved(w) if *w == word))
            .is_some()
    }

    fn accept_word(&mut self, word: &str) -> bool {
        self.tokens
            .next_if(|token| matches!(token, Token::Name(name) if name == word))
            .is_some()
    }

    fn symbol(&mut self, symbol: &str) -> Result<()> {
        ensure(self.accept_symbol(symbol), Fault::Syntax)
    }

    fn reserved(&mut self, word: &str) -> Result<()> {
        ensure(self.accept_reserved(word), Fault::Syntax)
    }

    fn word(&mut self, word: &str) -> Result<()> {
        ensure(self.accept_word(word), Fault::Syntax)
    }

    fn name(&mut self) -> Result<String> {
        match self.next()? {
            Token::Name(name) => Ok(name),
            _ => Err(Fault::Syntax),
        }
    }

    fn text(&mut self) -> Result<String> {
        match self.next()? {
            Token::Text(text) => Ok(text),
            _ => Err(Fault::Syntax),
        }
    }

    /// An integer without a sign.
    fn int(&mut self) -> Result<i64> {
        match self.next()? {
            Token::Int(number) => i64::try_from(number).map_err(|_| Fault::Range),
            _ => Err(Fault::Syntax),
        }
    }

    /// One or more items with commas between them.
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let mut items = vec![item(self)?];
        while self.accept_symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    fn statement(&mut self) -> Result<Statement> {
        let verb = self.name()?;
        Ok(match verb.as_str() {
            "create" if self.accept_word("index") => {
                self.word("on")?;
                let name = self.name()?;
                Statement::CreateIndex {
                    name,
                    index: self.new_index()?,
                }
            }
            "create" => self.create_collection()?,
            "drop" if self.accept_word("index") => {
                self.word("on")?;
                let name = self.name()?;
                Statement::DropIndex {
                    name,
                    index: self.old_index()?,
                }
            }
            "drop" => {
                self.word("collection")?;
                Statement::DropCollection { name: self.name()? }
            }
            "insert" | "upsert" => {
                self.word("into")?;
                let name = self.name()?;
                let points = self.list(Self::point)?;
                Statement::Put {
                    name,
                    points,
                    replace: verb == "upsert",
                }
            }
            "update" => {
                let name = self.name()?;
                self.word("set")?;
                let values = self.list(|p| p.named_value("="))?;
                Statement::Update {
                    name,
                    values,
                    filter: self.optional_filter()?,
                }
            }
            "delete" => {
                self.word("from")?;
                Statement::Delete {
                    name: self.name()?,
                    filter: self.optional_filter()?,
                }
            }
            "get" => Statement::Get {
                name: self.name()?,
                id: self.int()?,
            },
            "count" => Statement::Count {
                name: self.name()?,
                filter: self.optional_filter()?,
            },
            "search" => Statement::Search(self.search()?),
            "explain" => {
                self.word("search")?;
                Statement::Explain(self.search()?)
            }
            "stats" => Statement::Stats { name: self.name()? },
            "collections" => Statement::Collections,
            "compact" => Statement::Compact { name: self.name()? },
            "checkpoint" => Statement::Checkpoint,
            "reopen" => Statement::Reopen,
            "tear" => Statement::Tear { bytes: self.int()? },
            "damage" => Statement::Damage {
                file: self.text()?,
                byte: self.int()?,
            },
            _ => return Err(Fault::Syntax),
        })
    }

    fn create_collection(&mut self) -> Result<Statement> {
        self.word("collection")?;
        let name = self.name()?;
        self.word("dim")?;
        let dim = self.int()?;
        self.word("metric")?;
        let metric = self.name()?;
        let mut fields = Vec::new();
        if self.accept_word("fields") {
            self.symbol("(")?;
            fields = self.list(|p| Ok((p.name()?, p.name()?)))?;
            self.symbol(")")?;
        }
        Ok(Statement::CreateCollection {
            name,
            dim,
            metric,
            fields,
        })
    }

    fn new_index(&mut self) -> Result<NewIndex> {
        if !self.accept_word("using") {
            return Ok(NewIndex::Field(self.field_in_parentheses()?));
        }
        match self.name()?.as_str() {
            "hnsw" => {
                let default = HnswOptions::DEFAULT;
                let [m, ef, seed] =
                    self.options([("m", default.m), ("ef", default.ef), ("seed", default.seed)])?;
                Ok(NewIndex::Hnsw(HnswOptions { m, ef, seed }))
            }
            "ivf" => {
                let default = IvfOptions::DEFAULT;
                let [lists, rounds] =
                    self.options([("lists", default.lists), ("rounds", default.rounds)])?;
                Ok(NewIndex::Ivf(IvfOptions { lists, rounds }))
            }
            "quantized" => Ok(NewIndex::Quantized),
            _ => Err(Fault::Syntax),
        }
    }

    fn old_index(&mut self) -> Result<OldIndex> {
        if !self.accept_word("using") {
            return Ok(OldIndex::Field(self.field_in_parentheses()?));
        }
        match self.name()?.as_str() {
            "hnsw" => Ok(OldIndex::Hnsw),
            "ivf" => Ok(OldIndex::Ivf),
            "quantized" => Ok(OldIndex::Quantized),
            _ => Err(Fault::Syntax),
        }
    }

    fn field_in_parentheses(&mut self) -> Result<String> {
        self.symbol("(")?;
        let field = self.name()?;
        self.symbol(")")?;
        Ok(field)
    }

    /// The options in parentheses, if there are any, over the defaults.
    fn options<const N: usize>(&mut self, options: [(&str, u32); N]) -> Result<[u32; N]> {
        let mut values = options.map(|(_, default)| default);
        if !self.accept_symbol("(") {
            return Ok(values);
        }
        let mut given = [false; N];
        self.list(|p| {
            let name = p.name()?;
            let at = options
                .iter()
                .position(|(o, _)| *o == name)
                .ok_or(Fault::Syntax)?;
            p.symbol("=")?;
            let value = p.int()?;
            ensure(!given[at], Fault::Duplicate)?;
            given[at] = true;
            values[at] = u32::try_from(value).map_err(|_| Fault::Range)?;
            Ok(())
        })?;
        self.symbol(")")?;
        Ok(values)
    }

    fn point(&mut self) -> Result<NewPoint> {
        let id = self.int()?;
        let vector = self.vector()?;
        let mut values = Vec::new();
        if self.accept_symbol("{") && !self.accept_symbol("}") {
            values = self.list(|p| p.named_value(":"))?;
            self.symbol("}")?;
        }
        Ok(NewPoint { id, vector, values })
    }

    fn vector(&mut self) -> Result<Vec<i32>> {
        self.symbol("[")?;
        let vector = self.list(Self::component)?;
        self.symbol("]")?;
        Ok(vector)
    }

    fn component(&mut self) -> Result<i32> {
        let negative = self.accept_symbol("-");
        let size = match self.next()? {
            Token::Int(number) => number.saturating_mul(1000),
            Token::Decimal(thousandths) => thousandths,
            _ => return Err(Fault::Syntax),
        };
        ensure(size <= LARGEST_COMPONENT, Fault::Range)?;
        Ok(if negative {
            -(size as i32)
        } else {
            size as i32
        })
    }

    fn named_value(&mut self, sign: &str) -> Result<(String, Value)> {
        let name = self.name()?;
        self.symbol(sign)?;
        Ok((name, self.value()?))
    }

    fn value(&mut self) -> Result<Value> {
        Ok(match self.next()? {
            Token::Symbol("-") => match self.next()? {
                Token::Int(number) => {
                    Value::Int(0_i64.checked_sub_unsigned(number).ok_or(Fault::Range)?)
                }
                _ => return Err(Fault::Syntax),
            },
            Token::Int(number) => Value::Int(i64::try_from(number).map_err(|_| Fault::Range)?),
            Token::Text(text) => Value::Text(text),
            Token::Reserved("null") => Value::Null,
            Token::Reserved("true") => Value::Bool(true),
            Token::Reserved("false") => Value::Bool(false),
            Token::Symbol("[") if self.accept_symbol("]") => Value::Tags(Vec::new()),
            Token::Symbol("[") => {
                let mut tags = self.list(Self::text)?;
                self.symbol("]")?;
                tags.sort_unstable();
                tags.dedup();
                Value::Tags(tags)
            }
            _ => return Err(Fault::Syntax),
        })
    }

    /// A value of a filter, which is not null.
    fn operand(&mut self) -> Result<Value> {
        match self.value()? {
            Value::Null => Err(Fault::Syntax),
            value => Ok(value),
        }
    }

    fn optional_filter(&mut self) -> Result<Option<Filter>> {
        if self.accept_word("where") {
            self.filter().map(Some)
        } else {
            Ok(None)
        }
    }

    fn filter(&mut self) -> Result<Filter> {
        let mut left = self.conjunction()?;
        while self.accept_reserved("or") {
            left = Filter::Or(Box::new(left), Box::new(self.conjunction()?));
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Result<Filter> {
        let mut left = self.negation()?;
        while self.accept_reserved("and") {
            left = Filter::And(Box::new(left), Box::new(self.negation()?));
        }
        Ok(left)
    }

    fn negation(&mut self) -> Result<Filter> {
        if self.accept_reserved("not") {
            return Ok(Filter::Not(Box::new(self.negation()?)));
        }
        if self.accept_symbol("(") {
            let filter = self.filter()?;
            self.symbol(")")?;
            return Ok(filter);
        }
        self.test()
    }

    fn test(&mut self) -> Result<Filter> {
        let name = self.name()?;
        if let Some(comparison) = self.accept_comparison() {
            return Ok(Filter::Compare {
                name,
                comparison,
                value: self.operand()?,
            });
        }
        if self.accept_reserved("has") {
            return Ok(Filter::Has {
                name,
                tag: self.text()?,
            });
        }
        let is = self.accept_reserved("is");
        let negated = self.accept_reserved("not");
        let test = if is {
            self.reserved("null")?;
            Filter::IsNull { name }
        } else if self.accept_reserved("in") {
            self.symbol("(")?;
            let values = self.list(Self::operand)?;
            self.symbol(")")?;
            Filter::In { name, values }
        } else {
            self.reserved("between")?;
            let low = self.operand()?;
            self.reserved("and")?;
            Filter::Between {
                name,
                low,
                high: self.operand()?,
            }
        };
        Ok(if negated {
            Filter::Not(Box::new(test))
        } else {
            test
        })
    }

    fn accept_comparison(&mut self) -> Option<Comparison> {
        let comparison = match self.tokens.peek()? {
            Token::Symbol("==") => Comparison::Equal,
            Token::Symbol("!=") => Comparison::NotEqual,
            Token::Symbol("<") => Comparison::Less,
            Token::Symbol("<=") => Comparison::LessEqual,
            Token::Symbol(">") => Comparison::Greater,
            Token::Symbol(">=") => Comparison::GreaterEqual,
            _ => return None,
        };
        self.tokens.next();
        Some(comparison)
    }

    fn search(&mut self) -> Result<Search> {
        let name = self.name()?;
        self.word("near")?;
        let targets = self.list(|p| {
            if p.accept_word("id") {
                p.int().map(Target::Id)
            } else {
                p.vector().map(Target::Vector)
            }
        })?;
        self.word("limit")?;
        let limit = self.int()?;
        let filter = self.optional_filter()?;
        let using = if self.accept_word("using") {
            Some(self.method()?)
        } else {
            None
        };
        let (mut ef, mut probe, mut oversample) = (None, None, None);
        loop {
            let option = if self.accept_word("ef") {
                &mut ef
            } else if self.accept_word("probe") {
                &mut probe
            } else if self.accept_word("oversample") {
                &mut oversample
            } else {
                break;
            };
            let value = self.int()?;
            ensure(option.replace(value).is_none(), Fault::Duplicate)?;
        }
        let select = if !self.accept_word("select") {
            Select::Fields(Vec::new())
        } else if self.accept_symbol("*") {
            Select::All
        } else {
            Select::Fields(self.list(Self::name)?)
        };
        Ok(Search {
            name,
            targets,
            limit,
            filter,
            using,
            ef: ef.unwrap_or(64),
            probe: probe.unwrap_or(4),
            oversample: oversample.unwrap_or(4),
            select,
        })
    }

    fn method(&mut self) -> Result<Method> {
        Ok(match self.name()?.as_str() {
            "exact" => Method::Exact,
            "quantized" => Method::Quantized,
            "ivf" => Method::Ivf,
            "hnsw" => Method::Hnsw,
            "filter" => Method::Filter,
            _ => return Err(Fault::Syntax),
        })
    }
}
