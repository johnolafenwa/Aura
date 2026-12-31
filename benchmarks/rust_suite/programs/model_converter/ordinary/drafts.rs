//! The tensors of a new model while the rules work on them.

use crate::config::Config;
use crate::error::{self, Result};
use crate::kinds::Kind;
use crate::layout::Layout;
use crate::model::Model;
use crate::patterns::{short_number, Captures, Pattern, Template};
use crate::rules::{Action, Amount, Rule, RuleFile};
use std::collections::{HashMap, HashSet};

const MOST_HEADS: u64 = 1_000_000;

/// A tensor that will be written.
#[derive(Debug, Clone)]
pub struct Draft {
    pub name: String,
    pub shape: Vec<u64>,
    /// The type of its numbers now.
    pub kind: Kind,
    /// The type that a rule asked for.
    pub asked: Option<Kind>,
    /// How it was made, for the report.
    pub origin: String,
    /// Where its numbers are. Without a layout it is the data of `source` as it is.
    pub layout: Option<Layout>,
    /// The place in the opened model of its first source.
    pub source: usize,
}

impl Draft {
    /// The layout, for a rule that changes it. Blocks count as float32 from here on.
    fn rearrange(&mut self) -> &mut Layout {
        if self.kind.is_block() {
            self.kind = Kind::F32;
        }
        self.layout
            .get_or_insert_with(|| Layout::whole(self.source, &self.shape))
    }

    fn slice(&mut self, axis: usize, start: u64, end: u64) {
        self.rearrange().slice(axis, start, end);
        self.shape[axis] = end - start;
        self.origin = format!("slice({}, {axis}, {start}:{end})", self.origin);
    }

    /// The type of a tensor that is made of this one and another one.
    fn merge_kind(&mut self, other: &Draft) {
        if self.kind != other.kind {
            self.kind = Kind::F32;
        }
    }
}

/// Every tensor of a model as it is.
pub fn drafts_of(model: &Model) -> Vec<Draft> {
    let tensors = model.tensors.iter().enumerate();
    tensors
        .map(|(source, tensor)| Draft {
            name: tensor.name.clone(),
            shape: tensor.shape.clone(),
            kind: tensor.kind,
            asked: None,
            origin: tensor.name.clone(),
            layout: None,
            source,
        })
        .collect()
}

/// Applies the rules one after the other.
pub fn apply_rules(
    file: &RuleFile,
    mut drafts: Vec<Draft>,
    config: Option<&Config>,
) -> Result<Vec<Draft>> {
    for rule in &file.rules {
        let step = Step {
            file: &file.name,
            rule,
            config,
        };
        drafts = step.apply(drafts)?;
    }
    Ok(drafts)
}

/// One rule at work.
struct Step<'a> {
    file: &'a str,
    rule: &'a Rule,
    config: Option<&'a Config>,
}

/// What a rule makes: the new tensors, and whether the pattern matched any.
type Outcome = Result<(Vec<Draft>, bool)>;

