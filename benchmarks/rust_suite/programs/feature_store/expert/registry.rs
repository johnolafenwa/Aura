//! The definitions in force, and the checks that a new one must pass.

use crate::ast::{self, Definition, Item, Literal};
use crate::column::Schema;
use crate::error::{Error, Result};
use crate::evaluate::convert_default;
use crate::typing::{Expr, Scope, ScopeName};
use crate::value::{Type, Value};
use std::collections::HashSet;

#[derive(Clone)]
pub struct Entity {
    pub name: String,
    pub kind: Type,
    pub text: String,
}

#[derive(Clone)]
pub struct SourceColumn {
    pub name: String,
    pub kind: Type,
    /// A record whose value is null here is rejected.
    pub required: bool,
}

/// The columns of a source are those of its entities, its time, its key and its
/// fields, in this order. Its files have the column `late` after them.
#[derive(Clone)]
pub struct Source {
    pub name: String,
    pub text: String,
    /// The names of the entities, whose columns are the first ones.
    pub entities: Vec<String>,
    pub columns: Vec<SourceColumn>,
    pub key: Option<usize>,
    pub late: i64,
}

impl Source {
    pub fn time(&self) -> usize {
        self.entities.len()
    }

    pub fn late_column(&self) -> usize {
        self.columns.len()
    }

    pub fn schema(&self) -> Schema {
        let columns = self.columns.iter();
        let mut schema: Schema = columns.map(|c| (c.name.clone(), c.kind)).collect();
        schema.push(("late".to_string(), Type::Bool));
        schema
    }

    pub fn find_column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.name == name)
    }
}

/// A function over the events in a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aggregate {
    Count,
    Distinct,
    Sum,
    Mean,
    Min,
    Max,
    Percentile(i64),
    Last,
}

#[derive(Clone)]
pub struct Feature {
    pub aggregate: Aggregate,
    /// The place of the source's column. `count()` has none.
    pub field: Option<usize>,
    pub window: i64,
}

#[derive(Clone)]
pub enum Body {
    Feature(Feature),
    /// Its columns are the outputs before it.
    Derived(Expr),
}

/// A feature or derived value of a view.
#[derive(Clone)]
pub struct Output {
    pub name: String,
    pub kind: Type,
    pub default: Option<Value>,
    pub body: Body,
}

#[derive(Clone)]
pub struct View {
    pub name: String,
    pub version: i64,
    pub text: String,
    pub source: usize,
    pub entity: String,
    pub entity_kind: Type,
    /// The place of the entity's column in the source.
    pub entity_column: usize,
    pub every: i64,
    pub ttl: i64,
    pub delay: i64,
    pub partition: i64,
    /// Its columns are those of the source.
    pub filter: Option<Expr>,
    pub outputs: Vec<Output>,
}

impl View {
    pub fn label(&self) -> String {
        format!("{}@{}", self.name, self.version)
    }

    /// The columns of the files: the entity, the time and the outputs.
    pub fn schema(&self) -> Schema {
        let mut schema = vec![
            (self.entity.clone(), self.entity_kind),
            ("time".to_string(), Type::Time),
        ];
        let outputs = self.outputs.iter();
        schema.extend(outputs.map(|output| (output.name.clone(), output.kind)));
        schema
    }

    pub fn find_output(&self, name: &str) -> Option<usize> {
        self.outputs.iter().position(|output| output.name == name)
    }

    /// The different windows of the features, in ascending order.
    pub fn windows(&self) -> Vec<i64> {
        let mut windows: Vec<i64> = self
            .outputs
            .iter()
            .filter_map(|output| match &output.body {
                Body::Feature(feature) => Some(feature.window),
                Body::Derived(_) => None,
            })
            .collect();
        windows.sort_unstable();
        windows.dedup();
        windows
    }

    /// The source's columns that the condition uses.
    pub fn filter_columns(&self) -> Vec<usize> {
        let mut used = Vec::new();
        if let Some(filter) = &self.filter {
            filter.used_columns(&mut used);
        }
        used
    }
}

#[derive(Clone)]
pub struct Use {
    pub view: usize,
    /// The places of the chosen outputs in the view.
    pub outputs: Vec<usize>,
}

