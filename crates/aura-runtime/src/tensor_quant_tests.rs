//! Tests of packed matrices and of GGUF files.

use super::*;
use tensor_quant::{Format, Layout};

const FORMATS: [Format; 5] = [
    Format::Q4_0,
    Format::Q8_0,
    Format::Q4K,
    Format::Q5K,
    Format::Q6K,
];

/// The same pseudorandom bytes the reference script makes.
fn noise(count: usize) -> Vec<u8> {
    let mut state = 12345_u64;
    (0..count)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 56) as u8
        })
        .collect()
}

/// The blocks of a file for a `rows` by `inner` matrix: noise, with the
/// halves kept finite.
fn blocks(format: Format, rows: usize, inner: usize) -> Vec<u8> {
    let layout = Layout::new(format, rows, inner).unwrap();
    let mut bytes = noise(layout.file_bytes());
    let halves: &[usize] = match format {
        Format::Q4_0 | Format::Q8_0 => &[1],
        Format::Q4K | Format::Q5K => &[1, 3],
        Format::Q6K => &[209],
    };
    for block in bytes.chunks_exact_mut(format.file_block().1) {
        for &at in halves {
            // A step below two, so that sums of products stay small.
            block[at] &= 0xBF;
        }
    }
    bytes
}

fn hash(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A matrix of `format`, as the words of a tensor and its numbers.
fn matrix(format: Format, rows: usize, inner: usize, device: TensorDevice) -> (Value, [i64; 3]) {
    let layout = Layout::new(format, rows, inner).unwrap();
    let words = layout.pack(&blocks(format, rows, inner)).unwrap();
    let words = place_words(device, words).unwrap();
    (words, [format as i64, rows as i64, inner as i64])
}

fn wave(count: usize) -> Vec<f32> {
    (0..count)
        .map(|index| ((index * 37) % 101) as f32 / 50.0 - 1.0)
        .collect()
}

fn unpacked(words: &Value, [format, rows, inner]: [i64; 3], dtype: i64) -> Value {
    node_op(words, 30, &[format, rows, inner, dtype]).unwrap()
}

#[test]
fn packed_elements_are_the_ones_llama_cpp_reads() {
    // The hashes are of the elements that `gguf`, the Python package of
    // llama.cpp, gives for the same bytes.
    let expected = [
        0xb190_24c4_dcbc_621a,
        0x9cd0_5828_35b8_caed,
        0x02c3_8688_db30_8a02,
        0xbcd7_ff5b_a7dc_a2c7,
        0xbc76_6350_c832_22e1,
    ];
    for (format, expected) in FORMATS.into_iter().zip(expected) {
        let layout = Layout::new(format, 3, 512).unwrap();
        let words = layout.pack(&blocks(format, 3, 512)).unwrap();
        let elements = layout.unpack(&words).unwrap();
        let hash = hash(elements.iter().flat_map(|element| element.to_le_bytes()));
        assert_eq!(hash, expected, "{}", format.name());
    }
}

#[test]
fn rounding_to_a_packed_format_gives_the_blocks_llama_cpp_gives() {
    let elements: Vec<f32> = noise(4 * 128 * 2)
        .chunks_exact(2)
        .map(|pair| f32::from(u16::from_le_bytes([pair[0], pair[1]])) / 7000.0 - 4.5)
        .collect();
    for (format, expected) in [
        (Format::Q8_0, 0x74d5_0e1c_bfa5_d4e7),
        (Format::Q4_0, 0x5183_ec08_f22b_0d12),
    ] {
        let blocks = tensor_quant::quantize(format, &elements).unwrap();
        assert_eq!(hash(blocks), expected, "{}", format.name());
    }
    assert_eq!(
        tensor_quant::quantize(Format::Q8_0, &[0.0; 32]).unwrap(),
        [0; 34]
    );
    assert!(tensor_quant::quantize(Format::Q4K, &elements).is_err());
    assert!(tensor_quant::quantize(Format::Q8_0, &[f32::NAN; 32]).is_err());
}

#[test]
fn a_packed_matrix_multiplies_like_the_floats_it_stands_for() {
    let cpu = TensorDevice::Cpu;
    for format in FORMATS {
        let (words, numbers) = matrix(format, 6, 512, cpu);
        let whole = unpacked(&words, numbers, 2);
        assert_eq!(node(&whole).shape(), [6, 512]);
        let x = tensor(float32(&wave(2 * 3 * 512), &[2, 3, 512]), cpu);
        let product = pair_op(&x, &words, 6, &numbers).unwrap();
        assert_eq!(node(&product).shape(), [2, 3, 6]);
        let expected = matmul(&x, &permute(&whole, &[1, 0]).unwrap()).unwrap();
        close_products(format.name(), &array(&product), &array(&expected), 2);

        let picks = tensor(int64(&[5, 0, 5], &[3]), cpu);
        let [format, rows, inner] = numbers;
        let rows_of = pair_op(&picks, &words, 7, &[format, rows, inner, 2]).unwrap();
        assert_eq!(
            array(&rows_of),
            array(&pair_op(&whole, &picks, 1, &[0]).unwrap())
        );
        for narrow in [Narrow::Half, Narrow::Brain] {
            let rounded = unpacked(&words, numbers, narrow.code());
            assert_eq!(node(&rounded).narrow(), Some(narrow));
        }
    }
}

/// Products differ in the order their terms are added, and a long one in
/// the rounding of the matrix it unpacks, so they agree to a share of the
/// largest: a few steps of `dtype`.
fn close_products(name: &str, found: &ArrayValue, expected: &ArrayValue, dtype: i64) {
    let share = match dtype {
        BRAIN_DTYPE => 2.0e-2,
        HALF_DTYPE => 3.0e-3,
        _ => 1.0e-5,
    };
    assert_eq!(found.shape, expected.shape, "{name}: shape");
    let largest = floats(expected)
        .iter()
        .fold(1.0e-6_f64, |largest, value| largest.max(value.abs()));
    for (index, (found, expected)) in floats(found).iter().zip(floats(expected)).enumerate() {
        assert!(
            (found - expected).abs() <= largest * share,
            "{name}: element {index} is {found}, expected {expected}"
        );
    }
}

/// The dtypes a packed matrix multiplies and gives.
const FLOATS: [i64; 3] = [2, HALF_DTYPE, BRAIN_DTYPE];

/// The expressions the kernels are checked on: products of one token,
/// of a few, of more than a tile and of enough to unpack the matrix, the
/// rows of a few indices, and the whole matrix.
fn expressions(format: Format, device: TensorDevice, dtype: i64) -> Vec<(String, Value)> {
    let (words, numbers) = matrix(format, 7, 512, device);
    let [code, rows, inner] = numbers;
    let mut all = Vec::new();
    for tokens in [1, 3, 8, 19, 70] {
        // Small enough that a product fits a half.
        let elements: Vec<f32> = wave(tokens * 512).iter().map(|x| x / 256.0).collect();
        let mut x = tensor(float32(&elements, &[tokens, 512]), device);
        if dtype != 2 {
            x = host_tensor_cast(vec![x, int(dtype)], None).unwrap();
        }
        let product = pair_op(&x, &words, 6, &numbers).unwrap();
        all.push((format!("{} times {tokens}", format.name()), product));
    }
    let picks = tensor(int64(&[6, 0, 3, 6], &[2, 2]), device);
    let picked = pair_op(&picks, &words, 7, &[code, rows, inner, dtype]).unwrap();
    all.push((format!("rows of {}", format.name()), picked));
    all.push((
        format!("elements of {}", format.name()),
        unpacked(&words, numbers, dtype),
    ));
    // A matrix small enough to be copied with other operands.
    let (words, numbers) = matrix(format, 2, 256, device);
    let x = tensor(float32(&wave(256), &[1, 256]), device);
    all.push((
        format!("small {}", format.name()),
        pair_op(&x, &words, 6, &numbers).unwrap(),
    ));
    all
}

#[test]
fn the_kernels_of_packed_matrices_compute_what_the_cpu_computes() {
    let checks: Vec<(usize, Format, i64)> = FORMATS
        .into_iter()
        .flat_map(|format| FLOATS.map(|dtype| (format, dtype)))
        .enumerate()
        .map(|(at, (format, dtype))| (at, format, dtype))
        .collect();
    // Each check compiles its own kernels, so they run side by side.
    std::thread::scope(|scope| {
        for (at, format, dtype) in checks {
            scope.spawn(move || {
                deferred(|| {
                    let all = expressions(format, TensorDevice::Cpu, dtype);
                    let roots: Vec<&TensorValue> =
                        all.iter().map(|(_, value)| node(value)).collect();
                    let (plan, storage) = Plan::collect_all(&roots);
                    let Some(found) = generated_kernels::run_all(&plan, &storage, 7000 + at) else {
                        eprintln!("SKIPPED: this machine has no C++ compiler");
                        return;
                    };
                    for ((name, waiting), found) in all.iter().zip(&found) {
                        if name.starts_with("rows") || name.starts_with("elements") {
                            assert_eq!(found, &array(waiting), "{name}");
                        } else {
                            close_products(name, found, &array(waiting), dtype);
                        }
                    }
                });
            });
        }
    });
}

#[test]
fn packed_matrices_on_the_gpu_compute_what_the_cpu_computes() {
    for device in gpus() {
        for format in FORMATS {
            for dtype in FLOATS {
                let gpu = expressions(format, device, dtype);
                let cpu = expressions(format, TensorDevice::Cpu, dtype);
                for ((name, gpu), (_, cpu)) in gpu.iter().zip(&cpu) {
                    close_products(name, &array(gpu), &array(cpu), dtype);
                }
            }
        }
        println!("RAN: packed matrices on the {} device", device.name());
    }
}

#[test]
fn misuse_of_a_packed_matrix_is_reported() {
    let cpu = TensorDevice::Cpu;
    assert!(Layout::new(Format::Q4K, 2, 128).is_err());
    assert!(Layout::new(Format::Q8_0, 0, 32).is_err());
    assert!(Layout::new(Format::Q8_0, usize::MAX / 32, 32).is_err());
    assert!(Layout::new(Format::Q8_0, 1, 32)
        .unwrap()
        .pack(&[0; 33])
        .is_err());
    assert_eq!(Format::from_code(10), None);

    let (words, numbers) = matrix(Format::Q8_0, 2, 64, cpu);
    let short = tensor(float32(&wave(32), &[1, 32]), cpu);
    assert!(pair_op(&short, &words, 6, &numbers).is_err());
    let counts = tensor(int64(&[1; 64], &[1, 64]), cpu);
    assert!(pair_op(&counts, &words, 6, &numbers).is_err());
    let x = tensor(float32(&wave(64), &[1, 64]), cpu);
    for wrong in [[8, 3, 64], [2, 2, 64], [99, 2, 64], [8, -2, 64], [8, 2, 60]] {
        assert!(pair_op(&x, &words, 6, &wrong).is_err(), "{wrong:?}");
    }
    let [format, rows, inner] = numbers;
    let picks = |index: i64| tensor(int64(&[index], &[1]), cpu);
    for index in [-1, 2] {
        assert!(pair_op(&picks(index), &words, 7, &[format, rows, inner, 2]).is_err());
    }
    let small = host_tensor_cast(vec![picks(1), int(0)], None).unwrap();
    assert!(pair_op(&small, &words, 7, &[format, rows, inner, 2]).is_ok());
    assert!(pair_op(&x, &words, 7, &[format, rows, inner, 2]).is_err());
    // A packed matrix gives floats of 32 bits or fewer.
    assert!(node_op(&words, 30, &[format, rows, inner, 3]).is_err());

    // Rounding takes a float matrix of whole blocks.
    let flat = tensor(float32(&wave(64), &[2, 32]), cpu);
    let packed = node_op(&flat, 31, &[8]).unwrap();
    let back = array(&unpacked(&packed, [8, 2, 32], 2));
    for (found, expected) in floats(&back).iter().zip(wave(64)) {
        assert!((found - f64::from(expected)).abs() < 0.005);
    }
    assert!(node_op(&flat, 31, &[12]).is_err());
    assert!(node_op(&flat, 31, &[99]).is_err());
    assert!(node_op(&short, 31, &[8]).is_ok());
    assert!(node_op(&counts, 31, &[8]).is_err());
    assert!(node_op(&tensor(float32(&wave(32), &[32]), cpu), 31, &[8]).is_err());
}

#[test]
fn a_gradient_through_a_packed_matrix_is_refused() {
    let cpu = TensorDevice::Cpu;
    let (words, numbers) = matrix(Format::Q8_0, 2, 64, cpu);
    let x = node_op(&tensor(float32(&wave(64), &[1, 64]), cpu), 4, &[]).unwrap();
    let total = reduce(&pair_op(&x, &words, 6, &numbers).unwrap(), 0, None).unwrap();
    let error = pair_op(&total, &x, 3, &[]).unwrap_err();
    assert!(
        error.message.contains("has no gradient"),
        "{}",
        error.message
    );
}

/// A GGUF file in the making.
#[derive(Clone, Default)]
struct File {
    entries: Vec<u8>,
    entry_count: u64,
    tensors: Vec<u8>,
    tensor_count: u64,
    data: Vec<u8>,
}

impl File {
    fn named(out: &mut Vec<u8>, name: &[u8]) {
        out.extend((name.len() as u64).to_le_bytes());
        out.extend(name);
    }

    fn entry(&mut self, name: &str, kind: u32, value: &[u8]) -> &mut Self {
        Self::named(&mut self.entries, name.as_bytes());
        self.entries.extend(kind.to_le_bytes());
        self.entries.extend(value);
        self.entry_count += 1;
        self
    }

    /// A tensor whose axes are given slowest first.
    fn tensor(&mut self, name: &str, shape: &[u64], kind: u32, bytes: &[u8]) -> &mut Self {
        Self::named(&mut self.tensors, name.as_bytes());
        self.tensors.extend((shape.len() as u32).to_le_bytes());
        for axis in shape.iter().rev() {
            self.tensors.extend(axis.to_le_bytes());
        }
        self.tensors.extend(kind.to_le_bytes());
        self.data.resize(self.data.len().next_multiple_of(32), 0);
        self.tensors.extend((self.data.len() as u64).to_le_bytes());
        self.data.extend(bytes);
        self.tensor_count += 1;
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3_u32.to_le_bytes());
        out.extend(self.tensor_count.to_le_bytes());
        out.extend(self.entry_count.to_le_bytes());
        out.extend(&self.entries);
        out.extend(&self.tensors);
        out.resize(out.len().next_multiple_of(32), 0);
        out.extend(&self.data);
        out
    }
}

