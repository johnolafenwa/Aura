//! Derived `Eq`, `Hash`, `Ord`, and `Display` implementations (ADR-0300,
//! ADR-0301).
//!
//! `impl Ord for Point` with no body asks the compiler for the trait's
//! methods. Like the derived `json.Codec` pass, this pass writes them as
//! ordinary Aura source before checking, so the checker, both backends, and
//! the verifier see plain methods. The generated source is parsed with its
//! lines shifted past every real line and past the other derive passes'
//! lines, and a checker error inside it is reported at the `impl` line.
//!
//! - `Eq` has one method, `eq`, whose trait default body is `self == other`.
//!   A derived `Eq` is an empty implementation that keeps the default, and
//!   an implementation that replaces `eq` is rejected (`AU2250`), so `eq`
//!   is always the structural `==`.
//! - `Hash` folds the hash of each field, in declaration order, into one
//!   `uint64`. Equal values give equal hashes.
//! - `Ord` compares fields in declaration order, and enum variants in
//!   declaration order before their payloads. Floats order NaN after every
//!   number, as `sort` does.
//! - `Display` renders the type as its structural rendering does, with the
//!   fields in declaration order.
//!
//! A generic type derives for every specialization, as in
//! `impl[T] Ord for Box[T]`. The pass bounds each type parameter by the
//! trait (`T: Ord[T]`, `T: Hash`) when the derived methods need it.

use super::{Diagnostic, ImportedBinding, Item, Module, ModuleContext, Result};
use crate::ast::{ClassDecl, EnumDecl, EnumVariantDecl, ImplDecl, TypeRef, TypeRefKind};
use crate::diag::Span;

/// First line number of generated source, past the derived `json.Codec`
/// and `tensor.Module` lines.
const LINE_OFFSET: usize = super::GENERATED_LINE_OFFSET + 750_000_000;

const CODE: &str = "AU2046";

/// The code for an `Eq` implementation that replaces `eq`.
const EQ_OVERRIDE_CODE: &str = "AU2250";

/// The multiplier and seed of the derived hash: FxHash's multiplier and the
/// FNV-1a offset basis.
const HASH_MULTIPLIER: &str = "0x517cc1b727220a95";
const HASH_SEED: &str = "0xcbf29ce484222325";

/// A prelude trait this pass derives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Derive {
    Eq,
    Hash,
    Ord,
    Display,
}

impl Derive {
    const ALL: [Derive; 4] = [Derive::Eq, Derive::Hash, Derive::Ord, Derive::Display];

    fn name(self) -> &'static str {
        match self {
            Derive::Eq => "Eq",
            Derive::Hash => "Hash",
            Derive::Ord => "Ord",
            Derive::Display => "Display",
        }
    }

    /// The trait `written` names, when it is one of the prelude traits this
    /// pass derives: the module neither declares nor imports another item
    /// of that name.
    fn named(written: &str, module: &Module, context: &ModuleContext) -> Option<Derive> {
        let derive = Derive::ALL
            .into_iter()
            .find(|derive| derive.name() == written)?;
        let declared = module.items.iter().any(|item| match item {
            Item::Trait(decl) => decl.name == written,
            Item::Class(decl) => decl.name == written,
            Item::Enum(decl) => decl.name == written,
            Item::TypeAlias(decl) => decl.name == written,
            _ => false,
        });
        if declared {
            return None;
        }
        match context.imported_bindings.get(written) {
            None => Some(derive),
            Some(ImportedBinding::Trait(info))
                if info.module_name == super::prelude::PRELUDE_MODULE_NAME =>
            {
                Some(derive)
            }
            Some(_) => None,
        }
    }
}

/// Where each derived implementation's generated source sits, so a checker
/// error inside it can be reported at the `impl`.
#[derive(Default)]
pub(super) struct DerivedTraits {
    regions: Vec<Region>,
}

struct Region {
    lines: std::ops::Range<usize>,
    owner: String,
    trait_name: &'static str,
    span: Span,
}

