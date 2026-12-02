def turnstile_step(state, event):
    if state not in ("locked", "unlocked", "out"):
        return [state, "invalid"]
    if event == "reset":
        return ["locked", "ready"]
    if event == "coin":
        return ["unlocked", "accepted"] if state == "locked" else [state, "refunded"]
    if event == "push":
        return ["locked", "entered"] if state == "unlocked" else [state, "blocked"]
    if event == "service":
        return ["out", "offline"]
    return [state, "ignored"]
