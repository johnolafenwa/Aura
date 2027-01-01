//! Multiplies 2x2 matrices with an operator defined by a trait.
#[derive(Clone, Copy)]
struct Square {
    a: i64,
    b: i64,
    c: i64,
    d: i64,
}

impl std::ops::Mul for Square {
    type Output = Square;

    fn mul(self, rhs: Square) -> Square {
        Square {
            a: (self.a * rhs.a + self.b * rhs.c) % 1000003,
            b: (self.a * rhs.b + self.b * rhs.d) % 1000003,
            c: (self.c * rhs.a + self.d * rhs.c) % 1000003,
            d: (self.c * rhs.b + self.d * rhs.d) % 1000003,
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut power = Square {
        a: 1,
        b: 0,
        c: 0,
        d: 1,
    };
    let base = Square {
        a: 1,
        b: 1,
        c: 1,
        d: 0,
    };
    for _ in 0..n {
        power = power * base;
    }
    println!("trait_operators n={n} a={} b={}", power.a, power.b);
}
