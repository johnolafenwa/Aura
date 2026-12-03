def signal_step(state, event, vehicle_waiting):
    if state not in {"red", "green", "yellow", "flash"}:
        return "invalid"
    if event == "emergency":
        return "flash"
    if event == "reset":
        return "red"
    if event == "tick":
        if state == "green":
            return "yellow"
        if state == "yellow":
            return "red"
        if state == "red" and vehicle_waiting:
            return "green"
    return state
