use super::*;
use std::borrow::Cow;

/// The private HTTP send entry keeps its existing native symbol and argument
/// modes. Its two widened arguments are still received as boxed values.
pub(super) fn extend(namespace: &mut ModuleNamespace) {
    let name = "__aura_send";
    let send = &namespace.functions[name];
    let mut params = send.decl.params.clone();
    let text = || type_ref("str", Vec::new());
    params[4].ty = TypeRef::union(
        vec![
            bytes_vec_type_ref(),
            type_ref("fs.File", Vec::new()),
            type_ref("iter.Generator", vec![bytes_vec_type_ref()]),
        ],
        builtin_span(),
    );
    params[9].ty = TypeRef::tuple(
        vec![
            text(),
            text(),
            type_ref("bool", Vec::new()),
            optional_type_ref(type_ref("sync.Mutex", vec![text()])),
        ],
        false,
        builtin_span(),
    );
    let send = function_info("http", name, params, send.decl.return_type.clone());
    namespace.functions.insert(name.to_string(), send.clone());
    namespace.all_functions.insert(name.to_string(), send);
}

/// A client cookie jar owns a mutex from the `sync` source module.
pub(crate) fn source_parts(parts: &BTreeSet<String>) -> Cow<'_, BTreeSet<String>> {
    if parts.contains("http") && !parts.contains("sync") {
        let mut parts = parts.clone();
        parts.insert("sync".to_string());
        Cow::Owned(parts)
    } else {
        Cow::Borrowed(parts)
    }
}

#[cfg(test)]
#[path = "builtin_modules_http_extras_tests.rs"]
mod tests;
