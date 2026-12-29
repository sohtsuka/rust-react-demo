"""Summarize a StrykerJS JSON report for GitHub Actions."""

import collections
import json
import sys

KILLED = {"Killed", "Timeout"}
SURVIVED = {"Survived"}
NO_COVERAGE = {"NoCoverage"}


def main(path):
    with open(path, encoding="utf-8") as report:
        files = json.load(report)["files"]
    per_file = {
        name: collections.Counter(m["status"] for m in data["mutants"])
        for name, data in files.items()
    }
    total = collections.Counter()
    for counts in per_file.values():
        total.update(counts)

    def score(c):
        killed = sum(c[s] for s in KILLED)
        detectable = killed + sum(c[s] for s in SURVIVED | NO_COVERAGE)
        return 100.0 * killed / detectable if detectable else 100.0

    print(f"### Mutation score (TypeScript / StrykerJS): {score(total):.1f}%\n")
    print(", ".join(f"{k}: {v}" for k, v in sorted(total.items())) + "\n")
    print("| File | Score | Killed | Survived | No coverage |")
    print("|---|---:|---:|---:|---:|")
    ranked = sorted(per_file.items(), key=lambda kv: -sum(kv[1][s] for s in SURVIVED | NO_COVERAGE))
    for key, c in ranked:
        alive = sum(c[s] for s in SURVIVED | NO_COVERAGE)
        if alive:
            print(
                f"| `{key}` | {score(c):.0f}% | {sum(c[s] for s in KILLED)} "
                f"| {sum(c[s] for s in SURVIVED)} | {sum(c[s] for s in NO_COVERAGE)} |"
            )
    print("\nFull report: see the uploaded artifact.")


if __name__ == "__main__":
    main(sys.argv[1])
