def signal_step(state, event, vehicle_waiting):
    if state not in {"red", "green", "yellow", "flash"}:
        return "invalid"
    if event == "emergency":
        return "flash"
    if state == "flash":
        return "red" if event == "reset" else "flash"
    if event == "tick":
        return {"red": "green", "green": "yellow", "yellow": "red"}[state]
    return state