fn list(kind: u32, count: u64, values: &[u8]) -> Vec<u8> {
    let mut out = kind.to_le_bytes().to_vec();
    out.extend(count.to_le_bytes());
    out.extend(values);
    out
}

fn sample() -> File {
    let mut file = File::default();
    let mut texts = Vec::new();
    File::named(&mut texts, b"a");
    File::named(&mut texts, "\u{e9}".as_bytes());
    let mut one = Vec::new();
    File::named(&mut one, b"qwen3");
    let mut broken = Vec::new();
    File::named(&mut broken, &[0xFF]);
    let nested = list(9, 1, &list(4, 1, &[1, 0, 0, 0]));
    file.entry("general.architecture", 8, &one)
        .entry("u8", 0, &[200])
        .entry("i8", 1, &[200])
        .entry("u16", 2, &60000_u16.to_le_bytes())
        .entry("i16", 3, &(-5_i16).to_le_bytes())
        .entry("u32", 4, &4_000_000_000_u32.to_le_bytes())
        .entry("i32", 5, &(-7_i32).to_le_bytes())
        .entry("f32", 6, &1.5_f32.to_le_bytes())
        .entry("flag", 7, &[1])
        .entry("u64", 10, &9_u64.to_le_bytes())
        .entry("huge", 10, &u64::MAX.to_le_bytes())
        .entry("i64", 11, &(-9_i64).to_le_bytes())
        .entry("f64", 12, &2.5_f64.to_le_bytes())
        .entry("texts", 9, &list(8, 2, &texts))
        .entry("ints", 9, &list(5, 2, &[1, 0, 0, 0, 2, 0, 0, 0]))
        .entry("nested", 9, &nested)
        .entry("broken", 8, &broken)
        .tensor("plain", &[2, 3], 0, &[0; 24])
        .tensor("brain", &[2], 30, &[0x80, 0x3F, 0x00, 0xC0])
        .tensor("ints", &[2], 26, &[1, 0, 0, 0, 2, 0, 0, 0])
        .tensor("scalar", &[], 0, &1.0_f32.to_le_bytes())
        .tensor("unread", &[256], 10, &[0; 84]);
    for format in FORMATS {
        file.tensor(
            format.name(),
            &[3, 512],
            format as u32,
            &blocks(format, 3, 512),
        );
    }
    file
}

