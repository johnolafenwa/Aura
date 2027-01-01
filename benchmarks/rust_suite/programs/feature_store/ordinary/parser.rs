//! Reads definitions from text.

use crate::ast::*;
use crate::calendar::DAY;
use crate::error::{Error, Result};
use crate::lexer::{self, Token, Tokens};
use crate::value::{Type, Value};

const LARGEST_VERSION: i64 = 1_000_000;

pub fn parse_file(text: &str) -> Result<Vec<Definition>> {
    let Tokens { tokens, last_line } = lexer::tokenize(text).map_err(Error::Syntax)?;
    let mut parser = Parser {
        tokens,
        last_line,
        at: 0,
    };
    let mut definitions = Vec::new();
    while parser.at < parser.tokens.len() {
        definitions.push(parser.definition()?);
    }
    Ok(definitions)
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    last_line: usize,
    at: usize,
}

/// Checks that a property was not there before. `line` is where its first word stands.
fn first<T>(property: &Option<T>, line: usize) -> Result<()> {
    match property {
        Some(_) => Err(Error::Syntax(line)),
        None => Ok(()),
    }
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(token, _)| token)
    }

    fn line(&self) -> usize {
        self.tokens
            .get(self.at)
            .map_or(self.last_line, |&(_, line)| line)
    }

    /// The error that the token here is a wrong one.
    fn unexpected<T>(&self) -> Result<T> {
        Err(Error::Syntax(self.line()))
    }

    /// Takes the token here when `accept` finds a value in it.
    fn take<T>(&mut self, accept: impl Fn(&Token) -> Option<T>) -> Result<T> {
        match self.peek().and_then(accept) {
            Some(value) => {
                self.at += 1;
                Ok(value)
            }
            None => self.unexpected(),
        }
    }

    fn next_is(&self, symbol: &str) -> bool {
        matches!(self.peek(), Some(Token::Symbol(next)) if *next == symbol)
    }

    fn take_if(&mut self, symbol: &str) -> bool {
        let found = self.next_is(symbol);
        self.at += usize::from(found);
        found
    }

    fn take_word_if(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Some(Token::Word(next)) if *next == word);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, symbol: &str) -> Result<()> {
        if self.take_if(symbol) {
            Ok(())
        } else {
            self.unexpected()
        }
    }

    fn name(&mut self) -> Result<String> {
        self.take(|token| match token {
            Token::Name(name) => Some(name.clone()),
            _ => None,
        })
    }

    /// A name that the grammar gives as a word in quotes.
    fn expect_name(&mut self, word: &str) -> Result<()> {
        if self.take_name_if(word) {
            Ok(())
        } else {
            self.unexpected()
        }
    }

    fn take_name_if(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Some(Token::Name(name)) if name == word);
        self.at += usize::from(found);
        found
    }

    fn number(&mut self) -> Result<i64> {
        self.take(|token| match token {
            Token::Number(number) => Some(*number),
            _ => None,
        })
    }

    fn duration(&mut self) -> Result<i64> {
        self.take(|token| match token {
            Token::Duration(seconds) => Some(*seconds),
            _ => None,
        })
    }

    fn type_of(&mut self, allowed: &[Type]) -> Result<Type> {
        self.take(|token| match token {
            Token::Name(name) => allowed.iter().copied().find(|kind| kind.name() == name),
            _ => None,
        })
    }

    fn definition(&mut self) -> Result<Definition> {
        let line = self.line();
        Ok(match self.name()?.as_str() {
            "entity" => Definition::Entity(self.entity()?),
            "source" => Definition::Source(self.source()?),
            "view" => Definition::View(self.view()?),
            "service" => Definition::Service(self.service()?),
            _ => return Err(Error::Syntax(line)),
        })
    }

    fn entity(&mut self) -> Result<Entity> {
        let name = self.name()?;
        self.expect(":")?;
        let kind = self.type_of(&[Type::Int, Type::Str])?;
        self.expect(";")?;
        Ok(Entity { name, kind })
    }

    fn source(&mut self) -> Result<Source> {
        let name = self.name()?;
        self.expect("{")?;
        let (mut time, mut key, mut late) = (None, None, None);
        let (mut entities, mut fields) = (Vec::new(), Vec::new());
        while !self.next_is("}") {
            let line = self.line();
            match self.name()?.as_str() {
                "entity" => {
                    let entity = self.name()?;
                    self.expect("=")?;
                    let column = self.name()?;
                    entities.push(EntityColumn { entity, column });
                }
                "time" => {
                    first(&time, line)?;
                    time = Some(self.name()?);
                }
                "key" => {
                    first(&key, line)?;
                    let name = self.name()?;
                    self.expect(":")?;
                    key = Some((name, self.type_of(&[Type::Int, Type::Str])?));
                }
                "late" => {
                    first(&late, line)?;
                    late = Some(self.duration()?);
                }
                "field" => {
                    let name = self.name()?;
                    self.expect(":")?;
                    let kind = self.type_of(&[Type::Int, Type::Dec, Type::Bool, Type::Str])?;
                    let required = self.take_name_if("required");
                    fields.push(Field {
                        name,
                        kind,
                        required,
                    });
                }
                _ => return Err(Error::Syntax(line)),
            }
            self.expect(";")?;
        }
        let (Some(time), false) = (time, entities.is_empty()) else {
            return self.unexpected();
        };
        self.expect("}")?;
        Ok(Source {
            name,
            entities,
            time,
            key,
            late: late.unwrap_or(0),
            fields,
        })
    }

    fn view(&mut self) -> Result<View> {
        let name = self.name()?;
        self.expect_name("version")?;
        let version = self.take(|token| match token {
            Token::Number(number) if (1..=LARGEST_VERSION).contains(number) => Some(*number),
            _ => None,
        })?;
        self.expect("{")?;
        let (mut source, mut entity, mut every, mut ttl) = (None, None, None, None);
        let (mut delay, mut partition, mut filter) = (None, None, None);
        let mut items = Vec::new();
        while !self.next_is("}") {
            let line = self.line();
            match self.name()?.as_str() {
                "from" => {
                    first(&source, line)?;
                    source = Some(self.name()?);
                }
                "by" => {
                    first(&entity, line)?;
                    entity = Some(self.name()?);
                }
                "every" => {
                    first(&every, line)?;
                    every = Some(self.duration()?);
                }
                "ttl" => {
                    first(&ttl, line)?;
                    ttl = Some(self.duration()?);
                }
                "delay" => {
                    first(&delay, line)?;
                    delay = Some(self.duration()?);
                }
                "partition" => {
                    first(&partition, line)?;
                    partition = Some(self.duration()?);
                }
                "where" => {
                    first(&filter, line)?;
                    filter = Some(self.expr()?);
                }
                "feature" => items.push(Item::Feature(self.feature()?)),
                "derive" => items.push(Item::Derive(self.derive()?)),
                _ => return Err(Error::Syntax(line)),
            }
            self.expect(";")?;
        }
        let (Some(source), Some(entity), Some(every), Some(ttl)) = (source, entity, every, ttl)
        else {
            return self.unexpected();
        };
        self.expect("}")?;
        Ok(View {
            name,
            version,
            source,
            entity,
            every,
            ttl,
            delay: delay.unwrap_or(0),
            partition: partition.unwrap_or(DAY),
            filter,
            items,
        })
    }

    fn feature(&mut self) -> Result<Feature> {
        let name = self.name()?;
        self.expect("=")?;
        let function = self.name()?;
        self.expect("(")?;
        let (mut field, mut percent) = (None, None);
        if !self.next_is(")") {
            field = Some(self.name()?);
            if self.take_if(",") {
                percent = Some(self.number()?);
            }
        }
        self.expect(")")?;
        self.expect_name("over")?;
        Ok(Feature {
            name,
            function,
            field,
            percent,
            window: self.duration()?,
            default: self.default()?,
        })
    }

    fn derive(&mut self) -> Result<Derive> {
        let name = self.name()?;
        self.expect("=")?;
        Ok(Derive {
            name,
            expr: self.expr()?,
            default: self.default()?,
        })
    }

    fn default(&mut self) -> Result<Option<Literal>> {
        if !self.take_name_if("default") {
            return Ok(None);
        }
        let negative = self.take_if("-");
        let line = self.line();
        let mut literal = self.literal()?;
        if negative {
            match &mut literal {
                Literal {
                    kind: Type::Int | Type::Dec,
                    value: Value::Number(number),
                } => *number = -*number,
                _ => return Err(Error::Syntax(line)),
            }
        }
        Ok(Some(literal))
    }

    fn service(&mut self) -> Result<Service> {
        let name = self.name()?;
        self.expect("{")?;
        let (mut uses, mut derives) = (Vec::new(), Vec::new());
        while !self.next_is("}") {
            let line = self.line();
            match self.name()?.as_str() {
                "use" => uses.push(self.used_view()?),
                "derive" => derives.push(self.derive()?),
                _ => return Err(Error::Syntax(line)),
            }
            self.expect(";")?;
        }
        self.expect("}")?;
        Ok(Service {
            name,
            uses,
            derives,
        })
    }

    fn used_view(&mut self) -> Result<Use> {
        let view = self.name()?;
        let version = match self.peek() {
            Some(&Token::Version(version)) => {
                self.at += 1;
                Some(version)
            }
            _ => None,
        };
        let mut names = Vec::new();
        if self.take_if("(") {
            names.push(self.name()?);
            while self.take_if(",") {
                names.push(self.name()?);
            }
            self.expect(")")?;
        }
        Ok(Use {
            view,
            version,
            names,
        })
    }

    fn expr(&mut self) -> Result<Expr> {
        let mut left = self.all()?;
        while self.take_word_if("or") {
            left = Expr::Binary(Operator::Or, Box::new(left), Box::new(self.all()?));
        }
        Ok(left)
    }

    fn all(&mut self) -> Result<Expr> {
        let mut left = self.negated()?;
        while self.take_word_if("and") {
            left = Expr::Binary(Operator::And, Box::new(left), Box::new(self.negated()?));
        }
        Ok(left)
    }

    fn negated(&mut self) -> Result<Expr> {
        if self.take_word_if("not") {
            return Ok(Expr::Not(Box::new(self.negated()?)));
        }
        self.test()
    }

    fn test(&mut self) -> Result<Expr> {
        use Operator::*;
        let left = self.sum()?;
        if self.take_word_if("is") {
            let negative = self.take_word_if("not");
            if !self.take_word_if("null") {
                return self.unexpected();
            }
            let test = Expr::IsNull(Box::new(left));
            return Ok(if negative {
                Expr::Not(Box::new(test))
            } else {
                test
            });
        }
        let comparisons = [Equal, NotEqual, Less, LessEqual, Greater, GreaterEqual];
        match self.take_operator(&comparisons) {
            Some(operator) => {
                let right = self.sum()?;
                Ok(Expr::Binary(operator, Box::new(left), Box::new(right)))
            }
            None => Ok(left),
        }
    }

    fn take_operator(&mut self, operators: &[Operator]) -> Option<Operator> {
        operators
            .iter()
            .copied()
            .find(|operator| self.take_if(operator.symbol()))
    }

    fn sum(&mut self) -> Result<Expr> {
        let mut left = self.product()?;
        while let Some(operator) = self.take_operator(&[Operator::Add, Operator::Subtract]) {
            left = Expr::Binary(operator, Box::new(left), Box::new(self.product()?));
        }
        Ok(left)
    }

    fn product(&mut self) -> Result<Expr> {
        let mut left = self.signed()?;
        while let Some(operator) = self.take_operator(&[Operator::Multiply, Operator::Divide]) {
            left = Expr::Binary(operator, Box::new(left), Box::new(self.signed()?));
        }
        Ok(left)
    }

    fn signed(&mut self) -> Result<Expr> {
        if self.take_if("-") {
            return Ok(Expr::Negate(Box::new(self.signed()?)));
        }
        self.operand()
    }

    fn operand(&mut self) -> Result<Expr> {
        if self.take_if("(") {
            let inner = self.expr()?;
            self.expect(")")?;
            return Ok(inner);
        }
        if !matches!(self.peek(), Some(Token::Name(_))) {
            return Ok(Expr::Literal(self.literal()?));
        }
        let name = self.name()?;
        if self.take_if(".") {
            return Ok(Expr::Member(name, self.name()?));
        }
        if !self.take_if("(") {
            return Ok(Expr::Name(name));
        }
        let mut arguments = Vec::new();
        if !self.take_if(")") {
            arguments.push(self.expr()?);
            while self.take_if(",") {
                arguments.push(self.expr()?);
            }
            self.expect(")")?;
        }
        Ok(Expr::Call(name, arguments))
    }

    fn literal(&mut self) -> Result<Literal> {
        self.take(|token| {
            let (kind, value) = match token {
                Token::Number(number) => (Type::Int, Value::Number(*number)),
                Token::Decimal(units) => (Type::Dec, Value::Number(*units)),
                Token::Time(time) => (Type::Time, Value::Number(*time)),
                Token::Text(text) => (Type::Str, Value::Text(text.clone())),
                Token::Word("true") => (Type::Bool, Value::Number(1)),
                Token::Word("false") => (Type::Bool, Value::Number(0)),
                _ => return None,
            };
            Some(Literal { kind, value })
        })
    }
}
