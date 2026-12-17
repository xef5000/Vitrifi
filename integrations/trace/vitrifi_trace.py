"""Explicit, in-memory v2 observations. No automatic instrumentation."""
from contextlib import contextmanager
from hashlib import sha256
from pathlib import Path


class Recorder:
    def __init__(self, root, targets, sources):
        def manifest(paths):
            return [{"path": path, "sha256": sha256((Path(root) / path).read_bytes()).hexdigest()}
                    for path in paths]

        self.capture = {"state": "incomplete", "targets": manifest(targets),
                        "sources": manifest(sources)}
        self.calls = []

    @contextmanager
    def invocation(self, feature, operation, rejection=()):
        call = {"feature": feature, "operation": operation, "effects": [],
                "outcome": "unknown", "complete": False}
        self.calls.append(call)

        def attempt(action, resource):
            if call["complete"]:
                raise RuntimeError("invocation closed")
            call["effects"].append({"action": action, "resource": resource})

        try:
            yield attempt
        except Exception as exc:
            call.update(outcome="rejection" if isinstance(exc, rejection) else "error",
                        complete=True)
            raise
        else:
            call.update(outcome="success", complete=True)

    def report(self, state):
        return {"version": 2, "capture": {**self.capture, "state": state},
                "invocations": self.calls}
