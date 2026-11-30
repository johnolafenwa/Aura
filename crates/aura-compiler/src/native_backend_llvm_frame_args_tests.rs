use std::collections::HashSet;

use inkwell::context::Context;

use super::super::{host_target_machine, LlvmModule};
use super::pass_frame_stacks;
use crate::native_backend::{
    types, CallConv, FuncHandle, FunctionBackend, IntCC, Linkage, ModuleBackend, ScalarType,
    Signature, TrapCode,
};
use crate::runtime_abi::RuntimeFn;

fn signature(params: &[ScalarType], returns: &[ScalarType]) -> Signature {
    Signature {
        call_conv: CallConv::C,
        params: params.to_vec(),
        returns: returns.to_vec(),
        extensions: Vec::new(),
        indirects: Vec::new(),
    }
}

/// A module that imports the frame stack accessor and the function
/// `other`, which takes and returns nothing.
fn module_with(other: &str) -> (LlvmModule, FuncHandle, FuncHandle) {
    let mut module = LlvmModule::for_host().expect("the host should have an LLVM target");
    let stack = module
        .declare_function(
            RuntimeFn::FrameStack.symbol(),
            Linkage::Import,
            &signature(&[], &[types::I64]),
        )
        .expect("the accessor should declare");
    module.mark_read_only(stack);
    let other = module
        .declare_function(other, Linkage::Import, &signature(&[], &[]))
        .expect("the import should declare");
    (module, stack, other)
}

/// Defines `name` in `module` with `body`, and returns it.
fn define(
    module: &mut LlvmModule,
    name: &str,
    sig: &Signature,
    body: impl FnOnce(&mut dyn FunctionBackend) + 'static,
) -> FuncHandle {
    define_as(module, name, Linkage::Export, sig, body)
}

fn define_as(
    module: &mut LlvmModule,
    name: &str,
    linkage: Linkage,
    sig: &Signature,
    body: impl FnOnce(&mut dyn FunctionBackend) + 'static,
) -> FuncHandle {
    let function = module
        .declare_function(name, linkage, sig)
        .expect("the function should declare");
    module
        .define_function(
            function,
            sig,
            Box::new(move |builder| {
                body(builder);
                builder.verify()
            }),
        )
        .expect("the function should define");
    function
}

/// The module's text once the pass ran for the functions the module
/// finds, and how many calls the pass said hand an address over.
fn passed(module: &LlvmModule) -> (String, usize) {
    passed_for(module, &module.frame_stack_takers())
}

fn passed_for(module: &LlvmModule, takers: &HashSet<String>) -> (String, usize) {
    let machine = host_target_machine().expect("the host target machine should exist");
    let context = Context::create();
    let lowered = module
        .lower(&context, &machine)
        .expect("the module should lower and verify");
    let handed = pass_frame_stacks(&lowered, takers);
    lowered.verify().expect("the module should still verify");
    (lowered.print_to_string().to_string(), handed)
}

/// The lines of the definition of `name` in `ir`.
fn definition<'a>(ir: &'a str, name: &str) -> Vec<&'a str> {
    ir.lines()
        .skip_while(|line| !(line.starts_with("define") && line.contains(&format!("@{name}("))))
        .take_while(|line| *line != "}")
        .collect()
}

fn reads(lines: &[&str]) -> usize {
    lines
        .iter()
        .filter(|line| line.contains("call i64 @aura_direct_frame_stack()"))
        .count()
}

