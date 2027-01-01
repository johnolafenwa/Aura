//! Checks definitions and gives the names in expressions their places.

use crate::ast::*;
use crate::evaluate::{evaluate, Parsed, Scope};
use crate::functions::Function;
use crate::parser::MOST;
use crate::schema::Schema;
use crate::toolbox::{BuiltIn, ToolKind};
use crate::value::Value;
use std::rc::Rc;

/// The message of a statement that failed.
pub type Checked<T> = Result<T, String>;

/// The names of a scope in the order of their places. Of equal names the last one counts.
type Names<'a> = [&'a str];

/// Checks the names in an expression and notes the places of those it uses.
fn bind(expr: &mut Expr, names: &Names, used: &mut Vec<usize>) -> Checked<()> {
    match expr {
        Expr::Literal(_) => {}
        Expr::Name(name, place) => {
            *place = names
                .iter()
                .rposition(|known| known == name)
                .ok_or_else(|| format!("unknown name {name}"))?;
            used.push(*place);
        }
        Expr::Call(name, function, args) => {
            let (found, count) =
                Function::find(name).ok_or_else(|| format!("unknown function {name}"))?;
            if args.len() != count {
                return Err(format!("arguments of {name}"));
            }
            *function = Some(found);
            for arg in args {
                bind(arg, names, used)?;
            }
        }
        Expr::Not(inner) | Expr::Negate(inner) | Expr::Field(inner, _) => {
            bind(inner, names, used)?;
        }
        Expr::And(left, right)
        | Expr::Or(left, right)
        | Expr::Compare(_, left, right)
        | Expr::Arithmetic(_, left, right)
        | Expr::Index(left, right) => {
            bind(left, names, used)?;
            bind(right, names, used)?;
        }
        Expr::Template(parts) | Expr::List(parts) => {
            for part in parts {
                bind(part, names, used)?;
            }
        }
        Expr::Object(entries) => {
            for (_, value) in entries {
                bind(value, names, used)?;
            }
        }
    }
    Ok(())
}

/// The value of an expression without names in scope.
pub fn constant(expr: &mut Expr) -> Checked<Value> {
    bind(expr, &[], &mut Vec::new())?;
    let scope = Scope {
        shared: &[],
        locals: &[],
        parsed: &Parsed::default(),
    };
    evaluate(expr, scope).map_err(|error| format!("expression {}", error.word()))
}

pub fn check_ranges(ranges: &[Range]) -> Checked<()> {
    for range in ranges {
        if range.value < range.least || range.value > MOST {
            return Err(format!("range {}", range.word));
        }
    }
    Ok(())
}

impl Definitions {
    fn find_tool(&self, name: &str) -> Option<ToolKind> {
        match BuiltIn::find(name) {
            Some(tool) => Some(ToolKind::BuiltIn(tool)),
            None => self.tools.get(name).cloned().map(ToolKind::Scripted),
        }
    }

    fn has_tool(&self, name: &str) -> bool {
        self.find_tool(name).is_some()
    }

    pub fn add_model(&mut self, mut model: Model, ranges: &[Range]) -> Checked<()> {
        if self.models.contains_key(&model.name) {
            return Err(format!("duplicate {}", model.name));
        }
        check_ranges(ranges)?;
        let names = ["last", "prompt", "turn", "calls"];
        let mut used = Vec::new();
        for (condition, reply) in &mut model.rules {
            bind(condition, &names, &mut used)?;
            bind(reply, &names, &mut used)?;
        }
        if let Some(reply) = &mut model.otherwise {
            bind(reply, &names, &mut used)?;
        }
        model.id = self.models.len();
        self.models.insert(model.name.clone(), Rc::new(model));
        Ok(())
    }

    pub fn add_tool(&mut self, mut tool: Tool, ranges: &[Range]) -> Checked<()> {
        if self.has_tool(&tool.name) {
            return Err(format!("duplicate {}", tool.name));
        }
        check_ranges(ranges)?;
        tool.shown = constant(&mut tool.schema)?;
        tool.checked = Schema::read(&tool.shown).map_err(|path| format!("schema {path}"))?;
        bind(&mut tool.result, &["args", "calls"], &mut Vec::new())?;
        tool.id = self.tools.len();
        self.tools.insert(tool.name.clone(), Rc::new(tool));
        Ok(())
    }

    pub fn add_agent(&mut self, mut agent: Agent, ranges: &[Range]) -> Checked<()> {
        if self.agents.contains_key(&agent.name) {
            return Err(format!("duplicate {}", agent.name));
        }
        check_ranges(ranges)?;
        let model = agent.model.as_ref().ok_or("missing model")?;
        if !self.models.contains_key(model) {
            return Err(format!("unknown model {model}"));
        }
        agent.talks_to = self.models.get(model).cloned();
        for name in &agent.tools {
            let kind = self.find_tool(name);
            agent.can_use.push(Usable {
                name: Rc::from(name.as_str()),
                kind: kind.ok_or_else(|| format!("unknown tool {name}"))?,
                needs_approval: agent.approve.contains(name),
            });
        }
        for plan in &agent.plans {
            if !self.plans.contains_key(plan) {
                return Err(format!("unknown plan {plan}"));
            }
        }
        for tool in &agent.approve {
            if !agent.tools.contains(tool) {
                return Err(format!("unknown tool {tool}"));
            }
        }
        self.agents.insert(agent.name.clone(), Rc::new(agent));
        Ok(())
    }

