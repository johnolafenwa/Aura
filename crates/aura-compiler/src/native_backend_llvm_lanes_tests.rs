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

#[test]
fn a_method_chooses_and_takes_roots_on_one_vector() {
    let body = "  %m# = fcmp olt double %l#, %r#
  %c# = select i1 %m#, double %l#, double 3.0
  %q# = call double @llvm.sqrt.f64(double %c#)
  %v# = call double @llvm.fabs.f64(double %q#)";
    let (any, ir) = joined(
        &(method("simd_F64x4", 4, body)
            + "declare double @llvm.sqrt.f64(double)\ndeclare double @llvm.fabs.f64(double)\n"),
    );
    assert!(any);
    for whole in [
        "fcmp olt <4 x double>",
        "select <4 x i1>",
        "@llvm.sqrt.v4f64(<4 x double>",
        "@llvm.fabs.v4f64(<4 x double>",
    ] {
        assert!(ir.contains(whole), "{whole}: {ir}");
    }
    assert!(!ir.contains("select i1"), "{ir}");
}

#[test]
fn an_expression_deeper_than_the_limit_is_joined_up_to_it() {
    let sums = (1..12)
        .map(|step| format!("  %d{step}_# = fadd double %d{}_#, %r#\n", step - 1))
        .collect::<String>();
    let body = format!("  %d0_# = fsub double %l#, %r#\n{sums}  %v# = fmul double %d11_#, %r#");
    let (any, ir) = joined(&method("simd_F64x2", 2, &body));
    assert!(any);
    assert!(ir.contains("fmul <2 x double>"), "{ir}");
    assert!(ir.contains("fsub double"), "{ir}");
}

#[test]
fn a_method_of_another_form_stays_as_it_is() {
    let pair = "{ double, double }";
    for (form, ir) in [
        (
            "one double",
            "define double @simd_F64x2_sum(double %a, double %b) {
  %s = fadd double %a, %b
  ret double %s
}
"
            .to_string(),
        ),
        (
            "two blocks",
            format!(
                "declare void @log()
define {pair} @simd_F64x2_logged(double %a, i1 %say) {{
  br i1 %say, label %yes, label %no
yes:
  call void @log()
  br label %no
no:
  %x = fadd double %a, 1.0
  %s = insertvalue {pair} poison, double %x, 0
  %t = insertvalue {pair} %s, double %x, 1
  ret {pair} %t
}}
"
            ),
        ),
        (
            "no result",
            format!(
                "declare void @stop()
define {pair} @simd_F64x2_stop() {{
  call void @stop()
  unreachable
}}
"
            ),
        ),
        (
            "the result of a call",
            format!(
                "declare {pair} @other()
define {pair} @simd_F64x2_other() {{
  %r = call {pair} @other()
  ret {pair} %r
}}
"
            ),
        ),
    ] {
        let (any, ir) = joined(&ir);
        assert!(!any, "{form}: {ir}");
        assert!(!ir.contains("<2 x double>"), "{form}: {ir}");
    }
}

#[test]
fn lanes_taken_from_a_vector_out_of_order_are_gathered_again() {
    let method = |first: usize, second: usize| {
        format!(
            "define {{ double, double }} @simd_F64x2_from(ptr %p) {{
  %whole = load <2 x double>, ptr %p
  %a = extractelement <2 x double> %whole, i32 {first}
  %b = extractelement <2 x double> %whole, i32 {second}
  %x = fadd double %a, 1.0
  %y = fadd double %b, 1.0
  %s = insertvalue {{ double, double }} poison, double %x, 0
  %t = insertvalue {{ double, double }} %s, double %y, 1
  ret {{ double, double }} %t
}}
"
        )
    };
    let (_, ordered) = joined(&method(0, 1));
    assert!(ordered.contains("fadd <2 x double> %whole"), "{ordered}");
    let (any, swapped) = joined(&method(1, 0));
    assert!(any);
    assert!(swapped.contains("fadd <2 x double>"), "{swapped}");
    // The first result is still the sum with the second lane.
    let first = swapped
        .lines()
        .find(|line| line.contains("insertvalue") && line.ends_with(", 0"))
        .and_then(|line| line.split("double ").nth(2))
        .and_then(|value| value.split(',').next())
        .expect("the first field should be set");
    assert!(
        swapped.lines().any(|line| {
            line.contains(&format!("{first} = extractelement")) && line.ends_with("i64 1")
        }),
        "{first}: {swapped}"
    );
}

