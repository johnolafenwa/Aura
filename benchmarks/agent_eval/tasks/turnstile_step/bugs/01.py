def turnstile_step(state, event):
    if state not in ("locked", "unlocked", "out"):
        return [state, "invalid"]
    if event == "coin":
        return ["unlocked", "accepted"]
    if event == "push":
        return ["locked", "entered"] if state == "unlocked" else [state, "blocked"]
    if event == "service":
        return ["out", "offline"]
    if event == "reset" and state == "out":
        return ["locked", "ready"]
    return [state, "ignored"]
