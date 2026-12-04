# Apply a Bank Ledger Entry

Implement `bank_ledger_step` with this signature.

```text
def bank_ledger_step(balance: int64, overdraft: int64, delta: int64) -> list[int64]
```

Apply a signed transaction amount to a signed 64-bit balance. The overdraft
limit is zero or positive. The balance may go down to the negative of the
overdraft limit, including that endpoint. Reject a transaction if the input
balance is already below that limit, the limit is negative, or the new
balance would fall outside the allowed interval. The upper bound is the
maximum signed 64-bit integer.

Return [1, new balance] when accepted. Return [0, original balance] when
rejected. A zero transaction is valid when the input state is valid.
