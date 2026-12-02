def bank_ledger_step(balance, overdraft, delta):
    if overdraft >= 0 and balance >= -overdraft and balance + delta >= -overdraft:
        return [1, balance + delta]
    return [0, balance]
