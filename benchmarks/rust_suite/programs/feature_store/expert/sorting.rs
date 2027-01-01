//! Sorting by the digits of numbers, from the lowest digit on.

const DIGIT: u32 = 11;
const VALUES: usize = 1 << DIGIT;

/// The least number, and the digits that the others need above it.
fn digits(numbers: impl Iterator<Item = i64> + Clone) -> (i64, u32) {
    let least = numbers.clone().min().unwrap_or(0);
    let largest = numbers.max().unwrap_or(0);
    let width = 64 - ((largest - least) as u64).leading_zeros();
    (least, width.div_ceil(DIGIT))
}

/// Sorts items by one digit, and leaves those with the same one in their order.
#[inline(always)]
fn sort_by_digit<T: Copy>(from: &[T], to: &mut [T], digit: impl Fn(T) -> usize) {
    let mut places = [0u32; VALUES];
    for &item in from {
        places[digit(item)] += 1;
    }
    let mut sum = 0;
    for place in &mut places {
        sum += std::mem::replace(place, sum);
    }
    for &item in from {
        let place = &mut places[digit(item)];
        to[*place as usize] = item;
        *place += 1;
    }
}

pub fn sort_numbers(numbers: &mut Vec<i64>) {
    let (least, passes) = digits(numbers.iter().copied());
    if numbers.len() < VALUES || passes > 4 {
        return numbers.sort_unstable();
    }
    let mut other = vec![0; numbers.len()];
    for pass in 0..passes {
        sort_by_digit(numbers, &mut other, |number| {
            ((number - least) as u64 >> (pass * DIGIT)) as usize % VALUES
        });
        std::mem::swap(numbers, &mut other);
    }
}

/// Puts rows in the order of their numbers.
pub fn by_number(numbers: &[i64], mut rows: Vec<u32>) -> Vec<u32> {
    let number_of = |row: u32| numbers[row as usize];
    let (least, passes) = digits(rows.iter().map(|&row| number_of(row)));
    if rows.len() < VALUES / 4 || passes > 4 {
        rows.sort_by_key(|&row| number_of(row));
        return rows;
    }
    let mut other = vec![0; rows.len()];
    for pass in 0..passes {
        sort_by_digit(&rows, &mut other, |row| {
            ((number_of(row) - least) as u64 >> (pass * DIGIT)) as usize % VALUES
        });
        std::mem::swap(&mut rows, &mut other);
    }
    rows
}