/// Writes `bytes` to a file of its own and gives its path.
fn written(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("aura-{}-{name}.gguf", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn listed(value: Value) -> Vec<Value> {
    let Value::Vec(values) = value else {
        panic!("expected a list")
    };
    values
        .elements
        .iter()
        .map(std::borrow::Cow::into_owned)
        .collect()
}

#[test]
fn a_gguf_file_gives_its_tensors_and_values() {
    let path = written("sample", &sample().bytes());
    let place = text(path.to_str().unwrap());
    let names = outcome(host_tensor_weights_names(vec![place.clone()], None).unwrap()).unwrap();
    assert_eq!(listed(names).len(), 10);
    let load = |name: &str, dtype: i64| {
        outcome(
            host_tensor_weights_load(vec![place.clone(), text(name), int(dtype), int(0)], None)
                .unwrap(),
        )
    };
    assert_eq!(node(&load("plain", 2).unwrap()).shape(), [2, 3]);
    assert_eq!(floats(&array(&load("brain", 2).unwrap())), [1.0, -2.0]);
    assert_eq!(places(&array(&load("ints", 1).unwrap())), [1, 2]);
    assert_eq!(node(&load("scalar", 2).unwrap()).shape(), [1]);
    assert!(load("unread", 2).is_err() && load("missing", 2).is_err());

    let packed = |name: &str| {
        outcome(host_tensor_weights_packed(vec![place.clone(), text(name), int(0)], None).unwrap())
    };
    let layout = |name: &str| {
        outcome(host_tensor_weights_layout(vec![place.clone(), text(name)], None).unwrap())
    };
    for format in FORMATS {
        let words = packed(format.name()).unwrap();
        let numbers = listed(layout(format.name()).unwrap());
        assert_eq!(numbers, [int(format as i64), int(3), int(512)]);
        // The same matrix as floats.
        assert_eq!(
            array(&load(format.name(), 2).unwrap()),
            array(&unpacked(&words, [format as i64, 3, 512], 2))
        );
    }
    for name in ["plain", "unread", "missing"] {
        assert!(packed(name).is_err() && layout(name).is_err(), "{name}");
    }

    type Reader = fn(Vec<Value>, Option<&[String]>) -> Result<Value>;
    let value = |read: Reader, key: &str| {
        outcome(read(vec![place.clone(), text(key)], None).unwrap()).map(listed)
    };
    for (key, expected) in [
        ("u8", vec![200]),
        ("i8", vec![-56]),
        ("u16", vec![60000]),
        ("i16", vec![-5]),
        ("u32", vec![4_000_000_000]),
        ("i32", vec![-7]),
        ("flag", vec![1]),
        ("u64", vec![9]),
        ("i64", vec![-9]),
        ("ints", vec![1, 2]),
    ] {
        let expected: Vec<Value> = expected.into_iter().map(int).collect();
        assert_eq!(
            value(host_tensor_gguf_ints, key).unwrap(),
            expected,
            "{key}"
        );
    }
    assert_eq!(
        value(host_tensor_gguf_floats, "f32").unwrap(),
        [Value::Float(1.5)]
    );
    assert_eq!(
        value(host_tensor_gguf_floats, "f64").unwrap(),
        [Value::Float(2.5)]
    );
    assert_eq!(
        value(host_tensor_gguf_strings, "texts").unwrap(),
        [text("a"), text("\u{e9}")]
    );
    for key in ["huge", "nested", "broken", "f32", "missing"] {
        assert!(value(host_tensor_gguf_ints, key).is_err(), "{key}");
    }
    assert!(value(host_tensor_gguf_floats, "ints").is_err());
    assert!(value(host_tensor_gguf_strings, "ints").is_err());

    // A file that changed is read again.
    let mut other = File::default();
    other.tensor("only", &[1], 0, &[0; 4]);
    std::fs::write(&path, other.bytes()).unwrap();
    let names = outcome(host_tensor_weights_names(vec![place], None).unwrap()).unwrap();
    assert_eq!(listed(names), [text("only")]);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_damaged_gguf_file_is_refused() {
    let whole = sample().bytes();
    let read = |name: &str, bytes: &[u8]| {
        let path = written(name, bytes);
        let outcome = tensor_gguf::open(path.to_str().unwrap()).map(|_| ());
        std::fs::remove_file(path).unwrap();
        outcome
    };
    read("whole", &whole).unwrap();
    // Cut anywhere, the file is refused and never read past its end.
    for length in (0..whole.len()).step_by(41) {
        assert!(read("cut", &whole[..length]).is_err(), "{length} bytes");
    }
    let changed = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = whole.clone();
        change(&mut bytes);
        read("changed", &bytes)
    };
    assert!(changed(&|bytes| bytes[4] = 1)
        .unwrap_err()
        .contains("version 1"));
    assert!(changed(&|bytes| bytes[15] = 0xFF).is_err());
    assert!(changed(&|bytes| bytes[23] = 0xFF).is_err());

    let refused = |build: &dyn Fn(&mut File)| {
        let mut file = File::default();
        build(&mut file);
        read("built", &file.bytes()).unwrap_err()
    };
    let aligned = |value: u32| {
        refused(&|file| {
            file.entry("general.alignment", 4, &value.to_le_bytes());
        })
    };
    assert!(aligned(0).contains("power of two") && aligned(24).contains("power of two"));
    assert!(refused(&|file| {
        file.entry("general.alignment", 6, &[0; 4]);
    })
    .contains("power of two"));
    assert!(refused(&|file| {
        file.entry("a", 0, &[1]).entry("a", 0, &[1]);
    })
    .contains("two values"));
    assert!(refused(&|file| {
        file.entry("a", 77, &[1]);
    })
    .contains("unknown type"));
    assert!(refused(&|file| {
        let mut value = list(0, 1, &[1]);
        for _ in 0..6 {
            value = list(9, 1, &value);
        }
        file.entry("a", 9, &value);
    })
    .contains("too deeply"));
    let two = |file: &mut File| {
        file.tensor("t", &[1], 0, &[0; 4])
            .tensor("t", &[1], 0, &[0; 4]);
    };
    assert!(refused(&two).contains("two tensors"));
    // Too many axes, a row that is not whole blocks, a size that wraps,
    // and elements past the end.
    for (shape, kind) in [
        (&[1_u64, 1, 1, 1, 1][..], 0),
        (&[1, 100], 12),
        (&[1 << 62, 1 << 62], 0),
        (&[1 << 40], 0),
    ] {
        let error = refused(&|file| {
            file.tensor("t", shape, kind, &[0; 64]);
        });
        assert!(error.contains("describes tensor `t` wrongly"), "{error}");
    }
    assert!(tensor_gguf::open("/no/such/file.gguf").is_err());
}
