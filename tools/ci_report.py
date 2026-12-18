"""Write a bounded CI report from GitHub Actions step outcomes."""
import json
import os
from pathlib import Path


def main():
    steps = json.loads(os.environ["STEP_RESULTS"])
    names = json.loads(os.environ["STEP_NAMES"])
    checks = [
        {"id": key, "name": name, "outcome": steps.get(key, {}).get("outcome", "skipped")}
        for key, name in names.items()
    ]
    failed = [check for check in checks if check["outcome"] == "failure"]
    report = {
        "commit": os.environ["TESTED_SHA"],
        "platform": os.environ.get("RUNNER_OS", "unknown"),
        "run_id": os.environ.get("GITHUB_RUN_ID"),
        "run_attempt": os.environ.get("GITHUB_RUN_ATTEMPT"),
        "failed_checks": failed,
        "checks": checks,
    }
    Path("ci-report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    lines = ["## Module check outcomes", "", "Commit: `" + report["commit"] + "`", ""]
    lines.append("Failed steps: " + str(len(failed)))
    for check in failed:
        lines.append("- " + check["name"])
    lines.append("")
    lines.append("See the failed step log for compiler errors or assertion details.")
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
        summary.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