#[test]
fn a_caller_hands_its_address_to_the_functions_it_calls() {
    let (mut module, stack, other) = module_with(RuntimeFn::YieldNow.symbol());
    // `callee` reads the address before and after a call.
    let one = signature(&[types::I64], &[types::I64]);
    let callee = define(&mut module, "callee", &one, move |builder| {
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        let stack = builder.import_function(stack);
        let other = builder.import_function(other);
        let before = builder.call(stack, &[]).results[0];
        builder.call(other, &[]);
        let after = builder.call(stack, &[]).results[0];
        let sum = builder.iadd(before, after);
        let sum = builder.iadd(sum, builder.block_params(entry)[0]);
        builder.return_(&[sum]);
    });
    // `quiet` returns nothing and reads only through `callee`, on both
    // ways of a branch that meet again before it returns.
    let none = signature(&[types::I64], &[]);
    let local = Linkage::Local;
    let quiet = define_as(&mut module, "quiet", local, &none, move |builder| {
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        let left = builder.create_block();
        let right = builder.create_block();
        let join = builder.create_block();
        let last = builder.create_block();
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let callee = builder.import_function(callee);
        let flag = builder.block_params(entry)[0];
        let chosen = builder.icmp_imm(IntCC::NotEqual, flag, 0);
        builder.brif(chosen, left, &[], right, &[]);
        for side in [left, right] {
            builder.switch_to_block(side);
            builder.seal_block(side);
            builder.jump(join, &[]);
        }
        builder.switch_to_block(join);
        builder.seal_block(join);
        builder.call(callee, &[flag]);
        builder.jump(last, &[]);
        builder.switch_to_block(last);
        builder.seal_block(last);
        builder.return_(&[]);
    });
    // `caller` reads the address itself and calls both.
    define(&mut module, "caller", &one, move |builder| {
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        let stack = builder.import_function(stack);
        let callee = builder.import_function(callee);
        let quiet = builder.import_function(quiet);
        let read = builder.call(stack, &[]).results[0];
        let value = builder.block_params(entry)[0];
        builder.call(quiet, &[value]);
        let result = builder.call(callee, &[read]).results[0];
        builder.return_(&[result]);
    });

    let (ir, handed) = passed(&module);
    // `quiet` hands to `callee`, and `caller` to both.
    assert_eq!(handed, 3, "{ir}");
    for name in ["callee", "quiet", "caller"] {
        // The function reads the address once and calls its body with it.
        let wrapper = definition(&ir, name);
        assert_eq!(reads(&wrapper), 1, "{ir}");
        assert!(
            wrapper
                .iter()
                .any(|line| line.contains("tail call") && line.contains(&format!("@{name}.fs("))),
            "{ir}"
        );
        // The body reads nothing and calls only bodies.
        let body = definition(&ir, &format!("{name}.fs"));
        let linkage = match name {
            "quiet" => "define internal",
            _ => "define hidden",
        };
        assert!(body[0].starts_with(linkage), "{ir}");
        assert_eq!(reads(&body), 0, "{ir}");
        assert!(!body.iter().any(|line| line.contains("@callee(")), "{ir}");
        assert!(!body.iter().any(|line| line.contains("@quiet(")), "{ir}");
    }
    let caller = definition(&ir, "caller.fs");
    assert!(
        caller
            .iter()
            .any(|line| line.contains("call void @quiet.fs(i64 %") && line.ends_with(", i64 %1)")),
        "{ir}"
    );
    assert!(
        caller.iter().any(|line| line.contains("@callee.fs(")),
        "{ir}"
    );
}

/// Reads the address on one way of a branch and returns `flag` on the
/// other, or traps there with `traps`.
fn late(builder: &mut dyn FunctionBackend, stack: FuncHandle, traps: bool) {
    let entry = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    let reading = builder.create_block();
    let plain = builder.create_block();
    builder.switch_to_block(entry);
    builder.seal_block(entry);
    let stack = builder.import_function(stack);
    let flag = builder.block_params(entry)[0];
    let chosen = builder.icmp_imm(IntCC::NotEqual, flag, 0);
    builder.brif(chosen, reading, &[], plain, &[]);
    builder.switch_to_block(reading);
    builder.seal_block(reading);
    let read = builder.call(stack, &[]).results[0];
    builder.return_(&[read]);
    builder.switch_to_block(plain);
    builder.seal_block(plain);
    if traps {
        builder.trap(TrapCode::User(1));
    } else {
        builder.return_(&[flag]);
    }
}

#[test]
fn a_function_that_may_return_without_a_read_or_switches_stacks_keeps_one_symbol() {
    // `late` reads only on one way of a branch; the other way returns.
    // `trapping` reads on one way and traps on the other, so every way
    // that returns has read. `switching` reads first, then switches.
    let (mut module, stack, other) = module_with(RuntimeFn::RecoverBegin.symbol());
    let one = signature(&[types::I64], &[types::I64]);
    define(&mut module, "late", &one, move |builder| {
        late(builder, stack, false)
    });
    define(&mut module, "trapping", &one, move |builder| {
        late(builder, stack, true)
    });
    define(&mut module, "switching", &one, move |builder| {
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        let stack = builder.import_function(stack);
        let other = builder.import_function(other);
        let read = builder.call(stack, &[]).results[0];
        builder.call(other, &[]);
        builder.return_(&[read]);
    });
    assert_eq!(
        module.frame_stack_takers(),
        HashSet::from(["trapping".to_string()])
    );

    let (ir, handed) = passed(&module);
    assert_eq!(handed, 0, "{ir}");
    assert!(!ir.contains("@late.fs("), "{ir}");
    assert!(!ir.contains("@switching.fs("), "{ir}");
    assert!(ir.contains("define hidden i64 @trapping.fs("), "{ir}");
    assert_eq!(reads(&definition(&ir, "late")), 1, "{ir}");
    assert_eq!(reads(&definition(&ir, "switching")), 1, "{ir}");
}

