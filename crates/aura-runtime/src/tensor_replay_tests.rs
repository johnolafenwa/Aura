//! Tests of the steps a `tensor.Replay` keeps.

use super::*;

fn recorder() -> Value {
    node_op(&tensor(int64(&[0], &[1]), TensorDevice::Cpu), 22, &[]).unwrap()
}

/// Hands `given` to the recorder and asks it to run step `key`.
fn runs(recorder: &Value, given: &[&Value], key: i64) -> bool {
    for one in given {
        node_op(one, 23, &[]).unwrap();
    }
    let known = node_op(recorder, 24, &[key]).unwrap();
    host_tensor_item(vec![known], None).unwrap() == Value::Bool(true)
}

fn record(recorder: &Value, outputs: &[&Value], key: i64) {
    for one in outputs {
        node_op(one, 23, &[]).unwrap();
    }
    node_op(recorder, 25, &[key, 1]).unwrap();
}

fn take(recorder: &Value, dtype: ArrayDType) -> Result<Value> {
    node_op(recorder, 26, &[dtype as i64])
}

const FLOAT: ArrayDType = ArrayDType::Float32;

/// `given * weight + number`, by the recorder: whether it ran the step
/// itself, and the elements.
fn step(
    recorder: &Value,
    given: &[f32],
    weight: &Value,
    number: impl Fn() -> Value,
    between: impl Fn(&Value),
) -> (bool, ArrayValue) {
    let input = tensor(float32(given, &[given.len()]), TensorDevice::Cpu);
    let known = runs(recorder, &[&input], 7);
    if !known {
        let input = take(recorder, FLOAT).unwrap();
        let product = binary(&input, weight, 2).unwrap();
        between(&product);
        record(recorder, &[&binary(&product, &number(), 0).unwrap()], 7);
    }
    let result = take(recorder, FLOAT).unwrap();
    assert!(node(&result).is_ready());
    (known, array(&result))
}

fn number(value: f32) -> Value {
    tensor(float32(&[value], &[1]), TensorDevice::Cpu)
}

#[test]
fn a_step_seen_twice_runs_over_new_elements() {
    deferred(|| {
        let recorder = recorder();
        let weight = tensor(float32(&[2.0, 3.0], &[2]), TensorDevice::Cpu);
        let step = |given: &[f32]| step(&recorder, given, &weight, || number(1.0), |_| ());
        assert_eq!(step(&[1.0, 2.0]), (false, float32(&[3.0, 7.0], &[2])));
        assert_eq!(step(&[4.0, 5.0]), (false, float32(&[9.0, 16.0], &[2])));
        assert_eq!(step(&[6.0, 7.0]), (true, float32(&[13.0, 22.0], &[2])));
        assert_eq!(step(&[0.0, 1.0]), (true, float32(&[1.0, 4.0], &[2])));
    });
}

#[test]
fn a_step_is_not_kept_when_it_may_differ() {
    let weight = tensor(float32(&[2.0, 3.0], &[2]), TensorDevice::Cpu);
    // The CPU device runs each operation at once, so there is no plan.
    let eager = recorder();
    for _ in 0..4 {
        let (known, sum) = step(&eager, &[1.0, 2.0], &weight, || number(1.0), |_| ());
        assert_eq!((known, sum), (false, float32(&[3.0, 7.0], &[2])));
    }
    deferred(|| {
        // Another number each time.
        let recorder_of_numbers = recorder();
        for round in 0..4 {
            let last = round as f32;
            let (known, sum) = step(
                &recorder_of_numbers,
                &[1.0, 2.0],
                &weight,
                || number(last),
                |_| (),
            );
            assert_eq!(
                (known, sum),
                (false, float32(&[2.0 + last, 6.0 + last], &[2]))
            );
        }
        // The program read an element before the end of the step.
        let reader = recorder();
        for _ in 0..4 {
            let read = |product: &Value| drop(array(product));
            assert!(!step(&reader, &[1.0, 2.0], &weight, || number(1.0), read).0);
        }
        // A longer tensor made in the step can hold anything.
        let maker = recorder();
        let made = || tensor(float32(&[1.0, 1.0], &[2]), TensorDevice::Cpu);
        for _ in 0..4 {
            assert!(!step(&maker, &[1.0, 2.0], &weight, made, |_| ()).0);
        }
    });
}

#[test]
fn a_step_takes_tensors_of_its_own_shapes_only() {
    deferred(|| {
        let recorder = recorder();
        let weight = tensor(float32(&[2.0], &[1]), TensorDevice::Cpu);
        let step = |given: &[f32]| step(&recorder, given, &weight, || number(1.0), |_| ());
        step(&[1.0, 2.0]);
        step(&[1.0, 2.0]);
        assert!(step(&[1.0, 2.0]).0);
        assert_eq!(step(&[1.0; 3]), (false, float32(&[3.0; 3], &[3])));
        assert!(!runs(&recorder, &[], 7));
        assert!(!runs(&recorder, &[&number(1.0)], 8));
        assert_eq!(
            array(&take(&recorder, FLOAT).unwrap()),
            float32(&[1.0], &[1])
        );
    });
}

#[test]
fn a_recorder_refuses_what_it_does_not_hold() {
    let recorder = recorder();
    assert_eq!(take(&recorder, FLOAT).unwrap_err().code, "AU4007");
    assert!(!runs(&recorder, &[&number(1.0)], 1));
    assert_eq!(
        take(&recorder, ArrayDType::Int64).unwrap_err().code,
        "AU4007"
    );
    let other = number(1.0);
    assert_eq!(node_op(&other, 24, &[1]).unwrap_err().code, "AU4007");
}