#[derive(Clone)]
pub struct Derived {
    /// Its columns are the chosen outputs of all views, then the values before it.
    pub expr: Expr,
    pub default: Option<Value>,
}

#[derive(Clone)]
pub struct Service {
    pub name: String,
    pub text: String,
    pub uses: Vec<Use>,
    pub derives: Vec<Derived>,
    /// The names and types of all outputs.
    pub schema: Schema,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Change {
    New,
    Changed,
    Unchanged,
}

impl Change {
    pub fn word(self) -> &'static str {
        match self {
            Change::New => "new",
            Change::Changed => "changed",
            Change::Unchanged => "unchanged",
        }
    }
}

/// What came of one definition.
pub struct Defined {
    /// For example `view spend@2`.
    pub label: String,
    pub change: Change,
    pub text: String,
}

/// All definitions, each kind in the order in which they first came.
#[derive(Clone, Default)]
pub struct Registry {
    pub entities: Vec<Entity>,
    pub sources: Vec<Source>,
    pub views: Vec<View>,
    pub services: Vec<Service>,
}

/// Converts a default to the type of its value.
fn bind_default(default: Option<&Literal>, kind: Type) -> Result<Option<Value>> {
    default
        .map(|default| convert_default(&default.value, default.kind, kind).ok_or(Error::Type))
        .transpose()
}

fn bind_aggregate(feature: &ast::Feature) -> Result<Aggregate> {
    Ok(match feature.function.as_str() {
        "count" => Aggregate::Count,
        "distinct" => Aggregate::Distinct,
        "sum" => Aggregate::Sum,
        "mean" => Aggregate::Mean,
        "min" => Aggregate::Min,
        "max" => Aggregate::Max,
        "percentile" => Aggregate::Percentile(feature.percent.unwrap_or(0)),
        "last" => Aggregate::Last,
        _ => return Err(Error::Unknown),
    })
}

/// The type of an aggregate over a field, when it takes the field and the percent.
fn aggregate_type(aggregate: Aggregate, field: Option<Type>, percent: Option<i64>) -> Result<Type> {
    let takes_percent = matches!(aggregate, Aggregate::Percentile(_));
    if takes_percent != percent.is_some() {
        return Err(Error::Type);
    }
    let Some(field) = field else {
        return match aggregate {
            Aggregate::Count => Ok(Type::Int),
            _ => Err(Error::Type),
        };
    };
    match aggregate {
        Aggregate::Count | Aggregate::Distinct => Ok(Type::Int),
        Aggregate::Last => Ok(field),
        Aggregate::Percentile(percent) if !(1..=100).contains(&percent) => Err(Error::Type),
        _ if !field.is_number() => Err(Error::Type),
        Aggregate::Mean => Ok(Type::Real),
        _ => Ok(field),
    }
}

impl Registry {
    pub fn find_entity(&self, name: &str) -> Option<usize> {
        self.entities.iter().position(|entity| entity.name == name)
    }

    pub fn find_source(&self, name: &str) -> Option<usize> {
        self.sources.iter().position(|source| source.name == name)
    }

    pub fn find_service(&self, name: &str) -> Option<usize> {
        self.services
            .iter()
            .position(|service| service.name == name)
    }

    /// Finds a version of a view, or the newest one.
    pub fn find_view(&self, name: &str, version: Option<i64>) -> Option<usize> {
        self.views.iter().rposition(|view| {
            view.name == name && version.is_none_or(|version| version == view.version)
        })
    }

    /// Checks a definition and adds it.
    pub fn define(&mut self, definition: Definition) -> Result<Defined> {
        let (kind, name) = match &definition {
            Definition::Entity(entity) => ("entity", entity.name.clone()),
            Definition::Source(source) => ("source", source.name.clone()),
            Definition::View(view) => ("view", view.name.clone()),
            Definition::Service(service) => ("service", service.name.clone()),
        };
        let mut label = format!("{kind} {name}");
        if let Definition::View(view) = &definition {
            label = format!("{label}@{}", view.version);
        }
        let defined = match definition {
            Definition::Entity(entity) => self.define_entity(entity),
            Definition::Source(source) => self.define_source(source),
            Definition::View(view) => self.define_view(&view),
            Definition::Service(service) => self.define_service(service),
        };
        match defined {
            Ok((change, text)) => Ok(Defined {
                label,
                change,
                text,
            }),
            Err(error) => Err(Error::Definition(Box::new(error), format!("{kind} {name}"))),
        }
    }

