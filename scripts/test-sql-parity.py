#!/usr/bin/env python3
"""Check shared SQL vectors with Rust and the built Java classifier (JDK 21)."""
import argparse
import base64
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
DRIVER = """
import dev.vitrifi.api.SqlClassifier;
import java.nio.charset.StandardCharsets;
import java.util.Base64;

class SqlParity {
    public static void main(String[] args) throws Exception {
        var input = new java.io.BufferedReader(new java.io.InputStreamReader(System.in));
        for (String line; (line = input.readLine()) != null;) {
            String sql = new String(Base64.getDecoder().decode(line), StandardCharsets.UTF_8);
            try {
                var effect = SqlClassifier.classify(sql);
                System.out.println("db." + effect.action() + " " + effect.table());
            } catch (IllegalArgumentException unsupported) {
                System.out.println("db.unknown");
            }
        }
    }
}
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", type=Path,
                        default=ROOT / "integrations/java/target/vitrifi-java-0.3.0.jar")
    args = parser.parse_args()
    if not args.jar.is_file():
        parser.error("Build integrations/java first or specify --jar")
    java = Path(os.environ["JAVA_HOME"]) / "bin/java" if os.getenv("JAVA_HOME") else "java"
    vectors = json.loads((ROOT / "tests/data/sql_vectors.json").read_text(encoding="utf-8"))
    payload = "".join(base64.b64encode(v["sql"].encode()).decode() + "\n" for v in vectors)
    source = ROOT / "target" / f"SqlParity{os.getpid()}.java"
    source.parent.mkdir(exist_ok=True)
    with source.open("x", encoding="utf-8") as file:
        file.write(DRIVER)
    try:
        result = subprocess.run([java, "-cp", args.jar, source], input=payload,
                                stdout=subprocess.PIPE, text=True, check=True)
    finally:
        source.unlink()
    lines = result.stdout.splitlines()
    if len(lines) != len(vectors):
        raise SystemExit(f"Expected {len(vectors)} Java results, got {len(lines)}")
    differences = 0
    for index, (line, case) in enumerate(zip(lines, vectors), 1):
        operation, _, table = line.partition(" ")
        expected = case.get("java", case["rust"])
        if [operation, table or None] != expected:
            raise SystemExit(f"Java mismatch at SQL vector {index}: expected {expected}, got {line}")
        differences += expected != case["rust"]
    subprocess.run(["cargo", "test", "--offline", "--test", "sql_parity"], cwd=ROOT, check=True)
    print(f"SQL vectors: {len(vectors) - differences} agree, {differences} expected differences")


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        raise SystemExit(error.returncode) from None
