def signal_step(state: str, event: str, vehicle_waiting: bool) -> str:
    if state not in {"red", "green", "yellow", "flash"}:
        return "invalid"
    if event == "emergency":
        return "flash"
    if state == "flash":
        return "red" if event == "reset" else "flash"
    if event == "tick":
        return {"red": "green" if vehicle_waiting else "red", "green": "yellow", "yellow": "red"}[state]
    return state
