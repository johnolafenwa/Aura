//! Runs scripts of commands.

use crate::check::compile;
use crate::gradient::differentiate;
use crate::graph::{Graph, NodeId};
use crate::lexer::tokenize;
use crate::lower::lower;
use crate::machine::{Machine, OutsideTable};
use crate::numbers::{self, fixed, LIMIT};
use crate::passes::{optimize, Pass};
use crate::text::Text;
use crate::typed::Program;

/// The graph of a session and what was done to it.
struct Work {
    graph: Graph,
    machine: Machine,
    optimized: bool,
    differentiated: bool,
}

#[derive(Default)]
pub struct Session {
    source: Option<String>,
    program: Option<Program>,
    work: Option<Work>,
}

/// The output of a command, or the line that says why it cannot be done.
type Reply = Result<String, String>;

enum Command<'a> {
    Tokens(usize),
    Tree(&'a str),
    Types(&'a str),
    Lower(&'a str),
    Differentiate(&'a [&'a str]),
    Pass(Pass),
    Optimize,
    Graph,
    Plan,
    Set(&'a str, Vec<f32>),
    Fill {
        input: &'a str,
        seed: i64,
        low: f64,
        high: f64,
    },
    Show(&'a str),
    Run,
    Train(usize, f32),
    Check(&'a str),
}

/// A number of digits only, from `low` to `high`.
fn whole(text: &str, low: i64, high: i64) -> Option<i64> {
    numbers::read_whole(text).filter(|n| (low..=high).contains(n))
}

impl<'a> Command<'a> {
    const NAMES: [&'static str; 15] = [
        "tokens",
        "tree",
        "types",
        "lower",
        "differentiate",
        "pass",
        "optimize",
        "graph",
        "plan",
        "set",
        "fill",
        "show",
        "run",
        "train",
        "check",
    ];

    /// Reads the words of a known command, or nothing if they do not fit.
    fn read(name: &str, words: &'a [&'a str]) -> Option<Command<'a>> {
        Some(match (name, words) {
            ("tokens", [line]) => Command::Tokens(whole(line, 0, LIMIT)? as usize),
            ("tree", [function]) => Command::Tree(function),
            ("types", [function]) => Command::Types(function),
            ("lower", [function]) => Command::Lower(function),
            ("differentiate", inputs) => {
                let repeated = (1..inputs.len()).any(|i| inputs[..i].contains(&inputs[i]));
                if repeated {
                    return None;
                }
                Command::Differentiate(inputs)
            }
            ("pass", [pass]) => Command::Pass(Pass::find(pass)?),
            ("optimize", []) => Command::Optimize,
            ("graph", []) => Command::Graph,
            ("plan", []) => Command::Plan,
            ("set", [input, values @ ..]) => {
                let values = values.iter().map(|word| Some(numbers::read(word)? as f32));
                Command::Set(input, values.collect::<Option<_>>()?)
            }
            ("fill", [input, seed, low, high]) => Command::Fill {
                input,
                seed: whole(seed, 1, 2_147_483_646)?,
                low: numbers::read(low)?,
                high: numbers::read(high)?,
            },
            ("show", [input]) => Command::Show(input),
            ("run", []) => Command::Run,
            ("train", [steps, rate]) => {
                let steps = whole(steps, 1, 1_000_000)? as usize;
                Command::Train(steps, numbers::read(rate)? as f32)
            }
            ("check", [input]) => Command::Check(input),
            _ => return None,
        })
    }
}

/// Writes the shape of a tensor after its label, and then a line for each row.
fn write_tensor(text: &mut Text, shape: &[u32], values: &[f32]) {
    text.word(" ");
    text.brackets(shape);
    text.word("\n");
    for row in values.chunks_exact(shape.last().map_or(1, |&width| width as usize)) {
        text.word(" ");
        for &x in row {
            text.word(" ");
            text.word(&fixed(x.into(), 4));
        }
        text.word("\n");
    }
}

impl Session {
    pub fn run_script(&mut self, script: &str) -> String {
        let blank = [' ', '\t', '\r'];
        let mut output = String::new();
        let mut lines = script.split_terminator('\n');
        while let Some(line) = lines.next() {
            let line = line.trim_matches(blank);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            output += &format!("> {line}\n");
            if line == "program" {
                let mut source = String::new();
                for line in lines.by_ref() {
                    if line.trim_matches(blank) == "end" {
                        break;
                    }
                    source += line;
                    source.push('\n');
                }
                output += &self.load(source);
                continue;
            }
            let words: Vec<&str> = line.split(' ').filter(|word| !word.is_empty()).collect();
            match self.command(&words) {
                Ok(text) => output += &text,
                Err(reason) => output += &reason,
            }
        }
        output
    }

    fn load(&mut self, source: String) -> String {
        self.program = None;
        self.work = None;
        let reply = match compile(&source) {
            Ok(program) => {
                let reply = format!(
                    "ok dims={} constants={} functions={}\n",
                    program.dims.len(),
                    program.constants,
                    program.functions.len()
                );
                self.program = Some(program);
                reply
            }
            Err(fault) => fault.render(&source),
        };
        self.source = Some(source);
        reply
    }

    fn command(&mut self, words: &[&str]) -> Reply {
        let refuse = |reason: &str| Err(format!("error: {reason}\n"));
        let (name, words) = words.split_first().expect("the line is not empty");
        if !Command::NAMES.contains(name) {
            return refuse("unknown command");
        }
        let Some(command) = Command::read(name, words) else {
            return refuse("bad arguments");
        };
        match command {
            Command::Tokens(line) => self.tokens(line),
            Command::Tree(name) => {
                let (program, function) = self.function(name)?;
                Ok(program.functions[function].tree.to_string())
            }
            Command::Types(name) => {
                let (program, function) = self.function(name)?;
                Ok(program.types(&program.functions[function]))
            }
            Command::Lower(name) => self.lower(name),
            command => match &mut self.work {
                Some(work) => work.command(command),
                None => refuse("no graph"),
            },
        }
    }

    fn tokens(&self, line: usize) -> Reply {
        let source = self.source.as_ref().ok_or("error: no program\n")?;
        let mut text = String::new();
        for token in tokenize(source).unwrap_or_default() {
            if token.at.line == line {
                let (column, kind) = (token.at.column, token.kind.label());
                text += &format!("{line}:{column} {kind} {}\n", token.text);
            }
        }
        Ok(text)
    }

    fn function(&self, name: &str) -> Result<(&Program, usize), String> {
        let program = self.program.as_ref().ok_or("error: no program\n")?;
        let function = program.function(name);
        let function = function.ok_or_else(|| format!("error: unknown function `{name}`\n"))?;
        Ok((program, function))
    }

    fn lower(&mut self, name: &str) -> Reply {
        let (program, function) = self.function(name)?;
        let lowered = lower(program, function);
        self.work = None;
        let graph = lowered.map_err(|fault| {
            let source = self.source.as_deref().unwrap_or_default();
            fault.render(source)
        })?;
        let reply = format!("lowered {name} nodes={}\n", graph.nodes.len());
        self.work = Some(Work {
            machine: Machine::new(&graph),
            graph,
            optimized: false,
            differentiated: false,
        });
        Ok(reply)
    }
}

impl Work {
    fn command(&mut self, command: Command) -> Reply {
        match command {
            Command::Differentiate(names) => self.differentiate(names),
            Command::Pass(pass) => {
                let changed = pass.run(&mut self.graph);
                self.replaced();
                let nodes = self.graph.nodes.len();
                Ok(format!(
                    "pass {} changed={changed} nodes={nodes}\n",
                    pass.name()
                ))
            }
            Command::Optimize => {
                let report = optimize(&mut self.graph);
                self.replaced();
                Ok(report)
            }
            Command::Graph => {
                let mut text = Text::default();
                self.graph.write(&mut text);
                Ok(text.into_string())
            }
            Command::Plan => {
                let mut text = Text::default();
                self.machine.plan.write(&mut text);
                Ok(text.into_string())
            }
            Command::Set(name, values) => {
                let input = self.input(name)?;
                let tensor = self.machine.input_mut(input);
                if tensor.len() != values.len() {
                    let ending = if tensor.len() == 1 { "" } else { "s" };
                    return Err(format!(
                        "error: `{name}` needs {} value{ending}, not {}\n",
                        tensor.len(),
                        values.len()
                    ));
                }
                tensor.copy_from_slice(&values);
                Ok(String::new())
            }
            Command::Fill {
                input,
                seed,
                low,
                high,
            } => {
                let input = self.input(input)?;
                numbers::fill(self.machine.input_mut(input), seed, low, high);
                Ok(String::new())
            }
            Command::Show(name) => {
                let input = self.input(name)?;
                let mut text = Text::default();
                text.word(name);
                write_tensor(
                    &mut text,
                    self.graph.shape(input),
                    self.machine.tensor(input),
                );
                Ok(text.into_string())
            }
            Command::Run => {
                self.run(|machine, _| machine.run())?;
                let mut text = Text::default();
                for output in &self.graph.outputs {
                    self.graph.write_label(output, &mut text);
                    let shape = self.graph.shape(output.node);
                    write_tensor(&mut text, shape, self.machine.tensor(output.node));
                }
                Ok(text.into_string())
            }
            Command::Train(steps, rate) => self.train(steps, rate),
            Command::Check(name) => {
                let input = self.input(name)?;
                let pairs = &self.machine.gradients;
                let Some(&(_, gradient)) = pairs.iter().find(|pair| pair.0 == input) else {
                    return Err("error: the graph is not differentiated\n".to_string());
                };
                let elements = self.graph.size(input);
                let bad =
                    self.run(|machine, graph| machine.check_gradient(graph, input, gradient))?;
                Ok(format!("check {name} elements={elements} bad={bad}\n"))
            }
            Command::Tokens(_) | Command::Tree(_) | Command::Types(_) | Command::Lower(_) => {
                unreachable!("they need no graph")
            }
        }
    }

    fn input(&self, name: &str) -> Result<NodeId, String> {
        let input = self.graph.parameters.iter().position(|p| p == name);
        input
            .map(|id| id as NodeId)
            .ok_or_else(|| format!("error: unknown input `{name}`\n"))
    }

    /// Prepares the graph after a pass changed it.
    fn replaced(&mut self) {
        self.machine = self.machine.with_graph(&self.graph);
        self.optimized = true;
    }

    fn run<T>(
        &mut self,
        action: impl FnOnce(&mut Machine, &Graph) -> Result<T, OutsideTable>,
    ) -> Result<T, String> {
        action(&mut self.machine, &self.graph).map_err(|fault| format!("error: {fault}\n"))
    }

    fn differentiate(&mut self, names: &[&str]) -> Reply {
        let refuse = |reason: &str| Err(format!("error: {reason}\n"));
        if self.optimized {
            return refuse("the graph is already optimized");
        }
        if self.differentiated {
            return refuse("the graph is already differentiated");
        }
        let graph = &mut self.graph;
        if !graph.shape(graph.outputs[0].node).is_empty() {
            return refuse("the value must have type []");
        }
        let mut targets = names
            .iter()
            .map(|name| self.input(name))
            .collect::<Result<Vec<NodeId>, String>>()?;
        if targets.is_empty() {
            targets = (0..self.graph.parameters.len() as NodeId).collect();
        }
        differentiate(&mut self.graph, &targets);
        let reply = format!("differentiated nodes={}\n", self.graph.nodes.len());
        self.machine = self.machine.with_graph(&self.graph);
        self.differentiated = true;
        Ok(reply)
    }

    fn train(&mut self, steps: usize, rate: f32) -> Reply {
        if !self.differentiated {
            return Err("error: the graph is not differentiated\n".to_string());
        }
        let mut text = String::new();
        for step in 1..=steps {
            let loss = self.run(|machine, _| machine.train_step(rate))?;
            if step == 1 || step % 10 == 0 || step == steps {
                text += &format!("step {step} loss={}\n", fixed(loss.into(), 4));
            }
        }
        Ok(text)
    }
}
