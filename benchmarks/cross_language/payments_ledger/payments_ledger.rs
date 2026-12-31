//! Business logic: a payments ledger that never creates or loses money.
//!
//! Makes N payments between 1,000 accounts, each with its own overdraft limit. A
//! payment that would take the payer below its limit, or the payee above the
//! largest balance, is refused and changes nothing. Reports the payments made and
//! refused, the money before and after, the smallest room any account has left
//! above its limit, and a checksum of the balances. The Aura version proves that
//! the money is conserved and that no account passes its limit.

const ACCOUNTS: usize = 1000;
const MAX_CENTS: i64 = 1_000_000_000_000;
const MOD: i64 = 1000000007;

struct Ledger {
    balances: Vec<i64>,
    limits: Vec<i64>,
}

impl Ledger {
    fn pay(&mut self, payer: usize, payee: usize, cents: i64) -> bool {
        if self.balances[payer] - cents < self.limits[payer] {
            return false;
        }
        if self.balances[payee] + cents > MAX_CENTS {
            return false;
        }
        self.balances[payer] -= cents;
        self.balances[payee] += cents;
        true
    }
}

fn main() {
    let payments: i64 = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .expect("usage: payments_ledger <payments>");
    let mut ledger = Ledger {
        balances: (0..ACCOUNTS).map(|i| 10_000 + (i % 500) as i64).collect(),
        limits: (0..ACCOUNTS).map(|i| -1_000 * (i % 10) as i64).collect(),
    };
    let opening: i64 = ledger.balances.iter().sum();
    let mut state: i64 = 59;
    let mut paid = 0i64;
    for _ in 0..payments {
        state = state * 48271 % 2147483647;
        let payer = state as usize % ACCOUNTS;
        state = state * 48271 % 2147483647;
        let payee = state as usize % ACCOUNTS;
        state = state * 48271 % 2147483647;
        if ledger.pay(payer, payee, 1 + state % 5_000) {
            paid += 1;
        }
    }
    let mut room = MAX_CENTS;
    let mut checksum = 0i64;
    for i in 0..ACCOUNTS {
        room = room.min(ledger.balances[i] - ledger.limits[i]);
        checksum = (checksum * 31 + ledger.balances[i]) % MOD;
    }
    let closing: i64 = ledger.balances.iter().sum();
    println!(
        "payments_ledger payments={payments} paid={paid} refused={} opening={opening} closing={closing} room={room} checksum={checksum}",
        payments - paid
    );
}