    fn define_entity(&mut self, entity: ast::Entity) -> Result<(Change, String)> {
        let text = entity.to_string();
        if let Some(place) = self.find_entity(&entity.name) {
            return same_text(&self.entities[place].text, text, Error::Immutable);
        }
        self.entities.push(Entity {
            name: entity.name,
            kind: entity.kind,
            text: text.clone(),
        });
        Ok((Change::New, text))
    }

    fn define_source(&mut self, source: ast::Source) -> Result<(Change, String)> {
        let text = source.to_string();
        let mut entities: Vec<String> = Vec::new();
        let mut columns = Vec::new();
        let mut add = |name: &str, kind, required| {
            columns.push(SourceColumn {
                name: name.to_string(),
                kind,
                required,
            });
        };
        for used in &source.entities {
            let entity = self.find_entity(&used.entity).ok_or(Error::Unknown)?;
            if entities.contains(&used.entity) {
                return Err(Error::Duplicate);
            }
            entities.push(used.entity.clone());
            add(&used.column, self.entities[entity].kind, true);
        }
        add(&source.time, Type::Time, true);
        if let Some((name, kind)) = &source.key {
            add(name, *kind, true);
        }
        for field in &source.fields {
            add(&field.name, field.kind, field.required);
        }
        let names: HashSet<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        if names.len() < columns.len() || names.contains("late") {
            return Err(Error::Duplicate);
        }
        if let Some(place) = self.find_source(&source.name) {
            return same_text(&self.sources[place].text, text, Error::Immutable);
        }
        self.sources.push(Source {
            name: source.name,
            text: text.clone(),
            key: source.key.map(|_| entities.len() + 1),
            entities,
            columns,
            late: source.late,
        });
        Ok((Change::New, text))
    }

    fn define_view(&mut self, view: &ast::View) -> Result<(Change, String)> {
        let text = view.to_string();
        let source_place = self.find_source(&view.source).ok_or(Error::Unknown)?;
        let source = &self.sources[source_place];
        let entity_column = source.entities.iter().position(|name| *name == view.entity);
        let entity_column = entity_column.ok_or(Error::Unknown)?;
        if view.every == 0
            || view.ttl == 0
            || view.partition == 0
            || view.partition % view.every != 0
        {
            return Err(Error::Window);
        }

        let mut scope = Scope::default();
        for column in &source.columns {
            scope.add(&column.name, column.kind);
        }
        let filter = view
            .filter
            .as_ref()
            .map(|filter| scope.bind(filter))
            .transpose()?;
        if filter
            .as_ref()
            .is_some_and(|filter| filter.kind != Type::Bool)
        {
            return Err(Error::Type);
        }

        let outputs = bind_outputs(view, source)?;
        if !view
            .items
            .iter()
            .any(|item| matches!(item, Item::Feature(_)))
        {
            return Err(Error::Empty);
        }
        if let Some(place) = self.find_view(&view.name, Some(view.version)) {
            return same_text(&self.views[place].text, text, Error::Version);
        }
        let newest = self.find_view(&view.name, None);
        if newest.is_some_and(|newest| self.views[newest].version > view.version) {
            return Err(Error::Version);
        }
        self.views.push(View {
            name: view.name.clone(),
            version: view.version,
            text: text.clone(),
            source: source_place,
            entity: view.entity.clone(),
            entity_kind: source.columns[entity_column].kind,
            entity_column,
            every: view.every,
            ttl: view.ttl,
            delay: view.delay,
            partition: view.partition,
            filter,
            outputs,
        });
        Ok((Change::New, text))
    }

