KIND = "fix a bug"

FAULTS = [
    ('the planted bug: a change of plan starts again with 1 seat', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]))', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"] if "plan" not in e else 1))'),
    ('a change of plan ignores new seats', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]))', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=cur["seats"] if "plan" in e else e["seats"])'),
    ('a change of seats alone is ignored', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]))', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]) if "plan" in e else cur["seats"])'),
    ('a change keeps the larger number of seats', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]))', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=max(e.get("seats", 1), cur["seats"]))'),
    ('a change of seats alone goes back to the first plan', 'cur = dict(cur, start=e["on"], plan=e.get("plan", cur["plan"]), seats=e.get("seats", cur["seats"]))', 'cur = dict(cur, start=e["on"], plan=e.get("plan", next(x["plan"] for x in D.events[a] if x["kind"] == "subscribe")), seats=e.get("seats", cur["seats"]))'),
]
