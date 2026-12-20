//! Check each target without invoking a target linker or executing a program.

use super::{source_diagnostics, DiagnosticFormat, Input};
use aura_compiler::{
    check_path, check_path_with_source, current_build_config, enter_freestanding_target,
    with_build_config, FreestandingTarget,
};
use std::path::Path;

pub(super) fn check(
    input: &Input,
    format: DiagnosticFormat,
    options: &source_diagnostics::Options,
) {
    let path = Path::new(&input.path);
    let mut diagnostics = Vec::new();
    for (name, config) in current_build_config().supported_targets() {
        let reports = with_build_config(config, || {
            let _target = FreestandingTarget::parse(&name).map(enter_freestanding_target);
            let mut reports = options.collect(input);
            if reports
                .iter()
                .any(|d| d.severity == aura_compiler::diag::DiagnosticSeverity::Error)
            {
                return reports;
            }
            let result = if input.from_stdin {
                check_path_with_source(path, &input.source)
            } else {
                check_path(path)
            };
            if let Err(error) = result {
                reports.push(error);
            }
            reports
        });
        diagnostics.extend(
            reports
                .into_iter()
                .map(|error| error.with_note(format!("while checking target `{name}`"))),
        );
    }
    let mut count = 0;
    diagnostics.retain(|d| {
        if d.severity != aura_compiler::diag::DiagnosticSeverity::Error {
            return true;
        }
        count += 1;
        count <= options.max_errors
    });
    let warnings = source_diagnostics::stop_on_errors(input, format, diagnostics);
    source_diagnostics::success(input, format, warnings);
}
