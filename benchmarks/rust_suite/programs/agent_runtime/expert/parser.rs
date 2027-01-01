//! Statements and definitions.

use crate::ast::*;
use crate::expression_parser::{Parsed, Parser};
use crate::lexer::Kind;
use crate::paths::Pattern;
use crate::schema::Schema;
use crate::value::{object, Value};
use std::rc::Rc;

pub const MOST: i64 = 1_000_000;

impl Parser<'_> {
    /// One statement with the `;` at its end.
    pub fn statement(&mut self) -> Parsed<Statement> {
        let start = self.at;
        let statement = match self.name()?.as_str() {
            "model" => self.model()?,
            "tool" => self.tool()?,
            "agent" => self.agent()?,
            "plan" => self.plan()?,
            "file" => Statement::File(self.text()?, self.text()?),
            "remove" => Statement::Remove(self.text()?),
            "eval" => Statement::Eval(self.expression()?),
            "run" => self.run()?,
            "resume" => self.resume()?,
            "replay" => Statement::Replay(self.name()?),
            "tear" => Statement::Tear(self.name()?, self.whole()?),
            "alter" => Statement::Alter {
                name: self.name()?,
                record: self.whole()?,
                old: self.text()?,
                new: self.text()?,
            },
            "show" => self.show()?,
            "forget" => Statement::Forget(self.name()?),
            "totals" => Statement::Totals,
            _ => return Err(self.error_at(start)),
        };
        self.expect(";")?;
        Ok(statement)
    }

    fn show(&mut self) -> Parsed<Statement> {
        let start = self.at;
        Ok(match self.name()?.as_str() {
            "log" => {
                let name = self.name()?;
                let kind = match self.kind() {
                    Some(Kind::Name(_)) => Some(self.name()?),
                    _ => None,
                };
                Statement::ShowLog(name, kind)
            }
            "table" => Statement::ShowTable(self.name()?),
            "messages" => {
                let (name, step) = (self.name()?, self.name()?);
                let item = match self.kind() {
                    Some(Kind::Whole(_)) => self.whole()?,
                    _ => 0,
                };
                Statement::ShowMessages(name, step, item)
            }
            "state" => Statement::ShowState(self.name()?),
            "file" => Statement::ShowFile(self.text()?),
            "tool" => Statement::ShowTool(self.name()?),
            _ => return Err(self.error_at(start)),
        })
    }

    /// The word at the current token and a number after it that has to be in a range.
    fn ranged(&mut self, least: i64, ranges: &mut Vec<Range>) -> Parsed<i64> {
        let word = self.name()?;
        let value = self.whole()?;
        ranges.push(Range { word, value, least });
        Ok(value)
    }

    /// The word if it is next, then a number in a range.
    fn optional(&mut self, word: &str, least: i64, ranges: &mut Vec<Range>) -> Parsed<Option<i64>> {
        if self.next_is(word) {
            self.ranged(least, ranges).map(Some)
        } else {
            Ok(None)
        }
    }

    fn names(&mut self) -> Parsed<Vec<String>> {
        let mut names = vec![self.name()?];
        while self.symbol(",") {
            names.push(self.name()?);
        }
        Ok(names)
    }

    /// The word of a setting. It must not be in `seen`, unless it may repeat.
    fn setting(&mut self, seen: &mut Vec<String>, repeats: &[&str]) -> Parsed<String> {
        let Some(Kind::Name(word)) = self.kind() else {
            return self.error();
        };
        if !repeats.contains(&word.as_str()) {
            if seen.contains(word) {
                return self.error();
            }
            seen.push(word.clone());
        }
        Ok(word.clone())
    }

    fn model(&mut self) -> Parsed<Statement> {
        let mut model = Model {
            id: 0,
            name: self.name()?,
            latency: 100,
            rate: 2,
            chunk: 16,
            seed: 1,
            overload: 0,
            rules: Vec::new(),
            otherwise: None,
        };
        let mut ranges = Vec::new();
        self.expect("{")?;
        let mut seen = Vec::new();
        loop {
            let word = match self.kind() {
                Some(Kind::Name(word)) if word != "when" && word != "otherwise" => word,
                _ => break,
            };
            let (place, least) = match word.as_str() {
                "latency" => (&mut model.latency, 0),
                "rate" => (&mut model.rate, 0),
                "chunk" => (&mut model.chunk, 1),
                "seed" => (&mut model.seed, 0),
                "overload" => (&mut model.overload, 0),
                _ => return self.error(),
            };
            self.setting(&mut seen, &[])?;
            *place = self.ranged(least, &mut ranges)?;
            self.expect(";")?;
        }
        while self.word("when") {
            let condition = self.expression()?;
            self.expect_word("reply")?;
            model.rules.push((condition, self.expression()?));
            self.expect(";")?;
        }
        if self.word("otherwise") {
            self.expect_word("reply")?;
            model.otherwise = Some(self.expression()?);
            self.expect(";")?;
        }
        self.expect("}")?;
        Ok(Statement::Model(model, ranges))
    }

    fn tool(&mut self) -> Parsed<Statement> {
        let mut tool = Tool {
            id: 0,
            name: self.name()?,
            schema: Expr::Literal(object([("type", Value::text("object"))])),
            latency: 5,
            fail: 0,
            error: "unavailable".to_string(),
            result: Expr::Literal(Value::Null),
            shown: Value::Null,
            checked: Schema::default(),
        };
        let mut ranges = Vec::new();
        self.expect("{")?;
        let mut seen = Vec::new();
        while !self.symbol("}") {
            match self.setting(&mut seen, &[])?.as_str() {
                "latency" => tool.latency = self.ranged(0, &mut ranges)?,
                "fail" => tool.fail = self.ranged(0, &mut ranges)?,
                word @ ("about" | "schema" | "error" | "result") => {
                    self.at += 1;
                    match word {
                        "about" => drop(self.text()?),
                        "schema" => tool.schema = self.expression()?,
                        "error" => tool.error = self.name()?,
                        _ => tool.result = self.expression()?,
                    }
                }
                _ => return self.error(),
            }
            self.expect(";")?;
        }
        Ok(Statement::Tool(tool, ranges))
    }

    fn agent(&mut self) -> Parsed<Statement> {
        let mut agent = Agent {
            name: self.name()?,
            model: None,
            system: Rc::default(),
            tools: Vec::new(),
            plans: Vec::new(),
            approve: Vec::new(),
            talks_to: None,
            can_use: Vec::new(),
            rules: Vec::new(),
            memory: 2000,
            keep: 4,
            summary: 5,
            clip: 2000,
            turns: 8,
        };
        let mut ranges = Vec::new();
        self.expect("{")?;
        let mut seen = Vec::new();
        while !self.symbol("}") {
            let word = self.setting(&mut seen, &["allow", "deny"])?;
            let number = match word.as_str() {
                "memory" => Some((&mut agent.memory, 1)),
                "keep" => Some((&mut agent.keep, 1)),
                "summary" => Some((&mut agent.summary, 0)),
                "clip" => Some((&mut agent.clip, 16)),
                "turns" => Some((&mut agent.turns, 1)),
                _ => None,
            };
            if let Some((place, least)) = number {
                *place = self.ranged(least, &mut ranges)?;
                self.expect(";")?;
                continue;
            }
            let start = self.at;
            self.at += 1;
            match word.as_str() {
                "model" => agent.model = Some(self.name()?),
                "system" => agent.system = Rc::from(self.text()?),
                "tools" => agent.tools = self.names()?,
                "plans" => agent.plans = self.names()?,
                "approve" => agent.approve = self.names()?,
                "allow" | "deny" => {
                    let kind = if self.word("read") {
                        Demand::Read
                    } else if self.word("write") {
                        Demand::Write
                    } else {
                        self.expect_word("table")?;
                        Demand::Table
                    };
                    agent.rules.push(Rule {
                        allow: word == "allow",
                        kind,
                        pattern: Pattern::new(&self.text()?),
                    });
                }
                _ => return Err(self.error_at(start)),
            }
            self.expect(";")?;
        }
        Ok(Statement::Agent(agent, ranges))
    }

    fn plan(&mut self) -> Parsed<Statement> {
        let mut ranges = Vec::new();
        let name = self.name()?;
        self.expect("(")?;
        let mut parameters = Vec::new();
        if !self.symbol(")") {
            loop {
                parameters.push(self.parameter()?);
                if !self.symbol(",") {
                    break;
                }
            }
            self.expect(")")?;
        }
        self.expect_word("agent")?;
        let agent = self.name()?;
        let parallel = self.optional("parallel", 1, &mut ranges)?.unwrap_or(4);
        let mut limits = Limits::default();
        if self.word("budget") {
            loop {
                let place = if self.next_is("steps") {
                    &mut limits.steps
                } else if self.next_is("tokens") {
                    &mut limits.tokens
                } else if self.next_is("time") {
                    &mut limits.time
                } else {
                    return self.error();
                };
                if place.is_some() {
                    return self.error();
                }
                *place = Some(self.ranged(1, &mut ranges)?);
                if !self.symbol(",") {
                    break;
                }
            }
        }
        self.expect("{")?;
        let mut steps = Vec::new();
        while self.word("step") {
            steps.push(self.step(&mut ranges)?);
        }
        self.expect_word("return")?;
        let result = self.expression()?;
        self.expect(";")?;
        self.expect("}")?;
        let plan = Plan {
            name,
            parameters,
            agent,
            parallel,
            limits,
            steps,
            result,
        };
        Ok(Statement::Plan(plan, ranges))
    }

    fn parameter(&mut self) -> Parsed<Parameter> {
        let name = self.name()?;
        self.expect(":")?;
        let start = self.at;
        let kind = match self.name()?.as_str() {
            "int" => Type::Int,
            "float" => Type::Float,
            "str" => Type::Str,
            "bool" => Type::Bool,
            "list" => Type::List,
            "object" => Type::Object,
            "any" => Type::Any,
            _ => return Err(self.error_at(start)),
        };
        let default = if self.symbol("=") {
            Some(self.expression()?)
        } else {
            None
        };
        Ok(Parameter {
            name: Rc::from(name),
            kind,
            default,
            value: None,
        })
    }

    fn step(&mut self, ranges: &mut Vec<Range>) -> Parsed<Step> {
        let name = self.name()?;
        let each = if self.word("each") {
            let item = self.name()?;
            self.expect_word("in")?;
            let list = self.expression()?;
            let lanes = self.optional("lanes", 1, ranges)?.unwrap_or(MOST);
            Some(Each { item, list, lanes })
        } else {
            None
        };
        self.expect(":")?;
        let start = self.at;
        let action = match self.name()?.as_str() {
            "set" => Action::Set(self.expression()?),
            "call" => Action::Call(self.name()?, self.expression()?),
            "ask" => {
                let text = self.expression()?;
                let earlier = if self.word("continue") {
                    Some(self.name()?)
                } else {
                    None
                };
                Action::Ask(text, earlier)
            }
            "run" => Action::Run(self.name()?, self.expression()?),
            _ => return Err(self.error_at(start)),
        };
        let mut step = Step {
            name,
            each,
            action,
            order: Vec::new(),
            after: Vec::new(),
            when: None,
            error: None,
            agent: None,
            retry: 0,
            backoff: 100,
            factor: 2,
            most: 10000,
            timeout: None,
            done_by: None,
            continues: None,
            waits_for: Vec::new(),
        };
        self.options(&mut step, ranges)?;
        Ok(step)
    }

    /// The options of a step, up to and with its `;`.
    fn options(&mut self, step: &mut Step, ranges: &mut Vec<Range>) -> Parsed<()> {
        let is_set = matches!(step.action, Action::Set(_));
        let is_timed = matches!(step.action, Action::Call(..) | Action::Ask(..));
        let mut seen = Vec::new();
        while !self.symbol(";") {
            let start = self.at;
            match self.setting(&mut seen, &[])?.as_str() {
                "after" => {
                    self.at += 1;
                    step.after = self.names()?;
                    step.order.push(Reference::After);
                }
                "when" => {
                    self.at += 1;
                    step.when = Some(self.expression()?);
                    step.order.push(Reference::When);
                }
                "error" => {
                    self.at += 1;
                    step.error = Some(self.expression()?);
                    step.order.push(Reference::Error);
                }
                "agent" if !is_set => {
                    self.at += 1;
                    step.agent = Some(self.name()?);
                    step.order.push(Reference::Agent);
                }
                "timeout" if is_timed => step.timeout = Some(self.ranged(1, ranges)?),
                "retry" if !is_set => {
                    step.retry = self.ranged(0, ranges)?;
                    step.backoff = self.optional("backoff", 0, ranges)?.unwrap_or(100);
                    step.factor = self.optional("factor", 1, ranges)?.unwrap_or(2);
                    step.most = self.optional("max", 0, ranges)?.unwrap_or(10000);
                }
                _ => return Err(self.error_at(start)),
            }
        }
        Ok(())
    }

    fn run(&mut self) -> Parsed<Statement> {
        let mut ranges = Vec::new();
        let plan = self.name()?;
        let args = self.expression()?;
        self.expect_word("as")?;
        let name = self.name()?;
        let seed = self.optional("seed", 0, &mut ranges)?.unwrap_or(1);
        let stop = self.optional("stop", 1, &mut ranges)?;
        let mut answers = Vec::new();
        while self.word("answer") {
            let yes = self.yes_or_no()?;
            self.expect_word("to")?;
            let tool = self.name()?;
            let after = self.optional("after", 0, &mut ranges)?.unwrap_or(0);
            answers.push(Answer { tool, yes, after });
        }
        Ok(Statement::Run {
            plan,
            args,
            name,
            seed,
            stop,
            answers,
            ranges,
        })
    }

    fn resume(&mut self) -> Parsed<Statement> {
        let mut ranges = Vec::new();
        let name = self.name()?;
        let stop = self.optional("stop", 1, &mut ranges)?;
        let mut answers = Vec::new();
        while let Some(id) = self.optional("answer", 0, &mut ranges)? {
            answers.push((id, self.yes_or_no()?));
        }
        Ok(Statement::Resume {
            name,
            stop,
            answers,
            ranges,
        })
    }

    fn yes_or_no(&mut self) -> Parsed<bool> {
        if self.word("yes") {
            return Ok(true);
        }
        self.expect_word("no")?;
        Ok(false)
    }
}
