def bank_ledger_step(balance, overdraft, delta):
    new = balance + delta
    if overdraft >= 0 and balance >= -overdraft and -overdraft < new <= 2**63 - 1:
        return [1, new]
    return [0, balance]
