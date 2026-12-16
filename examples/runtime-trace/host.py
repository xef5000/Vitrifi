"""Small instrumented Python host. Run manually; the trace reader never runs it."""
import json
import sqlite3


class Rejected(Exception):
    pass


class Checkout:
    def __init__(self):
        self.db = sqlite3.connect(":memory:")
        self.db.execute("CREATE TABLE orders (quantity INTEGER)")
        self.attempts = []

    def submit(self, quantity: int) -> None:
        if quantity <= 0:
            raise Rejected()
        self.attempts.append({"action": "db.write", "resource": "Orders"})
        self.db.execute("INSERT INTO orders VALUES (?)", (quantity,))


def _capture(quantity):
    host = Checkout()
    try:
        host.submit(quantity)
        outcome = "success"
    except Rejected:
        outcome = "rejection"
    except sqlite3.Error:
        outcome = "error"
    finally:
        host.db.close()
    return {
        "feature": "Checkout",
        "operation": "submit",
        "outcome": outcome,
        "complete": True,
        "effects": host.attempts,
    }


if __name__ == "__main__":
    print(json.dumps({"version": 1, "invocations": [_capture(1), _capture(0)]}, indent=2))
