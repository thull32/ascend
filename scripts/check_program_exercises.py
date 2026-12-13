#!/usr/bin/env python3
"""Check the program exercises (Rust, Go) in content/tracks for what the
content loader cannot: formatting, Go's tabs, and reference solutions.

For every exercise whose languages include `rust` or `go`
(content/LANGUAGE_GUIDE.md, "Exercises"):

- the starter, the test file and the reference solution
  (`solutions/exercises/<lesson-slug>/<id>.rs|.go`) are formatted:
  `rustfmt --edition 2024 --check` with rustfmt's defaults (what a learner's
  own crate uses, not this repository's rustfmt.toml), and `gofmt -l`;
- Go code is indented with tabs (a YAML editor that turns them into spaces is
  the usual cause);
- every program exercise has its reference solution.

A "Fix it" starter that is deliberately not valid syntax cannot be formatted.
Exempt it with a YAML comment line at the top level of the exercise block,
giving the reason; the run lists every exercise that uses it:

    ```exercise
    id: close-the-match
    # starter-unformatted: the starter is missing a brace on purpose
    title: ...

The test file and the solution are always checked. Without rustfmt or gofmt
on PATH, that language's formatting checks are skipped with a notice, unless
`--require` is given (CI). Grading the solutions is `ascend-api
--grade-solutions`'s job, not this script's.

Usage: python3 scripts/check_program_exercises.py [--require] [content/tracks] [--solutions solutions]
Exit code 1 on any problem.
"""
from __future__ import annotations

import argparse
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

try:
    import yaml  # type: ignore
except ImportError:  # pragma: no cover
    print("pip install pyyaml (or: uv pip install pyyaml)", file=sys.stderr)
    sys.exit(2)

# As the content loader finds blocks (crates/core/src/content/blocks.rs).
EXERCISE = re.compile(r"^```exercise[^\n]*\n(.*?)^```[ \t]*$", re.S | re.M)
FRONT = re.compile(r"^---\n(.*?)\n---\n(.*)$", re.S)
EXEMPT = re.compile(r"^#\s*starter-unformatted:[ \t]*(\S.*)?$", re.M)
EXT = {"rust": "rs", "go": "go"}


def front(path: pathlib.Path) -> dict:
    m = FRONT.match(path.read_text())
    return (yaml.safe_load(m.group(1)) or {}) if m else {}


def lessons(root: pathlib.Path):
    """(lesson slug, path, body) for every lesson, slugs as the loader makes them."""
    for track_md in sorted(root.glob("*/track.md")):
        track = front(track_md).get("slug")
        for module_md in sorted(track_md.parent.glob("*/module.md")):
            module = front(module_md).get("slug")
            for lesson in sorted(module_md.parent.glob("*.md")):
                if lesson.name == "module.md":
                    continue
                m = FRONT.match(lesson.read_text())
                if not m:
                    continue
                slug = (yaml.safe_load(m.group(1)) or {}).get("slug")
                yield f"{track}/{module}/{slug}", lesson, m.group(2)


class Formatter:
    def __init__(self, require: bool) -> None:
        self.require = require
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="program-exercises-"))
        # An empty configuration: rustfmt's defaults, whatever sits in the
        # caller's directories or home.
        (self.tmp / "rustfmt.toml").write_text("")
        self.tools = {"rust": shutil.which("rustfmt"), "go": shutil.which("gofmt")}
        self.skipped: set[str] = set()

    def available(self, lang: str) -> bool:
        if self.tools[lang]:
            return True
        self.skipped.add(lang)
        return False

    def check(self, lang: str, code: str) -> str | None:
        """None when formatted, else what the formatter said (a diff or a parse error)."""
        src = self.tmp / f"file.{EXT[lang]}"
        src.write_text(code)
        if lang == "rust":
            cmd = [self.tools["rust"], "--edition", "2024", "--config-path", str(self.tmp), "--color", "never"]
            cmd += ["--check", str(src)]
            r = subprocess.run(cmd, capture_output=True, text=True, cwd=self.tmp)
            return None if r.returncode == 0 else (r.stdout + r.stderr)
        # `gofmt -l`, with the diff: the output is empty when the file is formatted.
        r = subprocess.run([self.tools["go"], "-d", str(src)], capture_output=True, text=True, cwd=self.tmp)
        return (r.stdout or r.stderr) or None

    def close(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)


