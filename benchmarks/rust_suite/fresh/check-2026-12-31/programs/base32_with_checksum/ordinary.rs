// Write byte strings as checked base-32 text, damage some, and read them. See ../../SPEC.md.

const PREFIX: &str = "aura";
const ALPHABET: &str = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const MOD: i64 = 1000000007;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }
}

enum DecodeError {
    MixedCase,
    NoSeparator,
    BadCharacter,
    BadChecksum,
    BadPadding,
}

struct Decoded {
    prefix: String,
    payload: Vec<u8>,
}

fn polymod(values: &[i64]) -> i64 {
    let generator = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
    let mut check = 1;
    for value in values {
        let top = check >> 25;
        check = (check & 0x1ffffff) << 5 ^ value;
        for i in 0..5 {
            if top >> i & 1 == 1 {
                check ^= generator[i];
            }
        }
    }
    check
}

fn expand_prefix(prefix: &str) -> Vec<i64> {
    let mut values = Vec::new();
    for byte in prefix.bytes() {
        values.push(byte as i64 >> 5);
    }
    values.push(0);
    for byte in prefix.bytes() {
        values.push(byte as i64 & 31);
    }
    values
}

fn make_checksum(prefix: &str, data: &[i64]) -> Vec<i64> {
    let mut values = expand_prefix(prefix);
    values.extend_from_slice(data);
    values.extend([0; 6]);
    let check = polymod(&values) ^ 1;
    (0..6).map(|i| check >> (5 * (5 - i)) & 31).collect()
}

fn convert_bits(data: &[i64], from_bits: i64, to_bits: i64, pad: bool) -> Result<Vec<i64>, DecodeError> {
    let mut waiting = 0;
    let mut bits = 0;
    let mut result = Vec::new();
    let limit = (1 << to_bits) - 1;
    for value in data {
        waiting = (waiting << from_bits | value) & 0xfff;
        bits += from_bits;
        while bits >= to_bits {
            bits -= to_bits;
            result.push(waiting >> bits & limit);
        }
    }
    if pad {
        if bits > 0 {
            result.push(waiting << (to_bits - bits) & limit);
        }
    } else if bits >= from_bits || waiting << (to_bits - bits) & limit != 0 {
        return Err(DecodeError::BadPadding);
    }
    Ok(result)
}

fn encode(prefix: &str, payload: &[u8]) -> Result<String, DecodeError> {
    let bytes: Vec<i64> = payload.iter().map(|byte| *byte as i64).collect();
    let data = convert_bits(&bytes, 8, 5, true)?;
    let checksum = make_checksum(prefix, &data);
    let mut text = format!("{prefix}1");
    for value in data.iter().chain(&checksum) {
        text.push(ALPHABET.as_bytes()[*value as usize] as char);
    }
    Ok(text)
}

fn decode(text: &str) -> Result<Decoded, DecodeError> {
    let lower = text.to_lowercase();
    if lower != text && text.to_uppercase() != text {
        return Err(DecodeError::MixedCase);
    }
    let Some((prefix, body)) = lower.rsplit_once('1') else {
        return Err(DecodeError::NoSeparator);
    };
    if body.len() < 6 {
        return Err(DecodeError::NoSeparator);
    }
    let mut data = Vec::new();
    for letter in body.chars() {
        match ALPHABET.find(letter) {
            Some(value) => data.push(value as i64),
            None => return Err(DecodeError::BadCharacter),
        }
    }
    let mut checked = expand_prefix(prefix);
    checked.extend_from_slice(&data);
    if polymod(&checked) != 1 {
        return Err(DecodeError::BadChecksum);
    }
    let values = convert_bits(&data[..data.len() - 6], 5, 8, false)?;
    Ok(Decoded { prefix: prefix.to_string(), payload: values.iter().map(|value| *value as u8).collect() })
}

fn damage(rng: &mut Rng, text: &str) -> String {
    let place = rng.next() % text.len();
    let replacement = match rng.next() % 3 {
        0 => ALPHABET.as_bytes()[rng.next() % 32] as char,
        1 => 'Q',
        _ => 'b',
    };
    format!("{}{replacement}{}", &text[..place], &text[place + 1..])
}

fn main() {
    let records: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: base32_with_checksum <records>");
    let mut rng = Rng { state: 2273 };
    let mut decoded = 0;
    let mut mixed_case = 0;
    let mut no_separator = 0;
    let mut bad_character = 0;
    let mut bad_checksum = 0;
    let mut bad_padding = 0;
    let mut text_bytes = 0;
    let mut checksum = 0;
    for _ in 0..records {
        let length = 10 + rng.next() % 31;
        let payload: Vec<u8> = (0..length).map(|_| (rng.next() % 256) as u8).collect();
        let Ok(mut text) = encode(PREFIX, &payload) else {
            bad_padding += 1;
            continue;
        };
        if rng.next() % 8 == 0 {
            text = text.to_uppercase();
        }
        if rng.next() % 4 == 0 {
            text = damage(&mut rng, &text);
        }
        text_bytes += text.len();
        match decode(&text) {
            Ok(found) => {
                decoded += 1;
                checksum = (checksum * 31 + found.prefix.len() as i64) % MOD;
                for byte in &found.payload {
                    checksum = (checksum * 31 + *byte as i64) % MOD;
                }
            }
            Err(DecodeError::MixedCase) => mixed_case += 1,
            Err(DecodeError::NoSeparator) => no_separator += 1,
            Err(DecodeError::BadCharacter) => bad_character += 1,
            Err(DecodeError::BadChecksum) => bad_checksum += 1,
            Err(DecodeError::BadPadding) => bad_padding += 1,
        }
    }
    println!(
        "base32_with_checksum records={records} decoded={decoded} mixed_case={mixed_case} no_separator={no_separator} bad_character={bad_character} bad_checksum={bad_checksum} bad_padding={bad_padding} text_bytes={text_bytes} checksum={checksum}"
    );
}