impl DerivedTraits {
    pub(super) fn map_error(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        let Some(span) = diagnostic.span else {
            return diagnostic;
        };
        let found = self
            .regions
            .iter()
            .find(|region| region.lines.contains(&span.line));
        if let Some(region) = found {
            diagnostic.span = Some(region.span);
            // A field whose type lacks the trait fails at the generated
            // `lt` or `hash` call. Name the trait the type needs.
            let missing =
                [("lt", "Ord"), ("hash", "Hash")]
                    .into_iter()
                    .find_map(|(method, trait_name)| {
                        diagnostic
                            .message
                            .strip_prefix(&format!("unsupported method call `{method}` on `"))
                            .and_then(|rest| rest.strip_suffix('`'))
                            .map(|ty| (ty.to_string(), trait_name))
                    });
            match missing {
                Some((ty, trait_name)) => {
                    return Diagnostic::coded_at(
                        CODE,
                        region.span,
                        format!(
                            "cannot derive `{}` for `{}`: a field or payload has the type `{ty}`, which does not implement `{trait_name}`",
                            region.trait_name, region.owner
                        ),
                    )
                    .with_help(format!(
                        "implement `{trait_name}` for `{ty}`, for example with `impl {trait_name} for {ty}`"
                    ));
                }
                None => {
                    diagnostic.message = format!(
                        "derived `{}` for `{}`: {}",
                        region.trait_name, region.owner, diagnostic.message
                    );
                }
            }
        }
        diagnostic
    }
}

/// Whether `line`, of a method of an `Ord` implementation, is one this
/// pass wrote.
pub(crate) fn wrote_line(line: usize) -> bool {
    line >= LINE_OFFSET
}

/// Writes the methods of every bodyless `impl` of `Eq`, `Hash`, `Ord`, or
/// `Display` in `module`, and marks each implementation as written.
/// Bodyless implementations of other traits are left for the passes that
/// own them.
pub(super) fn expand(module: &mut Module, context: &mut ModuleContext) -> Result<DerivedTraits> {
    reject_eq_overrides(module, context)?;
    let derived = module
        .items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            Item::Impl(decl) if decl.derived => {
                Derive::named(&decl.trait_name, module, context).map(|derive| (index, derive))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if derived.is_empty() {
        return Ok(DerivedTraits::default());
    }
    // The generated source names the prelude trait it implements, so the
    // trait is imported now rather than by the retry for a missing name.
    for derive in [Derive::Eq, Derive::Hash, Derive::Ord] {
        let name = derive.name();
        if derived.iter().any(|&(_, found)| found == derive)
            && !context.imported_bindings.contains_key(name)
        {
            super::prelude::import_name(module, context, name)?;
        }
    }

    let mut generator = Generator {
        module,
        counter: 0,
        helpers: 0,
    };
    let mut source = String::new();
    let mut regions = Vec::new();
    let mut targets = Vec::new();
    let mut line = LINE_OFFSET;
    for &(index, derive) in &derived {
        let Item::Impl(decl) = &generator.module.items[index] else {
            continue;
        };
        let target = Target::new(generator.module, decl, derive)?;
        let text = generator.source(&target, derive, decl)?;
        let start = line;
        line += text.lines().count() + 2;
        source.push_str(&text);
        source.push_str("\n\n");
        regions.push(Region {
            lines: start..line,
            owner: target.name.clone(),
            trait_name: derive.name(),
            span: decl.span,
        });
        targets.push(index);
    }
    let regions = DerivedTraits { regions };
    let generated = match crate::parser::parse_generated(&source, LINE_OFFSET - 1) {
        Ok(generated) => generated,
        Err(error) => return Err(regions.map_error(error)),
    };
    let mut impls = Vec::new();
    let mut functions = Vec::new();
    for item in generated.items {
        match item {
            Item::Impl(decl) => impls.push(decl),
            other => functions.push(other),
        }
    }
    for (index, written) in targets.into_iter().zip(impls) {
        if let Item::Impl(decl) = &mut module.items[index] {
            let span = decl.span;
            *decl = ImplDecl { span, ..written };
        }
    }
    module.items.extend(functions);
    Ok(regions)
}

/// Rejects an `Eq` implementation that replaces `eq`: `eq` is `==`.
fn reject_eq_overrides(module: &Module, context: &ModuleContext) -> Result<()> {
    for item in &module.items {
        let Item::Impl(decl) = item else {
            continue;
        };
        if decl.derived || Derive::named(&decl.trait_name, module, context) != Some(Derive::Eq) {
            continue;
        }
        if let Some(method) = decl.methods.first() {
            return Err(Diagnostic::coded_at(
                EQ_OVERRIDE_CODE,
                method.span,
                format!(
                    "`Eq` cannot define `{}`: `eq` is the structural `==` of `{}`",
                    method.name,
                    render(&decl.for_type)
                ),
            )
            .with_note("`==`, `in`, sets, and dictionary keys compare values structurally, and `eq` agrees with them")
            .with_help("write `impl Eq for Type` with no body, or put a differently named comparison method on the type"));
        }
    }
    Ok(())
}

/// The class or enum a derived implementation is for.
struct Target<'a> {
    name: String,
    /// The type as written in generated source, such as `Box[T]`.
    ty: String,
    /// The implementation's type parameters, in order.
    params: Vec<String>,
    /// The bounds each type parameter needs in generated helper functions:
    /// the type's own, the implementation's, and the trait's.
    bounds: Vec<Vec<String>>,
    kind: TargetKind<'a>,
}

