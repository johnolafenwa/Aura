//! Tests of the Metal kernels on any machine: the text the Metal device
//! compiles is compiled as C++, with a harness that runs the threads of a
//! group as coroutines, and checked against the kernels of the CUDA
//! device and the CPU kernels.
//!
//! Every test that runs a plan's CUDA kernels on the CPU runs its Metal
//! kernels too. On a Mac the GPU runs them, so no harness is needed.

use super::generated_kernels::keep;
#[cfg(target_os = "linux")]
use super::generated_kernels::{build, filled_buffers, function, outputs_of};
use super::*;
use tensor_codegen::tensor_metal_codegen::{self, MetalProgram};
use tensor_codegen::Action;
#[cfg(target_os = "linux")]
use tensor_codegen::BLOCK_THREADS;

#[cfg(target_os = "linux")]
const HARNESS: &str = include_str!("tensor_metal_harness.h");

/// Whether the Metal device has every dtype of `plan`.
fn has_dtypes(plan: &Plan) -> bool {
    !plan.slots.iter().any(|slot| match slot {
        Slot::Leaf { dtype, .. } | Slot::Step { dtype, .. } => *dtype == ArrayDType::Float64 as i64,
    })
}

/// The outputs of `plan` by its Metal kernels, on a second thread while
/// the caller runs the others, or `None` for a plan the device does not
/// run or a machine with no C++ compiler.
pub(super) fn run_beside(plan: &Plan, leaves: &[Storage], tag: usize) -> Option<Vec<ArrayValue>> {
    if !has_dtypes(plan) {
        assert!(tensor_metal_codegen::generate(plan).is_err());
        return None;
    }
    run(
        plan,
        leaves,
        &tensor_metal_codegen::generate(plan).unwrap(),
        tag,
    )
}

/// Keeps the text of `metal` where a check outside this program can read
/// it.
fn keep_text(metal: &MetalProgram, tag: usize) -> String {
    let mut source = String::new();
    for kernel in &metal.kernels {
        source.push_str(&kernel.source);
    }
    keep(
        &format!("{}{source}", tensor_metal_codegen::prologue()),
        &format!("{tag}.metal"),
    );
    source
}