#[test]
fn a_caller_that_took_no_address_it_may_reuse_reads_before_each_call() {
    // The names say `switching` and `far` have body symbols. `far` is
    // defined elsewhere, as a function of another unit is. `switching`
    // turns out to switch stacks once LLVM sees its code, as a function
    // does that a switching helper was inlined into: its body keeps its
    // own read and reads again before it calls `far`. `late` took no
    // address, and reads before it calls `far` too.
    let (mut module, stack, other) = module_with(RuntimeFn::RecoverBegin.symbol());
    let one = signature(&[types::I64], &[types::I64]);
    let far = module
        .declare_function("far", Linkage::Import, &one)
        .expect("the import should declare");
    define(&mut module, "switching", &one, move |builder| {
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        let stack = builder.import_function(stack);
        let other = builder.import_function(other);
        let far = builder.import_function(far);
        let read = builder.call(stack, &[]).results[0];
        builder.call(other, &[]);
        let result = builder.call(far, &[read]).results[0];
        builder.return_(&[result]);
    });
    define(&mut module, "late", &one, move |builder| {
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        let far = builder.import_function(far);
        let value = builder.block_params(entry)[0];
        let result = builder.call(far, &[value]).results[0];
        builder.return_(&[result]);
    });
    assert!(module.frame_stack_takers().is_empty());

    let takers = HashSet::from(["switching".to_string(), "far".to_string()]);
    let (ir, handed) = passed_for(&module, &takers);
    assert_eq!(handed, 0, "{ir}");
    assert!(ir.contains("declare hidden i64 @far.fs(i64, i64)"), "{ir}");
    assert!(!ir.contains("call i64 @far("), "{ir}");
    for name in ["switching.fs", "late"] {
        let lines = definition(&ir, name);
        let call = lines
            .iter()
            .position(|line| line.contains("@far.fs("))
            .expect("the function should call the body");
        // The read just before the call is the address it hands over.
        assert!(
            lines[call - 1].contains("call i64 @aura_direct_frame_stack()"),
            "{ir}"
        );
        let read = lines[call - 1].trim().split(' ').next().expect("a name");
        assert!(lines[call].ends_with(&format!(", i64 {read})")), "{ir}");
    }
    assert_eq!(reads(&definition(&ir, "switching.fs")), 2, "{ir}");
    assert_eq!(reads(&definition(&ir, "switching")), 1, "{ir}");
    assert!(!ir.contains("@late.fs("), "{ir}");
}

#[test]
fn a_module_without_the_accessor_or_without_a_body_is_left_alone() {
    let machine = host_target_machine().expect("the host target machine should exist");
    let context = Context::create();
    let empty = LlvmModule::for_host().expect("the host should have an LLVM target");
    assert!(empty.frame_stack_takers().is_empty());
    let lowered = empty
        .lower(&context, &machine)
        .expect("an empty module should lower");
    assert_eq!(pass_frame_stacks(&lowered, &HashSet::new()), 0);
}

#[test]
fn a_function_that_calls_itself_takes_the_address_though_one_way_reads_none() {
    // `walk` returns its argument on one way, as a leaf of a tree does, and
    // on the other reads the address and calls itself, as a node does.
    // Its calls of itself are most of its calls, so it gets a body symbol
    // and hands its address on; a caller that holds none, as `late` does,
    // reads once when it calls in.
    let (mut module, stack, _) = module_with(RuntimeFn::YieldNow.symbol());
    let one = signature(&[types::I64], &[types::I64]);
    let walk = module
        .declare_function("walk", Linkage::Export, &one)
        .expect("the function should declare");
    module
        .define_function(
            walk,
            &one,
            Box::new(move |builder| {
                let entry = builder.create_block();
                builder.append_block_params_for_function_params(entry);
                let node = builder.create_block();
                let leaf = builder.create_block();
                builder.switch_to_block(entry);
                builder.seal_block(entry);
                let stack = builder.import_function(stack);
                let walk = builder.import_function(walk);
                let value = builder.block_params(entry)[0];
                let more = builder.icmp_imm(IntCC::NotEqual, value, 0);
                builder.brif(more, node, &[], leaf, &[]);
                builder.switch_to_block(node);
                builder.seal_block(node);
                let read = builder.call(stack, &[]).results[0];
                let less = builder.iadd_imm(value, -1);
                let below = builder.call(walk, &[less]).results[0];
                let result = builder.iadd(below, read);
                builder.return_(&[result]);
                builder.switch_to_block(leaf);
                builder.seal_block(leaf);
                builder.return_(&[value]);
                builder.verify()
            }),
        )
        .expect("the function should define");
    define(&mut module, "late", &one, move |builder| {
        late(builder, stack, false)
    });
    assert_eq!(
        module.frame_stack_takers(),
        HashSet::from(["walk".to_string()])
    );

    let (ir, handed) = passed(&module);
    assert_eq!(handed, 1, "{ir}");
    assert!(ir.contains("define hidden i64 @walk.fs("), "{ir}");
    // The body reads nothing: the address it takes stands in for its read
    // and goes to its call of itself.
    let body = definition(&ir, "walk.fs");
    assert_eq!(reads(&body), 0, "{ir}");
    assert!(body.iter().any(|line| line.contains("@walk.fs(")), "{ir}");
    assert_eq!(reads(&definition(&ir, "walk")), 1, "{ir}");
    assert!(!ir.contains("@late.fs("), "{ir}");
}