enum TargetKind<'a> {
    Class(&'a ClassDecl),
    Enum(&'a EnumDecl),
}

impl<'a> Target<'a> {
    fn new(module: &'a Module, decl: &ImplDecl, derive: Derive) -> Result<Self> {
        let trait_name = derive.name();
        let reject = |message: String| Err(Diagnostic::coded_at(CODE, decl.span, message));
        let TypeRefKind::Named { name, args } = &decl.for_type.kind else {
            return reject(format!(
                "a derived `{trait_name}` needs a class or enum declared in this module, not `{}`",
                render(&decl.for_type)
            ));
        };
        let found = module.items.iter().find_map(|item| match item {
            Item::Class(class) if &class.name == name => Some((
                TargetKind::Class(class),
                &class.type_params,
                &class.type_param_bounds,
            )),
            Item::Enum(decl) if &decl.name == name => Some((
                TargetKind::Enum(decl),
                &decl.type_params,
                &decl.type_param_bounds,
            )),
            _ => None,
        });
        let Some((kind, type_params, type_bounds)) = found else {
            return reject(format!(
                "a derived `{trait_name}` must be in the module that declares the class or enum `{name}`"
            ));
        };
        let covers_every_specialization = args.len() == type_params.len()
            && decl.type_params.len() == args.len()
            && args.iter().zip(&decl.type_params).all(|(arg, param)| {
                matches!(&arg.kind, TypeRefKind::Named { name, args } if name == param && args.is_empty())
            });
        if !covers_every_specialization {
            let params = (0..type_params.len())
                .map(|index| {
                    ["T", "U", "V", "W"]
                        .get(index)
                        .map_or_else(|| format!("T{index}"), |name| name.to_string())
                })
                .collect::<Vec<_>>();
            let example = if params.is_empty() {
                format!("impl {trait_name} for {name}")
            } else {
                format!("impl[{0}] {trait_name} for {name}[{0}]", params.join(", "))
            };
            return Err(Diagnostic::coded_at(
                CODE,
                decl.span,
                format!(
                    "a derived `{trait_name}` for `{name}` must cover every specialization of the type"
                ),
            )
            .with_help(format!("write `{example}`")));
        }
        let self_ty = render(&decl.for_type);
        match (derive, decl.trait_args.as_slice()) {
            (_, []) => {}
            (Derive::Ord, [rhs]) if render(rhs) == self_ty => {}
            _ => {
                return Err(Diagnostic::coded_at(
                    CODE,
                    decl.span,
                    format!(
                        "a derived `{trait_name}` compares `{self_ty}` with itself, so it takes no trait arguments"
                    ),
                )
                .with_help(format!("write `impl {trait_name} for {self_ty}`")));
            }
        }
        // The type's own parameters are named as the implementation names
        // them, so the type's bounds are renamed too.
        let mut bounds = Vec::new();
        for (position, param) in decl.type_params.iter().enumerate() {
            let mut list = Vec::<String>::new();
            let mut push = |bound: String| {
                if !list.contains(&bound) {
                    list.push(bound);
                }
            };
            if let Some(own) = type_params
                .get(position)
                .and_then(|own_name| type_bounds.get(own_name))
            {
                for bound in own {
                    push(rename(bound, &type_params[position], param));
                }
            }
            for bound in decl.type_param_bounds.get(param).into_iter().flatten() {
                push(render(bound));
            }
            match derive {
                Derive::Hash => push("Hash".to_string()),
                Derive::Ord => push(format!("Ord[{param}]")),
                Derive::Eq | Derive::Display => {}
            }
            bounds.push(list);
        }
        Ok(Self {
            name: name.clone(),
            ty: self_ty,
            params: decl.type_params.clone(),
            bounds,
            kind,
        })
    }

    /// `[T: Ord[T], U]`, or nothing for a type without parameters.
    fn param_list(&self) -> String {
        if self.params.is_empty() {
            return String::new();
        }
        let params = self
            .params
            .iter()
            .zip(&self.bounds)
            .map(|(param, bounds)| {
                if bounds.is_empty() {
                    param.clone()
                } else {
                    format!("{param}: {}", bounds.join(" + "))
                }
            })
            .collect::<Vec<_>>();
        format!("[{}]", params.join(", "))
    }

    /// The `impl ... for ...:` header line.
    fn header(&self, derive: Derive, user: &ImplDecl) -> String {
        // `Display` keeps the parameters as written: its rules reject
        // bounded parameters, and the checker reports that.
        let params = match derive {
            Derive::Display if self.params.is_empty() => String::new(),
            Derive::Display => {
                let params = self
                    .params
                    .iter()
                    .map(|param| match user.type_param_bounds.get(param) {
                        Some(bounds) if !bounds.is_empty() => format!(
                            "{param}: {}",
                            bounds.iter().map(render).collect::<Vec<_>>().join(" + ")
                        ),
                        _ => param.clone(),
                    })
                    .collect::<Vec<_>>();
                format!("[{}]", params.join(", "))
            }
            _ => self.param_list(),
        };
        let trait_ref = match derive {
            Derive::Ord => format!("Ord[{}]", self.ty),
            other => other.name().to_string(),
        };
        format!("impl{params} {trait_ref} for {}:", self.ty)
    }
}

struct Generator<'a> {
    module: &'a Module,
    /// Numbers generated local names.
    counter: usize,
    /// Numbers generated helper functions.
    helpers: usize,
}