/// Runs the kernels on the GPU of this machine.
#[cfg(target_os = "macos")]
fn run(
    plan: &Plan,
    leaves: &[Storage],
    metal: &MetalProgram,
    tag: usize,
) -> Option<Vec<ArrayValue>> {
    keep_text(metal, tag);
    if !TensorDevice::Metal.is_available() || !tensor_metal::has_kernels() {
        eprintln!("SKIPPED: this machine has no GPU that runs the kernels");
        return None;
    }
    let outputs = tensor_metal::run_kernels(plan, leaves, &vec![false; leaves.len()])
        .unwrap()
        .expect("the kernels cover the plan");
    Some(
        plan.outputs
            .iter()
            .zip(outputs)
            .map(|(&output, storage)| {
                let (Slot::Leaf { dtype, shape } | Slot::Step { dtype, shape, .. }) =
                    &plan.slots[output];
                storage.to_host(*dtype, shape).unwrap()
            })
            .collect(),
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn run(
    _plan: &Plan,
    _leaves: &[Storage],
    metal: &MetalProgram,
    tag: usize,
) -> Option<Vec<ArrayValue>> {
    keep_text(metal, tag);
    None
}

#[cfg(target_os = "linux")]
fn run(
    plan: &Plan,
    leaves: &[Storage],
    metal: &MetalProgram,
    tag: usize,
) -> Option<Vec<ArrayValue>> {
    let source = keep_text(metal, tag);
    let entries: String = metal
        .kernels
        .iter()
        .map(|kernel| format!("AURA_ENTRY({})\n", kernel.name))
        .collect();
    let library = build(
        &format!(
            "{HARNESS}{}{source}{entries}",
            tensor_metal_codegen::HELPERS
        ),
        &format!("metal-{tag}"),
    )?;
    let program = &metal.program;
    let mut buffers = filled_buffers(plan, leaves, program.buffers);
    let finished = tensor_codegen::finished_buffers(program, plan);
    for (index, action) in program.actions.iter().enumerate() {
        for buffer in action.reads() {
            assert!(
                !buffers[buffer].is_empty(),
                "an action reads a buffer no action wrote or an earlier one let go of"
            );
        }
        match action {
            Action::Kernel {
                name,
                output,
                bytes,
                threads,
                inputs,
                clear,
                more,
                onto,
            } => {
                let mut made = match onto {
                    Some(onto) => buffers[onto.buffer].clone(),
                    None => vec![if *clear { 0 } else { 0xAA_u8 }; *bytes],
                };
                for &(other, bytes) in more {
                    buffers[other] = vec![0xAA_u8; bytes];
                }
                let mut pointers = vec![made.as_mut_ptr()];
                for buffer in more.iter().map(|(other, _)| other).chain(inputs) {
                    pointers.push(buffers[*buffer].as_mut_ptr());
                }
                // SAFETY: the harness defines the entry of each kernel with
                // this signature, and there is a buffer for each parameter.
                unsafe {
                    std::mem::transmute::<
                        *mut std::ffi::c_void,
                        unsafe extern "C" fn(*mut *mut u8, u32),
                    >(function(library, &format!("{name}_run")))(
                        pointers.as_mut_ptr(),
                        threads.div_ceil(BLOCK_THREADS) as u32,
                    );
                }
                buffers[*output] = made;
            }
            Action::Alias { output, input } => buffers[*output] = buffers[*input].clone(),
            Action::Matmul { .. } => panic!("a product is a kernel on Metal"),
        }
        for &buffer in &finished[index] {
            buffers[buffer] = Vec::new();
        }
    }
    Some(outputs_of(plan, &buffers))
}

/// Checks the outputs of the Metal kernels of `plan` against `expected`.
/// Sums differ by their order, so floats are compared at the scale of the
/// largest one.
pub(super) fn agree(
    plan: &Plan,
    found: Option<Vec<ArrayValue>>,
    expected: &[ArrayValue],
    tag: usize,
) {
    let Some(found) = found else {
        return;
    };
    for (at, (found, expected)) in found.iter().zip(expected).enumerate() {
        let (Slot::Leaf { dtype, .. } | Slot::Step { dtype, .. }) = &plan.slots[plan.outputs[at]];
        let share = match Narrow::from_code(*dtype) {
            Some(Narrow::Brain) => 1.0 / 64.0,
            Some(Narrow::Half) => 1.0 / 512.0,
            None => 1.0 / 65536.0,
        };
        assert_eq!(found.shape, expected.shape);
        let values = |array: &ArrayValue| -> Vec<Value> {
            (0..array.len())
                .map(|index| array.value_at_flat(index))
                .collect()
        };
        let (found, expected) = (values(found), values(expected));
        let largest = expected
            .iter()
            .fold(1.0e-6_f64, |largest, value| match value {
                Value::Float(value) if value.is_finite() => largest.max(value.abs()),
                _ => largest,
            });
        for (index, (found, expected)) in found.iter().zip(&expected).enumerate() {
            let same = match (found, expected) {
                (Value::Float(found), Value::Float(expected)) => {
                    found == expected
                        || found.is_nan() && expected.is_nan()
                        || (found - expected).abs() <= largest * share
                }
                _ => found == expected,
            };
            assert!(
                same,
                "plan {tag}, output {at}, element {index}: {found:?} by the Metal kernels, {expected:?} by the CUDA ones"
            );
        }
    }
}

/// Checks `waiting` by its Metal kernels against the CPU device.
fn check(name: &str, waiting: &Value, tag: usize) -> Option<MetalProgram> {
    let (plan, storage) = Plan::collect(node(waiting));
    let metal = tensor_metal_codegen::generate(&plan).unwrap();
    let found = run(&plan, &storage, &metal, tag)?;
    println!("RAN: {name}");
    agree(&plan, Some(found), &[array(waiting)], tag);
    Some(metal)
}

fn waves(count: usize) -> Vec<f32> {
    (0..count)
        .map(|index| ((index * 37 % 101) as f32 - 50.0) / 32.0)
        .collect()
}

#[test]
fn products_of_every_shape_agree_with_the_cpu_device() {
    deferred(|| {
        let cpu = TensorDevice::Cpu;
        let matrix = |rows: usize, columns: usize| {
            tensor(float32(&waves(rows * columns), &[rows, columns]), cpu)
        };
        let mut tag = 8000;
        // Rows below, at and above each size of tile, and an inner size
        // that no run of a thread divides.
        for (rows, inner, columns) in [
            (1, 264, 5),
            (3, 512, 9),
            (4, 40, 7),
            (8, 32, 130),
            (9, 31, 128),
            (17, 70, 65),
            (33, 3, 3),
        ] {
            for swapped in [false, true] {
                let left = matrix(rows, inner);
                let right = if swapped {
                    permute(&matrix(columns, inner), &[]).unwrap()
                } else {
                    matrix(inner, columns)
                };
                let product = matmul(&left, &right).unwrap();
                let name = format!("{rows}x{inner} by {inner}x{columns}, swapped: {swapped}");
                if check(&name, &product, tag).is_none() {
                    return;
                }
                tag += 1;
            }
        }
    });
}

#[test]
fn stacks_of_products_find_their_matrices() {
    deferred(|| {
        let cpu = TensorDevice::Cpu;
        let made = |shape: &[usize]| tensor(float32(&waves(shape.iter().product()), shape), cpu);
        // One matrix for a whole stack, a stack for each, and places that
        // follow no rule: each of two matrices meets each of three.
        for (at, (left, right)) in [
            (vec![4, 2, 16], vec![16, 9]),
            (vec![4, 2, 16], vec![4, 16, 9]),
            (vec![2, 1, 5, 16], vec![1, 3, 16, 9]),
        ]
        .into_iter()
        .enumerate()
        {
            let product = matmul(&made(&left), &made(&right)).unwrap();
            check(&format!("{left:?} by {right:?}"), &product, 8100 + at);
        }
    });
}

#[test]
fn equal_layers_share_their_kernels() {
    deferred(|| {
        let cpu = TensorDevice::Cpu;
        let weights = tensor(float32(&waves(64 * 64), &[64, 64]), cpu);
        let mut x = tensor(float32(&waves(3 * 64), &[3, 64]), cpu);
        for _ in 0..5 {
            let product = matmul(&x, &permute(&weights, &[]).unwrap()).unwrap();
            x = unary(&binary(&product, &x, 0).unwrap(), TANH_OPERATION).unwrap();
            x = matmul(&x, &weights).unwrap();
        }
        let Some(metal) = check("five layers", &x, 8200) else {
            return;
        };
        let launches = metal
            .program
            .actions
            .iter()
            .filter(|action| matches!(action, Action::Kernel { .. }))
            .count();
        assert_eq!((launches, metal.kernels.len()), (15, 3));
    });
}

#[test]
fn steps_that_wait_for_nothing_run_side_by_side() {
    deferred(|| {
        let cpu = TensorDevice::Cpu;
        let made = |seed: usize| {
            let values: Vec<f32> = waves(64 * 64).iter().map(|x| x + seed as f32).collect();
            tensor(float32(&values, &[64, 64]), cpu)
        };
        // Two chains of two products, joined at the end. In the order of
        // the plan the second chain would wait for the whole first one.
        let chain = |seed: usize| {
            let first = matmul(&made(seed), &made(seed + 1)).unwrap();
            matmul(&first, &made(seed + 2)).unwrap()
        };
        let joined = binary(&chain(0), &chain(3), 0).unwrap();
        let Some(metal) = check("two chains", &joined, 8201) else {
            return;
        };
        let actions = &metal.program.actions;
        assert_eq!(actions.len(), 5);
        let Action::Kernel { output, .. } = &actions[0] else {
            panic!("a product is a kernel")
        };
        assert!(!actions[1].reads().contains(output));
    });
}

/// Metal's fast `tanh` of a large number is a NaN, and its compiler once
/// dropped a shift from the rounding to `bfloat16`.
#[test]
fn large_numbers_and_brain_floats_keep_their_values() {
    let dialect = tensor_metal_codegen::prologue();
    for function in ["exp", "log", "sin", "cos", "tanh", "sqrt", "pow"] {
        assert!(dialect.contains(&format!("#define {function}f precise::{function}\n")));
    }
    deferred(|| {
        let cpu = TensorDevice::Cpu;
        let values = [200.0, -200.0, 90.0, 3.0, -0.010_559_082, 1.003_906_3, 0.0];
        let x = tensor(float32(&values, &[7]), cpu);
        check("tanh", &unary(&x, TANH_OPERATION).unwrap(), 8300);
        let brain = host_tensor_cast(vec![x, int(Narrow::Brain.code())], None).unwrap();
        check("brain", &binary(&brain, &brain, 0).unwrap(), 8301);
    });
}

#[test]
fn a_plan_metal_cannot_run_is_an_error() {
    deferred(|| {
        let cpu = TensorDevice::Cpu;
        // Scores past the width whose sums fit the counters of a group.
        let scores = tensor(float32(&vec![0.0; (1 << 18) + 1], &[1, (1 << 18) + 1]), cpu);
        let floats = tensor(float32(&[1.0, 0.5], &[1, 2]), cpu);
        let integers = tensor(int64(&[0, 1, 2], &[1, 3]), cpu);
        let inputs = [node(&scores), node(&floats), node(&integers)];
        let picked = operate(Operation::Sample, &inputs).unwrap();
        let (plan, _) = Plan::collect(node(&picked));
        assert!(tensor_metal_codegen::generate(&plan)
            .unwrap_err()
            .message
            .contains("no kernel for so wide a row"));
    });
}

/// The arithmetic the picks of tokens do without 64-bit floats.
#[test]
#[cfg(target_os = "linux")]
fn the_integer_arithmetic_of_a_pick_rounds_as_64_bit_floats_do() {
    let source = format!(
        "{HARNESS}{}extern \"C\" ulong share(ulong total, float part) {{ return aura_share(total, part); }}\n\
         extern \"C\" float part(ulong bits) {{ return aura_part(bits); }}\n\
         extern \"C\" float error(float x) {{ return aura_erf(x); }}\n\
         extern \"C\" float plus(float x) {{ return aura_log1p(x); }}\n",
        tensor_metal_codegen::HELPERS
    );
    let Some(library) = build(&source, "metal-arithmetic") else {
        eprintln!("SKIPPED: this machine has no C++ compiler");
        return;
    };
    type Share = unsafe extern "C" fn(u64, f32) -> u64;
    type Part = unsafe extern "C" fn(u64) -> f32;
    type Single = unsafe extern "C" fn(f32) -> f32;
    // SAFETY: the source above defines each function with its signature.
    let (share, part, error, plus) = unsafe {
        (
            std::mem::transmute::<*mut std::ffi::c_void, Share>(function(library, "share")),
            std::mem::transmute::<*mut std::ffi::c_void, Part>(function(library, "part")),
            std::mem::transmute::<*mut std::ffi::c_void, Single>(function(library, "error")),
            std::mem::transmute::<*mut std::ffi::c_void, Single>(function(library, "plus")),
        )
    };
    let edges = [
        0,
        1,
        2,
        (1 << 52) - 1,
        1 << 52,
        (1 << 52) + 1,
        (1 << 53) - 1,
    ];
    for at in 0..20_000_u64 {
        let bits = tensor_kernels::random_bits(5, at);
        let total = bits >> (6 + bits % 40);
        let fraction = (tensor_kernels::random_bits(6, at) >> 40) as f32 * 0.5_f32.powi(24);
        let fraction = if at % 7 == 0 {
            fraction * 1.0e-9
        } else {
            fraction
        };
        let wanted = (total as f64 * f64::from(fraction)) as u64;
        let random = edges.get(at as usize).copied().unwrap_or(bits >> 11);
        let single = ((random as f64 + 0.5) * f64::powi(0.5, 53)) as f32;
        let x = (fraction - 0.5) * 9.0;
        // SAFETY: the functions take numbers only.
        unsafe {
            assert_eq!(share(total, fraction), wanted, "{total} times {fraction}");
            assert_eq!(part(random), single, "{random}");
            assert!(
                (plus(-fraction) - (-fraction).ln_1p()).abs() <= 4.0e-7 * plus(-fraction).abs()
            );
            assert!((error(x) - libm::erff(x)).abs() <= 2.0e-7, "erf {x}");
        }
    }
}
