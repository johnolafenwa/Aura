def signal_step(state, event, vehicle_waiting):
    if event == "emergency":
        return "flash"
    if state not in {"red", "green", "yellow", "flash"}:
        return "invalid"
    if state == "flash":
        return "red" if event == "reset" else "flash"
    if event == "tick":
        return {"red": "green" if vehicle_waiting else "red", "green": "yellow", "yellow": "red"}[state]
    return state