def indented_with_spaces(code: str) -> list[int]:
    """1-based lines whose indentation starts with a space."""
    return [i for i, line in enumerate(code.split("\n"), 1) if line[:1] == " " and line.strip()]


def excerpt(text: str, lines: int = 12) -> str:
    out = text.strip().split("\n")
    more = f"\n      ... ({len(out) - lines} more lines)" if len(out) > lines else ""
    return "\n".join("      " + line for line in out[:lines]) + more


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--require", action="store_true", help="fail, not skip, when rustfmt or gofmt is missing")
    ap.add_argument("--solutions", default="solutions", type=pathlib.Path)
    ap.add_argument("root", nargs="?", default="content/tracks", type=pathlib.Path)
    args = ap.parse_args()

    fmt = Formatter(args.require)
    problems: list[str] = []
    exempt: list[str] = []
    count = 0
    try:
        for slug, path, body in lessons(args.root):
            for m in EXERCISE.finditer(body):
                try:
                    ex = yaml.safe_load(m.group(1)) or {}
                except yaml.YAMLError as e:
                    problems.append(f"{path}: exercise YAML does not parse ({e}); the content validator says more")
                    continue
                langs = [lang for lang in ex.get("languages") or [] if lang in EXT]
                if not langs:
                    continue
                count += 1
                ex_id = ex.get("id", "?")
                where = f"{path}: exercise '{ex_id}'"
                reason = EXEMPT.search(m.group(1))
                if reason and not reason.group(1):
                    problems.append(f"{where}: `# starter-unformatted:` needs a reason after the colon")
                for lang in langs:
                    files = [
                        ("starter", (ex.get("starter") or {}).get(lang)),
                        ("test_file", (ex.get("test_file") or {}).get(lang)),
                    ]
                    sol = args.solutions / "exercises" / slug / f"{ex_id}.{EXT[lang]}"
                    if sol.is_file():
                        files.append((str(sol), sol.read_text()))
                    else:
                        problems.append(f"{where} [{lang}]: no reference solution at {sol}")
                    for name, code in files:
                        if not isinstance(code, str):
                            continue  # the content validator reports a missing starter or test file
                        if lang == "go" and (bad := indented_with_spaces(code)):
                            problems.append(
                                f"{where} [{lang}] {name}: indented with spaces, not tabs, on line(s) "
                                + ", ".join(map(str, bad[:10]))
                            )
                        is_exempt = name == "starter" and reason is not None
                        if is_exempt:
                            exempt.append(f"{where} [{lang}]: {reason.group(1) or '(no reason)'}")
                        if not fmt.available(lang):
                            continue
                        said = fmt.check(lang, code)
                        if is_exempt:
                            if said is None:
                                print(f"note: {where} [{lang}]: starter is exempt but formats cleanly; drop the marker")
                        elif said is not None:
                            problems.append(f"{where} [{lang}] {name}: not formatted\n{excerpt(said)}")
    finally:
        fmt.close()

    for lang in sorted(fmt.skipped):
        tool = "rustfmt" if lang == "rust" else "gofmt"
        if args.require:
            problems.append(f"{tool} is not on PATH (--require)")
        else:
            print(f"notice: {tool} not on PATH: {lang} formatting not checked")
    for line in exempt:
        print(f"exempt starter: {line}")
    for p in problems:
        print(p)
    print(f"{count} program exercises, {len(exempt)} exempt starters, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
