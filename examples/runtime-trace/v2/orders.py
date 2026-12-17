#!/usr/bin/env python3
import json
from pathlib import Path
import sqlite3
import sys

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parents[2] / "integrations" / "trace"))
from vitrifi_trace import Recorder


class Rejected(Exception):
    pass


def submit(db, quantity, attempt):
    if quantity <= 0 and "--late-rejection" not in sys.argv:
        raise Rejected()
    attempt("db.write", "Orders")
    db.execute("INSERT INTO orders VALUES (?)", (quantity,))
    if quantity <= 0:
        raise Rejected()


if __name__ == "__main__":
    recorder = Recorder(ROOT, ["Orders.target.vitrifi"], ["orders.py"])
    db = sqlite3.connect(":memory:")
    try:
        db.execute("CREATE TABLE orders (quantity INTEGER)")
        for quantity in (1, 0):
            try:
                with recorder.invocation("Orders", "submit", Rejected) as attempt:
                    submit(db, quantity, attempt)
            except Rejected:
                pass
    except Exception:
        print(json.dumps(recorder.report("failed")))
        raise
    finally:
        db.close()
    print(json.dumps(recorder.report("complete")))
