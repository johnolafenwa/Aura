//! Tells what a value is made of, and what is made of it.

use crate::error::{Error, Result};
use crate::registry::{Body, Registry, View};

/// For each output of a view, whether it is made of some things. `from_field` tells it
/// for a field of the source, and `from_output` for an output.
fn depending(
    view: &View,
    from_field: impl Fn(usize) -> bool,
    from_output: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let mut depends: Vec<bool> = Vec::new();
    for output in &view.outputs {
        let uses = match &output.body {
            Body::Feature(feature) => feature.field.is_some_and(&from_field),
            Body::Derived(_) => direct_sources(view, depends.len())
                .iter()
                .any(|&source| depends[source] || from_output(source)),
        };
        depends.push(uses);
    }
    depends
}

/// The outputs that a derived value uses itself.
fn direct_sources(view: &View, output: usize) -> Vec<usize> {
    let mut used = Vec::new();
    if let Body::Derived(expr) = &view.outputs[output].body {
        expr.used_columns(&mut used);
    }
    used
}

/// For each output, whether `output` is made of it.
fn sources_of(view: &View, output: usize) -> Vec<bool> {
    let mut is_source = vec![false; view.outputs.len()];
    let mut open = direct_sources(view, output);
    while let Some(source) = open.pop() {
        if !is_source[source] {
            is_source[source] = true;
            open.extend(direct_sources(view, source));
        }
    }
    is_source
}

/// A line for each service that gives one of the marked outputs of a view.
fn service_lines(registry: &Registry, marked: impl Fn(usize, usize) -> bool) -> Vec<String> {
    let services = registry.services.iter().filter(|service| {
        let mut uses = service.uses.iter();
        uses.any(|used| used.outputs.iter().any(|&output| marked(used.view, output)))
    });
    services
        .map(|service| format!("to service {}", service.name))
        .collect()
}

/// `lineage <a>.<b>` and `lineage <view><version>.<b>`
pub fn lineage(
    registry: &Registry,
    first: &str,
    version: Option<i64>,
    second: &str,
) -> Result<Vec<String>> {
    if let Some(view) = registry.find_view(first, version) {
        let output = registry.views[view].find_output(second);
        return Ok(output_lineage(
            registry,
            view,
            output.ok_or(Error::Unknown)?,
        ));
    }
    if version.is_some() {
        return Err(Error::Unknown);
    }
    let source = registry.find_source(first).ok_or(Error::Unknown)?;
    let column = registry.sources[source].find_column(second);
    Ok(field_lineage(
        registry,
        source,
        column.ok_or(Error::Unknown)?,
    ))
}

fn output_lineage(registry: &Registry, place: usize, output: usize) -> Vec<String> {
    let view = &registry.views[place];
    let source = &registry.sources[view.source];
    let label = view.label();
    let output_lines = |word: &str, marked: &[bool]| -> Vec<String> {
        let outputs = view.outputs.iter().zip(marked);
        outputs
            .filter(|(_, &marked)| marked)
            .map(|(output, _)| format!("{word} feature {label}.{}", output.name))
            .collect()
    };

    let own = &view.outputs[output];
    let mut lines = vec![format!("feature {label}.{} {}", own.name, own.kind.name())];
    let mut made_of = sources_of(view, output);
    lines.extend(output_lines("from", &made_of));

    made_of[output] = true;
    let mut fields = view.filter_columns();
    for (output, _) in view.outputs.iter().zip(&made_of).filter(|(_, &used)| used) {
        if let Body::Feature(feature) = &output.body {
            fields.extend(feature.field);
        }
    }
    for (column, field) in source.columns.iter().enumerate() {
        if fields.contains(&column) {
            lines.push(format!("from field {}.{}", source.name, field.name));
        }
    }

    let made_from_it = depending(view, |_| false, |source| source == output);
    lines.extend(output_lines("to", &made_from_it));
    lines.extend(service_lines(registry, |used, chosen| {
        used == place && (chosen == output || made_from_it[chosen])
    }));
    lines
}

fn field_lineage(registry: &Registry, place: usize, column: usize) -> Vec<String> {
    let source = &registry.sources[place];
    let field = &source.columns[column];
    let mut lines = vec![format!(
        "field {}.{} {}",
        source.name,
        field.name,
        field.kind.name()
    )];
    let marked: Vec<Vec<bool>> = registry
        .views
        .iter()
        .map(|view| {
            if view.source != place {
                vec![false; view.outputs.len()]
            } else if view.filter_columns().contains(&column) {
                vec![true; view.outputs.len()]
            } else {
                depending(view, |field| field == column, |_| false)
            }
        })
        .collect();
    for (view, marked) in registry.views.iter().zip(&marked) {
        for (output, _) in view.outputs.iter().zip(marked).filter(|(_, &used)| used) {
            lines.push(format!("to feature {}.{}", view.label(), output.name));
        }
    }
    lines.extend(service_lines(registry, |view, output| marked[view][output]));
    lines
}
