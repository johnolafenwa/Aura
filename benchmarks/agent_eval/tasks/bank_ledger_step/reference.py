def bank_ledger_step(balance: int, overdraft: int, delta: int) -> list[int]:
    new_balance = balance + delta
    if overdraft < 0 or balance < -overdraft or not -overdraft <= new_balance < 2**63:
        return [0, balance]
    return [1, new_balance]
