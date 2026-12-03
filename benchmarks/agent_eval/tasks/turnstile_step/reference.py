_TRANSITIONS = {
    ("locked", "coin"): ("unlocked", "accepted"),
    ("unlocked", "coin"): ("unlocked", "refunded"),
    ("out", "coin"): ("out", "refunded"),
    ("locked", "push"): ("locked", "blocked"),
    ("unlocked", "push"): ("locked", "entered"),
    ("out", "push"): ("out", "blocked"),
    ("out", "reset"): ("locked", "ready"),
}


def turnstile_step(state: str, event: str) -> list[str]:
    if state not in {"locked", "unlocked", "out"}:
        return [state, "invalid"]
    if event == "service":
        return ["out", "offline"]
    return list(_TRANSITIONS.get((state, event), (state, "ignored")))
