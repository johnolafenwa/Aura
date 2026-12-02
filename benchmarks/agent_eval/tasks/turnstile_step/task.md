# Advance a Turnstile

Implement `turnstile_step` with this signature.

```text
def turnstile_step(state: str, event: str) -> list[str]
```

Return [next state, response] for a single turnstile event. The states are
locked, unlocked, and out. Inputs are case-sensitive.

| Event | Current State | Next State | Response |
| --- | --- | --- | --- |
| coin | locked | unlocked | accepted |
| coin | unlocked | unlocked | refunded |
| coin | out | out | refunded |
| push | locked | locked | blocked |
| push | unlocked | locked | entered |
| push | out | out | blocked |
| service | any valid state | out | offline |
| reset | out | locked | ready |
| reset | locked or unlocked | unchanged | ignored |

For an unknown state, return [state, "invalid"] for every event. For an
unknown event and a valid state, return [state, "ignored"].