#[test]
fn a_vector_that_is_not_all_gathered_lanes_stays_as_it_is() {
    for (ty, before) in [("<3 x double>", "poison"), ("<2 x double>", "%old")] {
        let count = if before == "poison" { 3 } else { 1 };
        let mut ir = format!(
            "define {ty} @part(ptr %p, i1 %c, double %a, double %b) {{
entry:
  %old = load {ty}, ptr %p
  br i1 %c, label %left, label %join
left:
  store double %a, ptr %p
  br label %join
join:
  %x = phi double [ %a, %entry ], [ %b, %left ]
"
        );
        let mut from = before.to_string();
        for lane in 0..count {
            ir += &format!("  %v{lane} = insertelement {ty} {from}, double %x, i32 {lane}\n");
            from = format!("%v{lane}");
        }
        ir += &format!("  ret {ty} {from}\n}}\n");
        let (any, ir) = joined(&ir);
        assert!(!any);
        assert!(ir.contains("phi double"), "{ir}");
        assert!(!ir.contains("%lanes"), "{ir}");
    }
}

#[test]
fn a_block_that_arrives_twice_hands_on_one_vector() {
    let ir = "define <2 x double> @pick(i64 %n, double %a, double %b, ptr %p) {
entry:
  switch i64 %n, label %other [
    i64 1, label %join
    i64 7, label %join
  ]
other:
  store double %a, ptr %p
  br label %join
join:
  %x = phi double [ %a, %entry ], [ %a, %entry ], [ %b, %other ]
  %y = phi double [ %b, %entry ], [ %b, %entry ], [ %a, %other ]
  %v = insertelement <2 x double> poison, double %x, i32 0
  %w = insertelement <2 x double> %v, double %y, i32 1
  ret <2 x double> %w
}
";
    let (_, ir) = joined(ir);
    assert!(
        ir.contains("%lanes = phi <2 x double> [ %1, %entry ], [ %1, %entry ], [ %3, %other ]"),
        "{ir}"
    );
    assert!(ir.contains("ret <2 x double> %lanes"), "{ir}");
}

#[test]
fn a_choice_by_two_comparisons_keeps_its_lanes_apart() {
    let body = "  %m# = fcmp olt double %l#, 3.0
  %n# = fcmp olt double %r#, 3.0
  %b# = select i1 %m#, i1 %n#, i1 false
  %c# = select i1 %b#, double %l#, double %r#
  %v# = fadd double %c#, %r#";
    let (any, ir) = joined(&method("simd_F64x2", 2, body));
    assert!(any);
    assert!(ir.contains("fadd <2 x double>"), "{ir}");
    assert!(!ir.contains("fcmp olt <2 x double>"), "{ir}");
}

#[test]
fn lanes_taken_from_two_vectors_are_gathered_from_both() {
    let (any, ir) = joined(
        "define { double, double } @simd_F64x2_either(ptr %p, ptr %q) {
  %one = load <2 x double>, ptr %p
  %two = load <2 x double>, ptr %q
  %a = extractelement <2 x double> %one, i32 0
  %b = extractelement <2 x double> %two, i32 1
  %x = fadd double %a, 1.0
  %y = fadd double %b, 1.0
  %s = insertvalue { double, double } poison, double %x, 0
  %t = insertvalue { double, double } %s, double %y, 1
  ret { double, double } %t
}
",
    );
    assert!(any);
    assert!(ir.contains("fadd <2 x double>"), "{ir}");
    for whole in ["%one", "%two"] {
        assert!(!ir.contains(&format!("fadd <2 x double> {whole}")), "{ir}");
        assert!(ir.matches(whole).count() > 1, "{ir}");
    }
}
