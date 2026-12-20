//! A blocking C call crosses the pool boundary in an array of words.
//! Only the C invocation runs there. All Aura values and ownership
//! bookkeeping stay with the caller.

use super::*;

fn offset(index: usize) -> i32 {
    (index * 8) as i32
}

/// Each site can have its own C signature, including an indirect result,
/// even when other sites call the same symbol.
pub(super) fn invoke(
    builder: &mut dyn FunctionBackend,
    dispatch: FuncRef,
    symbol: FuncHandle,
    arguments: ForeignArguments,
) -> Result<Vec<Val>, String> {
    let mut entry = Signature::new(CallConv::C);
    entry.params.push(types::I64);
    let thunk = builder.module().declare_private_entry(&entry)?;
    let abi = arguments.signature;
    builder
        .module()
        .define_function(
            thunk,
            &entry,
            Box::new(|body| {
                let block = body.create_block();
                body.append_block_params_for_function_params(block);
                body.switch_to_block(block);
                body.seal_block(block);
                let frame = body.block_params(block)[0];
                let flags = MemFlags::trusted();
                let values = abi
                    .params
                    .iter()
                    .enumerate()
                    .map(|(index, ty)| body.load(*ty, flags, frame, offset(index)))
                    .collect::<Vec<_>>();
                let target = body.import_function(symbol);
                let address = body.func_addr(types::I64, target);
                let signature = body.import_signature(abi.clone());
                let invocation = body.call_indirect(signature, address, &values);
                for (index, value) in invocation.results.into_iter().enumerate() {
                    body.store(flags, value, frame, offset(index));
                }
                body.return_(&[]);
                Ok(())
            }),
        )
        .map_err(|err| format!("could not emit blocking C entry: {err:?}"))?;

    let words = abi.params.len().max(abi.returns.len()).max(1);
    let slot = builder.create_sized_stack_slot(words as u32 * 8, 3);
    let frame = builder.stack_addr(types::I64, slot, 0);
    let flags = MemFlags::trusted();
    for (index, value) in arguments.values.into_iter().enumerate() {
        builder.store(flags, value, frame, offset(index));
    }
    let thunk = builder.import_function(thunk);
    let entry = builder.func_addr(types::I64, thunk);
    builder.call(dispatch, &[entry, frame]);
    Ok(abi
        .returns
        .iter()
        .enumerate()
        .map(|(index, ty)| builder.load(*ty, flags, frame, offset(index)))
        .collect())
}
