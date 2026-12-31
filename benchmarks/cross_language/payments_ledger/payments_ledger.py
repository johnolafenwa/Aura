"""Business logic: a payments ledger that never creates or loses money.

Makes N payments between 1,000 accounts, each with its own overdraft limit. A
payment that would take the payer below its limit, or the payee above the
largest balance, is refused and changes nothing. Reports the payments made and
refused, the money before and after, the smallest room any account has left
above its limit, and a checksum of the balances. The Aura version proves that
the money is conserved and that no account passes its limit.
"""
import sys

ACCOUNTS = 1000
MAX_CENTS = 1_000_000_000_000
MOD = 1000000007


class Ledger:
    def __init__(self, balances, limits):
        self.balances = balances
        self.limits = limits

    def pay(self, payer, payee, cents):
        if self.balances[payer] - cents < self.limits[payer]:
            return False
        if self.balances[payee] + cents > MAX_CENTS:
            return False
        self.balances[payer] -= cents
        self.balances[payee] += cents
        return True


def main():
    payments = int(sys.argv[1])
    ledger = Ledger([10_000 + i % 500 for i in range(ACCOUNTS)],
                    [-1_000 * (i % 10) for i in range(ACCOUNTS)])
    opening = sum(ledger.balances)
    state = 59
    paid = 0
    for _ in range(payments):
        state = state * 48271 % 2147483647
        payer = state % ACCOUNTS
        state = state * 48271 % 2147483647
        payee = state % ACCOUNTS
        state = state * 48271 % 2147483647
        if ledger.pay(payer, payee, 1 + state % 5_000):
            paid += 1
    room = MAX_CENTS
    checksum = 0
    for i in range(ACCOUNTS):
        room = min(room, ledger.balances[i] - ledger.limits[i])
        checksum = (checksum * 31 + ledger.balances[i]) % MOD
    print(f'payments_ledger payments={payments} paid={paid} refused={payments - paid} '
          f'opening={opening} closing={sum(ledger.balances)} room={room} checksum={checksum}')


main()
