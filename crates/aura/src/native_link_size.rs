use aura_compiler::mir::{CallTarget, Instruction, Rvalue};
use aura_compiler::MirModule;

/// Whether the program can discard static symbols and, on macOS, unused libraries.
pub(crate) fn prune_metadata(os: &str, mir: &MirModule, keep_symbols: bool) -> bool {
    if !matches!(os, "macos" | "linux")
        || keep_symbols
        || !mir.foreign_link.is_blank()
        || !mir.foreign_link.asm_externs.is_empty()
    {
        return false;
    }

    !mir.functions
        .iter()
        .chain(mir.top_level.iter())
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .any(|instruction| match instruction {
            Instruction::InlineAsm { .. } => true,
            Instruction::Assign { value, .. } | Instruction::WriteLoan { value, .. } => {
                matches!(
                    value,
                    Rvalue::Call {
                        callee: CallTarget::Extern(_),
                        ..
                    }
                )
            }
            _ => false,
        })
}