impl Generator<'_> {
    fn fresh(&mut self) -> usize {
        self.counter += 1;
        self.counter
    }

    fn source(&mut self, target: &Target, derive: Derive, user: &ImplDecl) -> Result<String> {
        let header = target.header(derive, user);
        match derive {
            Derive::Eq => Ok(format!("{header}\n    pass")),
            Derive::Display => Ok(format!(
                "{header}\n    def display(self) -> str:\n{}",
                indent(&indent(&self.display_body(target)))
            )),
            Derive::Hash => {
                let body = self.hash_body(target, user.span)?;
                Ok(format!(
                    "{header}\n    def hash(self) -> uint64:\n{}",
                    indent(&indent(&body))
                ))
            }
            Derive::Ord => {
                self.helpers += 1;
                let helper = format!("__aura_ord_{}", self.helpers);
                let (body, rank) = self.ord_body(target, &helper, user.span)?;
                let ty = &target.ty;
                let params = target.param_list();
                let mut text = header;
                for (method, test) in [("lt", "<"), ("le", "<="), ("gt", ">"), ("ge", ">=")] {
                    text.push_str(&format!(
                        "\n    def {method}(self, rhs: {ty}) -> bool:\n        return {helper}(self, rhs) {test} 0\n"
                    ));
                }
                text.push_str(&format!(
                    "\n\ndef {helper}{params}(a: {ty}, b: {ty}) -> int32:\n{}",
                    indent(&body)
                ));
                if let Some(rank) = rank {
                    text.push_str(&format!(
                        "\n\n\ndef {helper}_rank{params}(value: {ty}) -> int32:\n{}",
                        indent(&rank)
                    ));
                }
                Ok(text)
            }
        }
    }

    // ----- Display -----

    fn display_body(&self, target: &Target) -> String {
        match target.kind {
            TargetKind::Class(class) => {
                let fields = class
                    .fields
                    .iter()
                    .map(|field| format!("{0}={{self.{0}}}", field.name))
                    .collect::<Vec<_>>();
                format!("return f\"{}({})\"", class.name, fields.join(", "))
            }
            TargetKind::Enum(decl) => {
                let mut body = "match self:\n".to_string();
                for variant in &decl.variants {
                    let name = format!("{}.{}", decl.name, variant.name);
                    if variant.payloads.is_empty() {
                        body.push_str(&format!("    case {name}:\n        return \"{name}\"\n"));
                        continue;
                    }
                    let bindings = payload_bindings("p", variant);
                    let rendered = (0..variant.payloads.len())
                        .map(|slot| format!("{{p{slot}}}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    body.push_str(&format!(
                        "    case {name}({bindings}):\n        return f\"{name}({rendered})\"\n"
                    ));
                }
                body.trim_end().to_string()
            }
        }
    }

    // ----- Hash -----

    fn hash_body(&mut self, target: &Target, span: Span) -> Result<String> {
        let mut body = format!("m: uint64 = {HASH_MULTIPLIER}\nmut h: uint64 = {HASH_SEED}\n");
        match target.kind {
            TargetKind::Class(class) => {
                for field in &class.fields {
                    let what = format!("field `{}`", field.name);
                    let place = format!("self.{}", field.name);
                    body.push_str(&self.hash_stmts(&field.ty, &place, target, &what, span, 0)?);
                }
            }
            TargetKind::Enum(decl) => {
                body.push_str("match self:\n");
                for (position, variant) in decl.variants.iter().enumerate() {
                    let name = format!("{}.{}", decl.name, variant.name);
                    let mut arm = mix(&format!("{position}"));
                    if variant.payloads.is_empty() {
                        body.push_str(&format!("    case {name}:\n{}\n", indent(&indent(&arm))));
                        continue;
                    }
                    let prefix = format!("p{}_", self.fresh());
                    for (slot, payload) in variant.payloads.iter().enumerate() {
                        let what = payload_what(variant, slot);
                        let place = format!("{prefix}{slot}");
                        arm.push_str(&self.hash_stmts(
                            &payload.ty,
                            &place,
                            target,
                            &what,
                            span,
                            0,
                        )?);
                    }
                    body.push_str(&format!(
                        "    case {name}({}):\n{}\n",
                        payload_bindings(&prefix, variant),
                        indent(&indent(arm.trim_end()))
                    ));
                }
            }
        }
        body.push_str("return h");
        Ok(body)
    }

    /// Statements that fold the hash of `place`, of type `ty`, into `h`.
    fn hash_stmts(
        &mut self,
        ty: &TypeRef,
        place: &str,
        target: &Target,
        what: &str,
        span: Span,
        depth: usize,
    ) -> Result<String> {
        let reject = |detail: String| {
            Err(Diagnostic::coded_at(
                CODE,
                span,
                format!(
                    "cannot derive `Hash` for `{}`: {what} {detail}",
                    target.name
                ),
            ))
        };
        if depth > 32 {
            return reject("has a type nested too deeply".to_string());
        }
        if ty.as_trait_object().is_some() {
            return reject(format!(
                "has the trait object type `{}`, which has no hash",
                render(ty)
            ));
        }
        match &ty.kind {
            TypeRefKind::Named { name, args } => match (name.as_str(), args.as_slice()) {
                ("float32" | "float64", []) => Err(Diagnostic::coded_at(
                    CODE,
                    span,
                    format!(
                        "cannot derive `Hash` for `{}`: {what} has the type `{name}`, which has no hash",
                    target.name
                    ),
                )
                .with_note("NaN is not equal to itself, so floats implement `Eq` but not `Hash`")
                .with_help("hash an integer form of the value in a hand-written `impl Hash`")),
                (duration, []) if self.is_builtin_duration(duration) => reject(
                    "has the type `Duration`, which has no hash".to_string(),
                ),
                ("list", [item]) => {
                    let element = format!("e{}", self.fresh());
                    let inner = self.hash_stmts(item, &element, target, what, span, depth + 1)?;
                    Ok(format!(
                        "for {element} in {place}:\n{}\n{}",
                        indent(inner.trim_end()),
                        mix(&format!("{place}.len().hash()"))
                    ))
                }
                (
                    "dict" | "set" | "Array" | "Span" | "Lookup" | "Result" | "Task" | "Queue"
                    | "None",
                    _,
                ) => reject(format!(
                    "has the type `{}`, which a derived `Hash` cannot hash",
                    render(ty)
                )),
                _ => Ok(mix(&format!("{place}.hash()"))),
            },
            TypeRefKind::Tuple(items) => {
                let prefix = format!("t{}_", self.fresh());
                let mut inner = String::new();
                for (slot, item) in items.iter().enumerate() {
                    let element = format!("{prefix}{slot}");
                    inner.push_str(&self.hash_stmts(item, &element, target, what, span, depth + 1)?);
                }
                Ok(format!(
                    "match {place}:\n    case {}:\n{}\n",
                    tuple_pattern(&prefix, items.len()),
                    indent(&indent(inner.trim_end()))
                ))
            }
            TypeRefKind::Union(members) => {
                let Some(item) = optional_member(members) else {
                    return reject(format!(
                        "has the union type `{}`; a derived `Hash` supports only `T | None` unions",
                        render(ty)
                    ));
                };
                let element = format!("o{}", self.fresh());
                let inner = self.hash_stmts(item, &element, target, what, span, depth + 1)?;
                if !names_param(item, target) {
                    return Ok(format!(
                        "match {place}:\n    case None:\n{}\n    case {} as {element}:\n{}\n{}\n",
                        indent(&indent(&mix("false.hash()"))),
                        render(item),
                        indent(&indent(&mix("true.hash()"))),
                        indent(&indent(inner.trim_end()))
                    ));
                }
                Ok(format!(
                    "if {place} is None:\n{}\nelse:\n    view {element} = {place}\n    if not ({element} is None):\n{}\n{}\n",
                    indent(&mix("false.hash()")),
                    indent(&indent(&mix("true.hash()"))),
                    indent(&indent(inner.trim_end()))
                ))
            }
            TypeRefKind::Callable { .. } | TypeRefKind::Function { .. } => {
                reject("has a callable type, which has no hash".to_string())
            }
        }
    }

    // ----- Ord -----

    /// The comparison helper's body, and the variant-rank helper's body for
    /// an enum.
    fn ord_body(
        &mut self,
        target: &Target,
        helper: &str,
        span: Span,
    ) -> Result<(String, Option<String>)> {
        match target.kind {
            TargetKind::Class(class) => {
                let mut body = String::new();
                for field in &class.fields {
                    let what = format!("field `{}`", field.name);
                    body.push_str(&self.ord_stmts(
                        &field.ty,
                        &format!("a.{}", field.name),
                        &format!("b.{}", field.name),
                        target,
                        &what,
                        span,
                        0,
                    )?);
                }
                body.push_str("return 0");
                Ok((body, None))
            }
            TargetKind::Enum(decl) => {
                let mut rank = "match value:\n".to_string();
                for (position, variant) in decl.variants.iter().enumerate() {
                    rank.push_str(&format!(
                        "    case {}:\n        return {position}\n",
                        variant_pattern(decl, variant, "_")
                    ));
                }
                let mut body = format!(
                    "ra = {helper}_rank(a)\n\
                     rb = {helper}_rank(b)\n\
                     if ra < rb:\n    return -1\n\
                     if rb < ra:\n    return 1\n"
                );
                let with_payloads = decl
                    .variants
                    .iter()
                    .filter(|variant| !variant.payloads.is_empty())
                    .collect::<Vec<_>>();
                if !with_payloads.is_empty() {
                    body.push_str("match a:\n");
                    for variant in &with_payloads {
                        let left = format!("l{}_", self.fresh());
                        let right = format!("r{}_", self.fresh());
                        let mut inner = String::new();
                        for (slot, payload) in variant.payloads.iter().enumerate() {
                            inner.push_str(&self.ord_stmts(
                                &payload.ty,
                                &format!("{left}{slot}"),
                                &format!("{right}{slot}"),
                                target,
                                &payload_what(variant, slot),
                                span,
                                0,
                            )?);
                        }
                        let name = format!("{}.{}", decl.name, variant.name);
                        body.push_str(&format!(
                            "    case {name}({}):\n        match b:\n            case {name}({}):\n{}\n            case _:\n                pass\n",
                            payload_bindings(&left, variant),
                            payload_bindings(&right, variant),
                            indent(&indent(&indent(&indent(inner.trim_end()))))
                        ));
                    }
                    body.push_str("    case _:\n        pass\n");
                }
                body.push_str("return 0");
                Ok((body, Some(rank.trim_end().to_string())))
            }
        }
    }

    /// Statements that return -1 or 1 when `left` orders before or after
    /// `right`, both of type `ty`, and fall through when they tie.
    #[allow(clippy::too_many_arguments)]
    fn ord_stmts(
        &mut self,
        ty: &TypeRef,
        left: &str,
        right: &str,
        target: &Target,
        what: &str,
        span: Span,
        depth: usize,
    ) -> Result<String> {
        let reject = |detail: String| {
            Err(Diagnostic::coded_at(
                CODE,
                span,
                format!("cannot derive `Ord` for `{}`: {what} {detail}", target.name),
            ))
        };
        if depth > 32 {
            return reject("has a type nested too deeply".to_string());
        }
        if ty.as_trait_object().is_some() {
            return reject(format!(
                "has the trait object type `{}`, which has no order",
                render(ty)
            ));
        }
        let builtin =
            format!("if {left} < {right}:\n    return -1\nif {right} < {left}:\n    return 1\n");
        match &ty.kind {
            TypeRefKind::Named { name, args } => match (name.as_str(), args.as_slice()) {
                (
                    "int8" | "int16" | "int32" | "int64" | "int" | "int128" | "intsize" | "uint8"
                    | "uint16" | "uint32" | "uint64" | "uint128" | "uintsize" | "str",
                    [],
                ) => Ok(builtin),
                ("float32" | "float64", []) => Ok(format!(
                    "{builtin}if {left} != {left}:\n    if {right} == {right}:\n        return 1\nelif {right} != {right}:\n    return -1\n"
                )),
                ("bool", []) => Ok(format!(
                    "if {left} != {right}:\n    if {left}:\n        return 1\n    return -1\n"
                )),
                (duration, []) if self.is_builtin_duration(duration) => Ok(builtin),
                ("list", [item]) => {
                    let id = self.fresh();
                    let (index, a, b) = (format!("i{id}"), format!("a{id}"), format!("b{id}"));
                    let inner = self.ord_stmts(item, &a, &b, target, what, span, depth + 1)?;
                    Ok(format!(
                        "mut {index} = 0\n\
                         while {index} < {left}.len() and {index} < {right}.len():\n\
                         \x20   view {a} = {left}[{index}]\n\
                         \x20   view {b} = {right}[{index}]\n\
                         {}\n\
                         \x20   {index} += 1\n\
                         if {left}.len() < {right}.len():\n    return -1\n\
                         if {right}.len() < {left}.len():\n    return 1\n",
                        indent(inner.trim_end())
                    ))
                }
                (
                    "dict" | "set" | "Array" | "Span" | "Lookup" | "Result" | "Task" | "Queue"
                    | "None",
                    _,
                ) => reject(format!(
                    "has the type `{}`, which has no order",
                    render(ty)
                )),
                _ => Ok(format!(
                    "if {left}.lt({right}):\n    return -1\nif {right}.lt({left}):\n    return 1\n"
                )),
            },
            TypeRefKind::Tuple(items) => {
                let id = self.fresh();
                let (a, b) = (format!("a{id}_"), format!("b{id}_"));
                let mut inner = String::new();
                for (slot, item) in items.iter().enumerate() {
                    inner.push_str(&self.ord_stmts(
                        item,
                        &format!("{a}{slot}"),
                        &format!("{b}{slot}"),
                        target,
                        what,
                        span,
                        depth + 1,
                    )?);
                }
                Ok(format!(
                    "match {left}:\n    case {}:\n        match {right}:\n            case {}:\n{}\n",
                    tuple_pattern(&a, items.len()),
                    tuple_pattern(&b, items.len()),
                    indent(&indent(&indent(&indent(inner.trim_end()))))
                ))
            }
            TypeRefKind::Union(members) => {
                let Some(item) = optional_member(members) else {
                    return reject(format!(
                        "has the union type `{}`; a derived `Ord` supports only `T | None` unions",
                        render(ty)
                    ));
                };
                let id = self.fresh();
                let (a, b) = (format!("a{id}"), format!("b{id}"));
                let inner = self.ord_stmts(item, &a, &b, target, what, span, depth + 1)?;
                if !names_param(item, target) {
                    let item_ty = render(item);
                    return Ok(format!(
                        "match {left}:\n\
                         \x20   case None:\n\
                         \x20       match {right}:\n\
                         \x20           case None:\n\
                         \x20               pass\n\
                         \x20           case _:\n\
                         \x20               return -1\n\
                         \x20   case {item_ty} as {a}:\n\
                         \x20       match {right}:\n\
                         \x20           case None:\n\
                         \x20               return 1\n\
                         \x20           case {item_ty} as {b}:\n\
                         {}\n",
                        indent(&indent(&indent(&indent(inner.trim_end()))))
                    ));
                }
                // A type parameter is not a pattern type, so the members
                // are told apart with `is None`.
                Ok(format!(
                    "if {left} is None:\n\
                     \x20   if not ({right} is None):\n\
                     \x20       return -1\n\
                     elif {right} is None:\n\
                     \x20   return 1\n\
                     else:\n\
                     \x20   view {a} = {left}\n\
                     \x20   view {b} = {right}\n\
                     \x20   if not ({a} is None) and not ({b} is None):\n\
                     {}\n",
                    indent(&indent(inner.trim_end()))
                ))
            }
            TypeRefKind::Callable { .. } | TypeRefKind::Function { .. } => {
                reject("has a callable type, which has no order".to_string())
            }
        }
    }

    /// Whether `name` is the builtin `Duration`, which orders with `<` and
    /// has no `Ord` implementation, rather than a type of this module.
    fn is_builtin_duration(&self, name: &str) -> bool {
        let leaf = name.rsplit('.').next().unwrap_or(name);
        leaf == "Duration"
            && !self.module.items.iter().any(|item| match item {
                Item::Class(class) => class.name == name,
                Item::Enum(decl) => decl.name == name,
                Item::TypeAlias(alias) => alias.name == name,
                _ => false,
            })
    }
}

