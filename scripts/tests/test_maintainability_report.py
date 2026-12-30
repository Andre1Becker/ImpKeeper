"""Fixture tests for scripts/maintainability-report.py (stdlib unittest only)."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "maintainability-report.py"


def fixture_lines(count: int, prefix: str = "line") -> str:
    return "".join(f"{prefix}{index}\n" for index in range(1, count + 1))


def clean_env() -> dict[str, str]:
    env = os.environ.copy()
    for key in (
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ):
        env.pop(key, None)
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["GIT_CONFIG_GLOBAL"] = os.devnull
    return env


def git(repo: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", "-C", str(repo), *args],
        check=True,
        capture_output=True,
        text=True,
        env=clean_env(),
    )
    return result.stdout.strip()


class MaintainabilityReportTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.repo = Path(self._tmp.name)
        self.env = clean_env()
        git(self.repo, "init", "-q")
        git(self.repo, "config", "user.email", "fixture@example.com")
        git(self.repo, "config", "user.name", "Fixture Test")
        git(self.repo, "config", "commit.gpgsign", "false")

    def write(self, rel: str, content: str) -> None:
        target = self.repo / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")

    def commit_base(self, files: dict[str, str]) -> str:
        for rel, content in files.items():
            self.write(rel, content)
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "base")
        return git(self.repo, "rev-parse", "HEAD")

    def run_report(self, base: str, cwd: Path | None = None) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(SCRIPT), "--base", base],
            cwd=cwd or self.repo,
            capture_output=True,
            text=True,
            env=self.env,
            check=False,
        )

    def row_for(self, output: str, path: str) -> list[str]:
        for line in output.splitlines():
            if line.split()[:1] == [path]:
                return line.split()
        self.fail(f"no report row for {path}:\n{output}")

    def test_growing_fixture_reported_with_category_and_delta(self) -> None:
        path = "tests/fixtures/sample_fixture.txt"
        base = self.commit_base({path: fixture_lines(3)})
        self.write(path, fixture_lines(5))

        result = self.run_report(base)

        self.assertEqual(result.returncode, 0, result.stderr)
        row = self.row_for(result.stdout, path)
        self.assertEqual(row[1:], ["M", "fixtures", "3", "5", "+2"])
        self.assertIn("Change shape: growth (+2 lines)", result.stdout)

    def test_pure_move_is_net_neutral_and_shows_per_file_deltas(self) -> None:
        base = self.commit_base(
            {"src/shrink.rs": fixture_lines(6, "a"), "src/grow.rs": fixture_lines(2, "b")}
        )
        self.write("src/shrink.rs", fixture_lines(2, "a"))
        self.write("src/grow.rs", fixture_lines(6, "b"))

        result = self.run_report(base)

        self.assertEqual(result.returncode, 0, result.stderr)
        shrink = self.row_for(result.stdout, "src/shrink.rs")
        grow = self.row_for(result.stdout, "src/grow.rs")
        self.assertEqual(shrink[1:], ["M", "source", "6", "2", "-4"])
        self.assertEqual(grow[1:], ["M", "source", "2", "6", "+4"])
        self.assertIn("Change shape: pure move (net-neutral; +4 and -4 across files)", result.stdout)
        self.assertNotIn("Change shape: growth", result.stdout)

    def test_unknown_path_is_shown_explicitly(self) -> None:
        path = "records/mystery.weird"
        base = self.commit_base({path: fixture_lines(1)})
        self.write(path, fixture_lines(3))

        result = self.run_report(base)

        self.assertEqual(result.returncode, 0, result.stderr)
        row = self.row_for(result.stdout, path)
        self.assertEqual(row[1:], ["M", "unknown", "1", "3", "+2"])
        self.assertIn("unknown", result.stdout)
        self.assertIn("Unknown paths (1):", result.stdout)
        self.assertIn(f"  - {path}", result.stdout)

    def test_invalid_base_exits_nonzero_without_report(self) -> None:
        self.commit_base({"src/app.rs": fixture_lines(1)})

        result = self.run_report("no-such-revision-xyz")

        self.assertEqual(result.returncode, 1)
        self.assertIn("invalid base revision", result.stderr)

    def test_report_from_subdirectory_uses_repo_root(self) -> None:
        base = self.commit_base({"src/app.rs": fixture_lines(2)})
        self.write("src/app.rs", fixture_lines(4))
        nested = self.repo / "nested"
        nested.mkdir()

        result = self.run_report(base, cwd=nested)

        self.assertEqual(result.returncode, 0, result.stderr)
        row = self.row_for(result.stdout, "src/app.rs")
        self.assertEqual(row[1:], ["M", "source", "2", "4", "+2"])


if __name__ == "__main__":
    unittest.main()