impl Step<'_> {
    fn error(&self, reason: impl std::fmt::Display) -> error::Error {
        error::rule(format!("{} line {}: {reason}", self.file, self.rule.line))
    }

    fn amount(&self, amount: &Amount) -> Result<u64> {
        match amount {
            Amount::Number(number) => Ok(*number),
            Amount::Config(key) => self
                .config
                .and_then(|config| config.count(key))
                .ok_or_else(|| error::config(key)),
        }
    }

    /// Fills a template for a tensor.
    fn name(
        &self,
        template: &Template,
        pattern: &Pattern,
        captures: &Captures,
        tensor: &str,
    ) -> Result<String> {
        template
            .fill(|name| pattern.text_of(captures, name))
            .ok_or_else(|| self.error(format!("bad name for {tensor}")))
    }

    fn check_axis(&self, axis: usize, draft: &Draft) -> Result<()> {
        if axis < draft.shape.len() {
            Ok(())
        } else {
            Err(self.error(format!("no axis {axis} in {}", draft.name)))
        }
    }

    fn apply(&self, drafts: Vec<Draft>) -> Result<Vec<Draft>> {
        let (drafts, matched) = match &self.rule.action {
            Action::Set { .. } | Action::Unset(_) => return Ok(drafts),
            Action::Rename { pattern, to } => self.each(drafts, pattern, |mut draft, captures| {
                draft.name = self.name(to, pattern, captures, &draft.name)?;
                Ok(vec![draft])
            }),
            Action::Drop(pattern) => self.each(drafts, pattern, |_, _| Ok(Vec::new())),
            Action::Keep(patterns) => {
                let kept: Vec<Draft> = drafts
                    .into_iter()
                    .filter(|draft| patterns.iter().any(|p| p.is_match(&draft.name)))
                    .collect();
                let matched = !kept.is_empty();
                Ok((kept, matched))
            }
            Action::Transpose { pattern, order } => self.each(drafts, pattern, |draft, _| {
                self.transpose(draft, order.as_deref()).map(|d| vec![d])
            }),
            Action::Slice {
                pattern,
                axis,
                start,
                end,
            } => self.each(drafts, pattern, |mut draft, _| {
                let (start, end) = (self.amount(start)?, self.amount(end)?);
                self.check_axis(*axis, &draft)?;
                if start > end || end > draft.shape[*axis] {
                    return Err(self.error(format!("bad range for {}", draft.name)));
                }
                draft.slice(*axis, start, end);
                Ok(vec![draft])
            }),
            Action::Split {
                pattern,
                axis,
                parts,
            } => self.each(drafts, pattern, |draft, captures| {
                self.split(&draft, pattern, captures, *axis, parts)
            }),
            Action::Join {
                pattern,
                others,
                axis,
                into,
            } => self.join(drafts, pattern, others, *axis, into),
            Action::Stack { pattern, by, into } => self.stack(drafts, pattern, by, into),
            Action::Unstack { pattern, into } => self.each(drafts, pattern, |draft, captures| {
                self.unstack(&draft, pattern, captures, into)
            }),
            Action::Rotary {
                pattern,
                heads,
                undo,
            } => self.each(drafts, pattern, |draft, _| {
                self.rotate(draft, heads, *undo).map(|d| vec![d])
            }),
            Action::Type { pattern, kind } => self.each(drafts, pattern, |mut draft, _| {
                draft.asked = Some(*kind);
                Ok(vec![draft])
            }),
        }?;
        if !matched && !self.rule.maybe {
            return Err(self.error("matches nothing"));
        }
        let mut names = HashSet::new();
        for draft in &drafts {
            if !names.insert(draft.name.as_str()) {
                return Err(self.error(format!("repeated tensor {}", draft.name)));
            }
        }
        Ok(drafts)
    }

    /// Puts what `change` makes of each tensor that matches in its place.
    fn each(
        &self,
        drafts: Vec<Draft>,
        pattern: &Pattern,
        change: impl Fn(Draft, &Captures) -> Result<Vec<Draft>>,
    ) -> Outcome {
        let mut changed = Vec::with_capacity(drafts.len());
        let mut matched = false;
        for draft in drafts {
            let name = draft.name.clone();
            match pattern.captures(&name) {
                Some(captures) => {
                    matched = true;
                    changed.extend(change(draft, &captures)?);
                }
                None => changed.push(draft),
            }
        }
        Ok((changed, matched))
    }

    fn transpose(&self, mut draft: Draft, order: Option<&[usize]>) -> Result<Draft> {
        let axes = draft.shape.len();
        let turned: Vec<usize>;
        let order = match order {
            Some(order) => order,
            None => {
                turned = (0..axes).rev().collect();
                &turned
            }
        };
        if order.len() != axes {
            return Err(self.error(format!("bad order for {}", draft.name)));
        }
        draft.rearrange().transpose(order);
        draft.shape = order.iter().map(|&axis| draft.shape[axis]).collect();
        draft.origin = format!("transpose({})", draft.origin);
        Ok(draft)
    }

    fn split(
        &self,
        draft: &Draft,
        pattern: &Pattern,
        captures: &Captures,
        axis: usize,
        parts: &[(Template, Option<Amount>)],
    ) -> Result<Vec<Draft>> {
        self.check_axis(axis, draft)?;
        let cannot = || self.error(format!("{} cannot be split", draft.name));
        let size = draft.shape[axis];
        let mut made = Vec::with_capacity(parts.len());
        let mut start = 0;
        for (name, amount) in parts {
            let length = match amount {
                Some(amount) => self.amount(amount)?,
                None => size / parts.len() as u64,
            };
            if length > size - start {
                return Err(cannot());
            }
            let mut part = draft.clone();
            part.name = self.name(name, pattern, captures, &draft.name)?;
            part.slice(axis, start, start + length);
            made.push(part);
            start += length;
        }
        if start != size {
            return Err(cannot());
        }
        Ok(made)
    }

    fn unstack(
        &self,
        draft: &Draft,
        pattern: &Pattern,
        captures: &Captures,
        into: &Template,
    ) -> Result<Vec<Draft>> {
        self.check_axis(0, draft)?;
        let mut whole = draft.clone();
        whole.rearrange();
        let layout = whole.layout.take().expect("rearrange made it");
        (0..draft.shape[0])
            .map(|position| {
                let index = position.to_string();
                let text_of = |name: &str| match name {
                    "index" => Some(index.as_str()),
                    name => pattern.text_of(captures, name),
                };
                let name = into
                    .fill(text_of)
                    .ok_or_else(|| self.error(format!("bad name for {}", draft.name)))?;
                Ok(Draft {
                    name,
                    shape: draft.shape[1..].to_vec(),
                    origin: format!("pick({}, {position})", draft.origin),
                    layout: Some(layout.pick(position)),
                    ..whole
                })
            })
            .collect()
    }

    fn rotate(&self, mut draft: Draft, heads: &Amount, undo: bool) -> Result<Draft> {
        let heads = self.amount(heads)?;
        self.check_axis(0, &draft)?;
        let size = draft.shape[0];
        if !(1..=MOST_HEADS).contains(&heads) || !size.is_multiple_of(2 * heads) {
            return Err(self.error(format!("{} cannot be rotated", draft.name)));
        }
        if size > 0 {
            draft.rearrange().rotate(size, heads, undo);
        } else {
            draft.rearrange();
        }
        let verb = if undo { "unrotary" } else { "rotary" };
        draft.origin = format!("{verb}({}, {heads})", draft.origin);
        Ok(draft)
    }

    fn join(
        &self,
        drafts: Vec<Draft>,
        pattern: &Pattern,
        others: &[Template],
        axis: usize,
        into: &Template,
    ) -> Outcome {
        let places: HashMap<&str, usize> = drafts
            .iter()
            .enumerate()
            .map(|(place, draft)| (draft.name.as_str(), place))
            .collect();
        let mut taken = vec![false; drafts.len()];
        let mut joined: Vec<Option<Draft>> = vec![None; drafts.len()];
        let mut matched = false;
        for (place, first) in drafts.iter().enumerate() {
            if taken[place] {
                continue;
            }
            let Some(captures) = pattern.captures(&first.name) else {
                continue;
            };
            matched = true;
            taken[place] = true;
            let fill = |template| self.name(template, pattern, &captures, &first.name);
            let names = others.iter().map(fill).collect::<Result<Vec<String>>>()?;
            let target = fill(into)?;
            let mut group = Vec::with_capacity(names.len());
            for name in &names {
                let free = places.get(name.as_str()).filter(|&&place| !taken[place]);
                let &other = free.ok_or_else(|| self.error(format!("no tensor {name}")))?;
                taken[other] = true;
                group.push(&drafts[other]);
            }
            joined[place] = Some(self.join_group(first, &group, axis, target)?);
        }
        let kept = drafts.into_iter().zip(taken).zip(joined);
        let drafts = kept
            .filter_map(|((draft, taken), joined)| if taken { joined } else { Some(draft) })
            .collect();
        Ok((drafts, matched))
    }

    fn join_group(
        &self,
        first: &Draft,
        others: &[&Draft],
        axis: usize,
        name: String,
    ) -> Result<Draft> {
        self.check_axis(axis, first)?;
        let mut joined = first.clone();
        joined.name = name;
        joined.rearrange();
        let mut origins = vec![first.origin.as_str()];
        for &other in others {
            let same = other.shape.len() == first.shape.len()
                && (0..first.shape.len()).all(|i| i == axis || other.shape[i] == first.shape[i]);
            if !same {
                let reason = format!("{} does not fit {}", other.name, first.name);
                return Err(self.error(reason));
            }
            let mut other_draft = other.clone();
            let layout = other_draft.rearrange();
            let size = joined.shape[axis];
            joined.rearrange().append(axis, size, layout);
            joined.shape[axis] += other.shape[axis];
            joined.merge_kind(&other_draft);
            origins.push(&other.origin);
        }
        joined.origin = format!("join({axis}, {})", origins.join(", "));
        Ok(joined)
    }

    fn stack(&self, drafts: Vec<Draft>, pattern: &Pattern, by: &str, into: &Template) -> Outcome {
        struct Group {
            name: String,
            /// The numbers and the places of the tensors.
            members: Vec<(i64, usize)>,
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut taken = vec![false; drafts.len()];
        for (place, draft) in drafts.iter().enumerate() {
            let Some(captures) = pattern.captures(&draft.name) else {
                continue;
            };
            let name = self.name(into, pattern, &captures, &draft.name)?;
            let number = pattern.text_of(&captures, by).and_then(short_number);
            let group = *places.entry(name.clone()).or_insert_with(|| {
                groups.push(Group {
                    name,
                    members: Vec::new(),
                });
                groups.len() - 1
            });
            groups[group].members.push((number.unwrap_or(-1), place));
            taken[place] = true;
        }
        let matched = !groups.is_empty();
        let mut stacked: Vec<Option<Draft>> = vec![None; drafts.len()];
        for mut group in groups {
            let place = group.members[0].1;
            group.members.sort_by_key(|&(number, _)| number);
            stacked[place] = Some(self.stack_group(&drafts, group.name, &group.members)?);
        }
        let kept = drafts.into_iter().zip(taken).zip(stacked);
        let drafts = kept
            .filter_map(|((draft, taken), stacked)| if taken { stacked } else { Some(draft) })
            .collect();
        Ok((drafts, matched))
    }

    fn stack_group(
        &self,
        drafts: &[Draft],
        name: String,
        members: &[(i64, usize)],
    ) -> Result<Draft> {
        let first = &drafts[members[0].1];
        let mut stacked = first.clone();
        let mut origins = Vec::with_capacity(members.len());
        for (position, &(number, place)) in members.iter().enumerate() {
            let member = &drafts[place];
            if number != position as i64 {
                return Err(self.error(format!("bad numbers for {name}")));
            }
            if member.shape != first.shape {
                let reason = format!("{} does not fit {}", member.name, first.name);
                return Err(self.error(reason));
            }
            let mut member_draft = member.clone();
            let layout = member_draft.rearrange();
            layout.raise(position as u64);
            if position == 0 {
                stacked.rearrange();
                stacked.layout = Some(layout.clone());
            } else {
                stacked.rearrange().append(0, 0, layout);
            }
            stacked.merge_kind(&member_draft);
            origins.push(member.origin.as_str());
        }
        stacked.name = name;
        stacked.shape.insert(0, members.len() as u64);
        stacked.origin = format!("stack({})", origins.join(", "));
        Ok(stacked)
    }
}