/// Whether `ty` is a type parameter of the derived type.
fn names_param(ty: &TypeRef, target: &Target) -> bool {
    matches!(&ty.kind, TypeRefKind::Named { name, args } if args.is_empty() && target.params.contains(name))
}

/// The one member of a `T | None` union other than `None`.
fn optional_member(members: &[TypeRef]) -> Option<&TypeRef> {
    let is_none = |member: &TypeRef| matches!(&member.kind, TypeRefKind::Named { name, args } if name == "None" && args.is_empty());
    let rest = members
        .iter()
        .filter(|member| !is_none(member))
        .collect::<Vec<_>>();
    match rest.as_slice() {
        [only] if rest.len() < members.len() && !matches!(only.kind, TypeRefKind::Union(_)) => {
            Some(only)
        }
        _ => None,
    }
}

/// The statement that folds `value`, a `uint64`, into `h`.
fn mix(value: &str) -> String {
    format!("h = (h.rotate_left(5) ^ ({value})).wrapping_mul(m)\n")
}

/// `p0, p1`, one binding per payload of `variant`.
fn payload_bindings(prefix: &str, variant: &EnumVariantDecl) -> String {
    (0..variant.payloads.len())
        .map(|slot| format!("{prefix}{slot}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `Name.Variant`, or `Name.Variant(_, _)` with `binding` for each payload.
fn variant_pattern(decl: &EnumDecl, variant: &EnumVariantDecl, binding: &str) -> String {
    if variant.payloads.is_empty() {
        format!("{}.{}", decl.name, variant.name)
    } else {
        let bindings = vec![binding; variant.payloads.len()].join(", ");
        format!("{}.{}({bindings})", decl.name, variant.name)
    }
}

/// How errors name a payload.
fn payload_what(variant: &EnumVariantDecl, slot: usize) -> String {
    match &variant.payloads[slot].name {
        Some(name) => format!("payload `{}.{name}`", variant.name),
        None => format!("payload {slot} of `{}`", variant.name),
    }
}

fn tuple_pattern(prefix: &str, len: usize) -> String {
    let names = (0..len)
        .map(|slot| format!("{prefix}{slot}"))
        .collect::<Vec<_>>();
    if names.len() == 1 {
        format!("({},)", names[0])
    } else {
        format!("({})", names.join(", "))
    }
}

fn indent(body: &str) -> String {
    body.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("    {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `ty` as source text.
pub(super) fn render(ty: &TypeRef) -> String {
    if let Some(trait_ref) = ty.as_trait_object() {
        return format!("dyn {}", render(trait_ref));
    }
    match &ty.kind {
        TypeRefKind::Named { name, args } if args.is_empty() => name.clone(),
        TypeRefKind::Named { name, args } => format!(
            "{name}[{}]",
            args.iter().map(render).collect::<Vec<_>>().join(", ")
        ),
        TypeRefKind::Tuple(items) if items.len() == 1 => format!("({},)", render(&items[0])),
        TypeRefKind::Tuple(items) => format!(
            "({})",
            items.iter().map(render).collect::<Vec<_>>().join(", ")
        ),
        TypeRefKind::Union(members) => members.iter().map(render).collect::<Vec<_>>().join(" | "),
        TypeRefKind::Callable { .. } | TypeRefKind::Function { .. } => "a callable".to_string(),
    }
}

/// `bound` as source text with the type parameter `from` renamed `to`.
pub(super) fn rename(bound: &TypeRef, from: &str, to: &str) -> String {
    fn walk(ty: &TypeRef, from: &str, to: &str) -> TypeRef {
        let mut ty = ty.clone();
        match &mut ty.kind {
            TypeRefKind::Named { name, args } => {
                if name == from && args.is_empty() {
                    *name = to.to_string();
                }
                for arg in args {
                    *arg = walk(arg, from, to);
                }
            }
            TypeRefKind::Tuple(items) | TypeRefKind::Union(items) => {
                for item in items {
                    *item = walk(item, from, to);
                }
            }
            TypeRefKind::Callable { .. } | TypeRefKind::Function { .. } => {}
        }
        ty
    }
    render(&walk(bound, from, to))
}

#[cfg(test)]
#[path = "std_derive_tests.rs"]
mod tests;
