# Advance a Traffic Signal

Implement `signal_step` with this signature.

```text
def signal_step(state: str, event: str, vehicle_waiting: bool) -> str
```

Advance a traffic signal one event. States are "red", "green", "yellow",
and "flash". String inputs are case-sensitive. Return "invalid" for an
unknown state.

An emergency event enters "flash" from any valid state. While flashing,
a reset event enters "red" and every other event keeps "flash". While
outside "flash", events other than emergency and tick keep the current
state. On a tick, transition from green to yellow or from yellow to red.
A tick in red enters green only when a vehicle is waiting.
