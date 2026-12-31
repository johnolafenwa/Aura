use inkwell::context::Context;
use inkwell::memory_buffer::MemoryBuffer;
use inkwell::passes::PassBuilderOptions;

use super::{join_phis, join_results};

/// The module `ir` after the two steps, with the methods inlined between
/// them, and whether it had a lane method.
fn joined(ir: &str) -> (bool, String) {
    let machine = super::super::host_target_machine().expect("the host target machine");
    let context = Context::create();
    let module = context
        .create_module_from_ir(MemoryBuffer::create_from_memory_range_copy(
            ir.as_bytes(),
            "lanes",
        ))
        .expect("the text should be a module");
    let any = join_results(&module, &machine).expect("the first step should run");
    module
        .verify()
        .expect("the methods should stay well formed");
    module
        .run_passes("always-inline", &machine, PassBuilderOptions::create())
        .expect("the methods should inline");
    join_phis(&module, &machine).expect("the second step should run");
    module.verify().expect("the module should stay well formed");
    (any, module.print_to_string().to_string())
}

/// A method of `class` that computes `body` on each lane of two values.
/// `%l0` and `%r0` are the first lanes, and `%v0` what the body leaves.
fn method(class: &str, lanes: usize, body: &str) -> String {
    let doubles = |count: usize| vec!["double"; count].join(", ");
    let shape = format!("{{ {} }}", doubles(lanes));
    let params = ["l", "r"]
        .iter()
        .flat_map(|side| (0..lanes).map(move |lane| format!("double %{side}{lane}")))
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!("define {shape} @{class}_method({params}) alwaysinline {{\n");
    for lane in 0..lanes {
        text += &body.replace('#', &lane.to_string());
        text += "\n";
    }
    let mut before = "poison".to_string();
    for lane in 0..lanes {
        text += &format!("  %s{lane} = insertvalue {shape} {before}, double %v{lane}, {lane}\n");
        before = format!("%s{lane}");
    }
    text + &format!("  ret {shape} {before}\n}}\n")
}

const SUM_OF_F32: &str = "  %a# = fptrunc double %l# to float
  %b# = fptrunc double %r# to float
  %c# = fadd float %a#, %b#
  %v# = fpext float %c# to double";

#[test]
fn a_method_computes_on_one_vector() {
    let (any, ir) = joined(&method(
        "simd_F64x4",
        4,
        "  %p# = fmul double %l#, %r#\n  %v# = fsub double %p#, %r#",
    ));
    assert!(any);
    assert!(ir.contains("fmul <4 x double>"), "{ir}");
    assert!(ir.contains("fsub <4 x double>"), "{ir}");
    assert!(!ir.contains("fmul double"), "{ir}");

    let (_, ir) = joined(&method("simd_F32x8", 8, SUM_OF_F32));
    assert!(ir.contains("fadd <8 x float>"), "{ir}");
    assert!(!ir.contains("fadd float"), "{ir}");
}

#[test]
fn a_method_whose_lanes_differ_keeps_them_apart() {
    // The second lane takes its operands the other way around, which
    // matters to a difference.
    let ir = "define { double, double } @simd_F64x2_odd(double %a, double %b) alwaysinline {
  %x = fsub double %a, %b
  %y = fmul double %b, %a
  %s = insertvalue { double, double } poison, double %x, 0
  %t = insertvalue { double, double } %s, double %y, 1
  ret { double, double } %t
}
";
    let (_, ir) = joined(ir);
    assert!(
        ir.contains("fsub double") && ir.contains("fmul double"),
        "{ir}"
    );
    assert!(!ir.contains("<2 x double>"), "{ir}");
}

#[test]
fn a_function_that_is_no_lane_method_stays_as_it_is() {
    let (any, ir) = joined(&method("geometry_Pair", 2, "  %v# = fadd double %l#, %r#"));
    assert!(!any);
    assert!(!ir.contains("<2 x double>"), "{ir}");
}

/// A loop that adds what it loads to a total of `lanes` lanes `rounds`
/// times with the method `name`, and returns the total's first lane.
fn total_loop(name: &str, lanes: usize) -> String {
    let doubles = vec!["double"; lanes].join(", ");
    let mut text = "define double @total(ptr %from, i64 %rounds) {\nentry:\n  br label %loop\nloop:\n  %i = phi i64 [ 0, %entry ], [ %next, %loop ]\n".to_string();
    for lane in 0..lanes {
        text += &format!("  %t{lane} = phi double [ 0.0, %entry ], [ %n{lane}, %loop ]\n");
    }
    text += "  %x = load double, ptr %from\n";
    let args = (0..lanes)
        .map(|lane| format!("double %t{lane}"))
        .chain((0..lanes).map(|_| "double %x".to_string()))
        .collect::<Vec<_>>()
        .join(", ");
    text += &format!("  %sum = call {{ {doubles} }} @{name}({args})\n");
    for lane in 0..lanes {
        text += &format!("  %n{lane} = extractvalue {{ {doubles} }} %sum, {lane}\n");
    }
    text + "  %next = add i64 %i, 1\n  %more = icmp slt i64 %next, %rounds\n  br i1 %more, label %loop, label %done\ndone:\n  ret double %n0\n}\n"
}

#[test]
fn a_loop_carries_its_total_as_one_vector() {
    let ir = method("simd_F64x4", 4, "  %v# = fadd double %l#, %r#")
        + &total_loop("simd_F64x4_method", 4);
    let (_, ir) = joined(&ir);
    assert!(ir.contains("phi <4 x double>"), "{ir}");
}

#[test]
fn a_loop_carries_a_total_of_float32_as_floats() {
    let ir = method("simd_F32x8", 8, SUM_OF_F32) + &total_loop("simd_F32x8_method", 8);
    let (_, ir) = joined(&ir);
    assert!(ir.contains("phi <8 x float>"), "{ir}");
    assert!(!ir.contains("phi <8 x double>"), "{ir}");
}
