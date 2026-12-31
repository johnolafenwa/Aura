// Find the cheapest order to contract a tensor network, then do it. See ../../SPEC.md.
use std::collections::HashMap;

const TENSORS: usize = 8;
const NO_COST: i64 = 1000000000000000;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }
}

struct Tensor {
    indices: Vec<usize>,
    data: Vec<f64>,
}

struct Network {
    expression: String,
    sizes: HashMap<char, usize>,
    tensors: Vec<Vec<f64>>,
}

struct Plan {
    terms: Vec<Vec<usize>>,
    output: Vec<usize>,
    sizes: Vec<usize>,
    kept: Vec<usize>,
    cost: Vec<i64>,
    split: Vec<usize>,
}

impl Plan {
    fn product(&self, indices: usize) -> usize {
        let mut total = 1;
        for (index, size) in self.sizes.iter().enumerate() {
            if indices >> index & 1 == 1 {
                total *= size;
            }
        }
        total
    }

    fn search(&mut self) {
        let count = self.terms.len();
        let full = (1 << count) - 1;
        let masks: Vec<usize> = self.terms.iter().map(|term| mask_of(term)).collect();
        for group in 0..=full {
            let mut inside = 0;
            let mut outside = mask_of(&self.output);
            for (tensor, mask) in masks.iter().enumerate() {
                if group >> tensor & 1 == 1 {
                    inside |= mask;
                } else {
                    outside |= mask;
                }
            }
            self.kept.push(inside & outside);
            self.cost.push(NO_COST);
            self.split.push(0);
        }
        for tensor in 0..count {
            self.cost[1 << tensor] = 0;
        }
        for group in 1..=full {
            let mut left = (group - 1) & group;
            while left > 0 {
                let right = group ^ left;
                if left > right {
                    let work = self.product(self.kept[left] | self.kept[right]) as i64;
                    let total = self.cost[left] + self.cost[right] + work;
                    if total < self.cost[group] {
                        self.cost[group] = total;
                        self.split[group] = left;
                    }
                }
                left = (left - 1) & group;
            }
        }
    }

    fn brackets(&self, group: usize) -> String {
        let left = self.split[group];
        if left == 0 {
            return group.trailing_zeros().to_string();
        }
        format!("({} {})", self.brackets(left), self.brackets(group ^ left))
    }

    fn evaluate(&self, group: usize, tensors: &[Vec<f64>]) -> Tensor {
        let left = self.split[group];
        if left == 0 {
            let tensor = group.trailing_zeros() as usize;
            return Tensor { indices: self.terms[tensor].clone(), data: tensors[tensor].clone() };
        }
        self.contract(&self.evaluate(left, tensors), &self.evaluate(group ^ left, tensors), self.kept[group])
    }

    fn strides(&self, tensor: &Tensor, order: &[usize]) -> Vec<usize> {
        let mut result = vec![0; order.len()];
        let mut stride = 1;
        for &index in tensor.indices.iter().rev() {
            for (position, &wanted) in order.iter().enumerate() {
                if wanted == index {
                    result[position] = stride;
                }
            }
            stride *= self.sizes[index];
        }
        result
    }

    fn contract(&self, left: &Tensor, right: &Tensor, kept: usize) -> Tensor {
        let joined = mask_of(&left.indices) | mask_of(&right.indices);
        let result_indices: Vec<usize> = (0..self.sizes.len()).filter(|index| kept >> index & 1 == 1).collect();
        let summed = (0..self.sizes.len()).filter(|index| (joined & !kept) >> index & 1 == 1);
        let order: Vec<usize> = result_indices.iter().copied().chain(summed).collect();
        let left_strides = self.strides(left, &order);
        let right_strides = self.strides(right, &order);
        let inner = self.product(joined & !kept);
        let mut data = Vec::new();
        let mut counter = vec![0; order.len()];
        let mut left_at = 0;
        let mut right_at = 0;
        for _ in 0..self.product(kept) {
            let mut total = 0.0;
            for _ in 0..inner {
                total += left.data[left_at] * right.data[right_at];
                for place in (0..order.len()).rev() {
                    counter[place] += 1;
                    left_at += left_strides[place];
                    right_at += right_strides[place];
                    if counter[place] < self.sizes[order[place]] {
                        break;
                    }
                    left_at -= counter[place] * left_strides[place];
                    right_at -= counter[place] * right_strides[place];
                    counter[place] = 0;
                }
            }
            data.push(total);
        }
        Tensor { indices: result_indices, data }
    }
}

fn mask_of(indices: &[usize]) -> usize {
    indices.iter().fold(0, |mask, index| mask | 1 << index)
}

fn letter_index(letter: char) -> usize {
    letter as usize - 'a' as usize
}

fn read_plan(network: &Network) -> Plan {
    let (inputs, output) = network.expression.split_once("->").unwrap();
    let terms = inputs.split(',').map(|term| term.chars().map(letter_index).collect()).collect();
    let output = output.chars().map(letter_index).collect();
    let mut sizes = vec![1; network.sizes.len()];
    for (&letter, &size) in &network.sizes {
        sizes[letter_index(letter)] = size;
    }
    Plan { terms, output, sizes, kept: Vec::new(), cost: Vec::new(), split: Vec::new() }
}

fn make_network(rng: &mut Rng) -> Network {
    let mut terms = vec![String::new(); TENSORS];
    let mut sizes = HashMap::new();
    let mut letters: Vec<char> = "abcdefghijkl".chars().rev().collect();
    // A chain of links that reaches every tensor, three more links, and two free ends.
    for tensor in 1..TENSORS {
        let letter = letters.pop().unwrap();
        terms[rng.below(tensor)].push(letter);
        terms[tensor].push(letter);
        sizes.insert(letter, 2 + rng.below(3));
    }
    for _ in 0..3 {
        let letter = letters.pop().unwrap();
        let first = rng.below(TENSORS);
        terms[first].push(letter);
        terms[(first + 1 + rng.below(TENSORS - 1)) % TENSORS].push(letter);
        sizes.insert(letter, 2 + rng.below(3));
    }
    let mut output = String::new();
    for _ in 0..2 {
        let letter = letters.pop().unwrap();
        terms[rng.below(TENSORS)].push(letter);
        output.push(letter);
        sizes.insert(letter, 2 + rng.below(3));
    }
    let mut tensors = Vec::new();
    for term in &terms {
        let length: usize = term.chars().map(|letter| sizes[&letter]).product();
        tensors.push((0..length).map(|_| (rng.next() % 1000) as f64 / 1000.0).collect());
    }
    Network { expression: format!("{}->{}", terms.join(","), output), sizes, tensors }
}

fn main() {
    let networks: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: einsum_contraction_order <networks>");
    let mut rng = Rng { state: 9091 };
    let everything = (1 << TENSORS) - 1;
    let mut cost = 0;
    let mut bracket_bytes = 0;
    let mut total = 0.0;
    for _ in 0..networks {
        let network = make_network(&mut rng);
        let mut plan = read_plan(&network);
        plan.search();
        cost += plan.cost[everything];
        bracket_bytes += plan.brackets(everything).len();
        let result = plan.evaluate(everything, &network.tensors);
        for value in &result.data {
            total += value;
        }
    }
    println!("einsum_contraction_order networks={networks} cost={cost} bracket_bytes={bracket_bytes} total={total:.3}");
}