    fn define_service(&mut self, mut service: ast::Service) -> Result<(Change, String)> {
        let mut uses: Vec<Use> = Vec::new();
        let mut scope = Scope::default();
        let mut schema = Schema::new();
        for used in &mut service.uses {
            let place = self
                .find_view(&used.view, used.version)
                .ok_or(Error::Unknown)?;
            let view = &self.views[place];
            if uses
                .iter()
                .any(|other| self.views[other.view].name == view.name)
            {
                return Err(Error::Duplicate);
            }
            used.version = Some(view.version);
            let mut outputs = Vec::new();
            for name in &used.names {
                let output = view.find_output(name).ok_or(Error::Unknown)?;
                if outputs.contains(&output) {
                    return Err(Error::Duplicate);
                }
                outputs.push(output);
            }
            if outputs.is_empty() {
                outputs = (0..view.outputs.len()).collect();
            }
            for &output in &outputs {
                let output = &view.outputs[output];
                let name = ScopeName::Member(view.name.clone(), output.name.clone());
                scope.names.push((name, output.kind));
                schema.push((format!("{}__{}", view.name, output.name), output.kind));
            }
            uses.push(Use {
                view: place,
                outputs,
            });
        }
        if uses.is_empty() {
            return Err(Error::Empty);
        }

        let mut derives = Vec::new();
        for derive in &service.derives {
            if scope.has(&derive.name) {
                return Err(Error::Duplicate);
            }
            let expr = scope.bind(&derive.expr)?;
            let default = bind_default(derive.default.as_ref(), expr.kind)?;
            scope.add(&derive.name, expr.kind);
            schema.push((derive.name.clone(), expr.kind));
            derives.push(Derived { expr, default });
        }

        let text = service.to_string();
        let defined = Service {
            name: service.name,
            text: text.clone(),
            uses,
            derives,
            schema,
        };
        let change = match self.find_service(&defined.name) {
            Some(place) if self.services[place].text == text => Change::Unchanged,
            Some(place) => {
                self.services[place] = defined;
                Change::Changed
            }
            None => {
                self.services.push(defined);
                Change::New
            }
        };
        Ok((change, text))
    }
}

/// A definition that is there already may come again with the same text only.
fn same_text(old: &str, new: String, error: Error) -> Result<(Change, String)> {
    if old == new {
        Ok((Change::Unchanged, new))
    } else {
        Err(error)
    }
}

/// Checks the features and derived values of a view.
fn bind_outputs(view: &ast::View, source: &Source) -> Result<Vec<Output>> {
    let mut scope = Scope::default();
    let mut outputs = Vec::new();
    for item in &view.items {
        let (name, default) = match item {
            Item::Feature(feature) => (&feature.name, &feature.default),
            Item::Derive(derive) => (&derive.name, &derive.default),
        };
        if scope.has(name) || *name == view.entity || name == "time" {
            return Err(Error::Duplicate);
        }
        let (body, kind) = match item {
            Item::Feature(feature) => {
                let (feature, kind) = bind_feature(feature, view, source)?;
                (Body::Feature(feature), kind)
            }
            Item::Derive(derive) => {
                let expr = scope.bind(&derive.expr)?;
                let kind = expr.kind;
                (Body::Derived(expr), kind)
            }
        };
        let default = bind_default(default.as_ref(), kind)?;
        scope.add(name, kind);
        outputs.push(Output {
            name: name.clone(),
            kind,
            default,
            body,
        });
    }
    Ok(outputs)
}

fn bind_feature(
    feature: &ast::Feature,
    view: &ast::View,
    source: &Source,
) -> Result<(Feature, Type)> {
    let aggregate = bind_aggregate(feature)?;
    if feature.window == 0 || feature.window % view.every != 0 {
        return Err(Error::Window);
    }
    let field = match &feature.field {
        Some(name) => {
            let place = source.find_column(name);
            let place = place.filter(|&place| place != source.time());
            Some(place.ok_or(Error::Unknown)?)
        }
        None => None,
    };
    let field_kind = field.map(|place| source.columns[place].kind);
    let kind = aggregate_type(aggregate, field_kind, feature.percent)?;
    let feature = Feature {
        aggregate,
        field,
        window: feature.window,
    };
    Ok((feature, kind))
}