    pub fn add_plan(&mut self, mut plan: Plan, ranges: &[Range]) -> Checked<()> {
        if self.plans.contains_key(&plan.name) {
            return Err(format!("duplicate {}", plan.name));
        }
        check_ranges(ranges)?;
        if !self.agents.contains_key(&plan.agent) {
            return Err(format!("unknown agent {}", plan.agent));
        }
        check_parameters(&mut plan.parameters)?;
        let mut names: Vec<String> = plan.parameters.iter().map(|p| p.name.to_string()).collect();
        for step in &plan.steps {
            if names.contains(&step.name) {
                return Err(format!("duplicate {}", step.name));
            }
            names.push(step.name.clone());
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let kinds: Vec<StepKind> = plan.steps.iter().map(StepKind::of).collect();
        let count = plan.parameters.len();
        for (index, step) in plan.steps.iter_mut().enumerate() {
            let mut used = Vec::new();
            self.check_step(step, index, &plan.name, &kinds, &names, &mut used)?;
            // Items, `index` and `error` have places after those of the steps.
            step.waits_for.extend(
                used.iter()
                    .filter(|place| (count..names.len()).contains(place))
                    .map(|place| place - count),
            );
            step.waits_for.sort_unstable();
            step.waits_for.dedup();
            let agent = step.agent.as_ref().unwrap_or(&plan.agent);
            step.done_by = self.agents.get(agent).cloned();
        }
        bind(&mut plan.result, &names, &mut Vec::new())?;
        if has_cycle(&plan.steps) {
            return Err("cycle".to_string());
        }
        self.plans.insert(plan.name.clone(), Rc::new(plan));
        Ok(())
    }

    fn check_step(
        &self,
        step: &mut Step,
        index: usize,
        plan: &str,
        kinds: &[StepKind],
        names: &Names,
        used: &mut Vec<usize>,
    ) -> Checked<()> {
        let mut inside = names.to_vec();
        let mut item = String::new();
        if let Some(each) = &mut step.each {
            if names.contains(&each.item.as_str()) {
                return Err(format!("duplicate {}", each.item));
            }
            bind(&mut each.list, names, used)?;
            item.clone_from(&each.item);
            inside.push(&item);
            inside.push("index");
        }
        let find = |name: &str| kinds.iter().position(|kind| kind.name == name);
        match &mut step.action {
            Action::Set(value) => bind(value, &inside, used)?,
            Action::Call(tool, args) => {
                if !self.has_tool(tool) {
                    return Err(format!("unknown tool {tool}"));
                }
                bind(args, &inside, used)?;
            }
            Action::Run(name, args) => {
                if name != plan && !self.plans.contains_key(name) {
                    return Err(format!("unknown plan {name}"));
                }
                bind(args, &inside, used)?;
            }
            Action::Ask(text, continues) => {
                if let Some(name) = continues {
                    let earlier = find(name)
                        .filter(|&earlier| earlier != index && kinds[earlier].is_single_ask)
                        .ok_or_else(|| format!("unknown step {name}"))?;
                    step.continues = Some(earlier);
                    step.waits_for.push(earlier);
                }
                bind(text, &inside, used)?;
            }
        }
        for option in &step.order {
            match option {
                Reference::After => {
                    for name in &step.after {
                        let earlier = find(name).ok_or_else(|| format!("unknown step {name}"))?;
                        step.waits_for.push(earlier);
                    }
                }
                Reference::When => {
                    if let Some(when) = &mut step.when {
                        bind(when, names, used)?;
                    }
                }
                Reference::Error => {
                    // `error` always has the same place, also without an item and `index`.
                    let mut inside = inside.clone();
                    inside.resize(names.len() + 2, "");
                    inside.push("error");
                    if let Some(error) = &mut step.error {
                        bind(error, &inside, used)?;
                    }
                }
                Reference::Agent => {
                    if let Some(agent) = &step.agent {
                        if !self.agents.contains_key(agent) {
                            return Err(format!("unknown agent {agent}"));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// What other steps need to know of a step.
struct StepKind {
    name: String,
    is_single_ask: bool,
}

impl StepKind {
    fn of(step: &Step) -> StepKind {
        StepKind {
            name: step.name.clone(),
            is_single_ask: matches!(step.action, Action::Ask(..)) && step.each.is_none(),
        }
    }
}

fn check_parameters(parameters: &mut [Parameter]) -> Checked<()> {
    for index in 0..parameters.len() {
        let (earlier, rest) = parameters.split_at_mut(index);
        let parameter = &mut rest[0];
        if earlier.iter().any(|p| p.name == parameter.name) {
            return Err(format!("duplicate {}", parameter.name));
        }
        if let Some(default) = &mut parameter.default {
            let value = constant(default)?;
            if !parameter.kind.fits(&value) {
                return Err(format!("type {}", parameter.name));
            }
            parameter.value = Some(value);
        }
    }
    Ok(())
}

/// Whether steps wait for each other: then taking away those that wait for none left some over.
fn has_cycle(steps: &[Step]) -> bool {
    let mut settled = vec![false; steps.len()];
    loop {
        let mut moved = false;
        for (index, step) in steps.iter().enumerate() {
            if !settled[index] && step.waits_for.iter().all(|&other| settled[other]) {
                settled[index] = true;
                moved = true;
            }
        }
        if !moved {
            return settled.contains(&false);
        }
    }
}
