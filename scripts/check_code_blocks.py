#!/usr/bin/env python3
"""Compile every `rust` and `go` code block in the language tracks' lessons
(content/LANGUAGE_GUIDE.md, "Code blocks").

Which blocks: fenced blocks whose info string's first word is `rust` or `go`,
or that carry a `repo:<path>` word (any language; see "Quoting this
repository"), in a lesson's prose and inside its quiz questions (`q` and `explanation`).
Exercise blocks are not checked here (the grader compiles them), and nor is
anything inside a `viz` block. Further words in the info string: `fails`
(must not compile) and `fragment` (not compiled; at most FRAGMENT_MAX_RATIO of
a lesson's blocks).

A block passes when:

- plain: it is an excerpt of one of the lesson's example files (below), or
  it compiles on its own. On its own, a Rust block is one crate, edition 2024,
  a library unless it has `fn main`; a Go block is one file, needs its
  `package` clause, and is built as its own single-file package.
- `fails`: it is an excerpt of a `*.fails.rs`/`*.fails.go` example file, or it
  fails to compile on its own with a compiler error in its own code. A
  failure caused by a crate or Go package the manifest does not provide, or
  by the toolchain crashing, is reported, not accepted (Rust.compile and
  Go.compile say how each is recognised).

Example files live in `solutions/examples/<lesson-slug>/` (lesson slug =
`track/module/lesson` from the front-matter slugs, as the content loader
derives it). Each `*.rs`/`*.go` file there is one program and must compile on
its own, except `*.fails.*`, which must not; a file no block excerpts is
stale, an error, unless its first line is a comment `// aux: <reason>`: a
program behind the lesson's measured numbers or tool transcripts, compiled
but shown only through its output (blocks may still excerpt it; the reason
is required).

Quoting this repository. A fenced block in any language whose info string
has a word `repo:<path>` (```` ```rust repo:crates/api/src/error.rs ````,
```` ```ts repo:web/src/lib/api.ts ````) must be an excerpt, by the rule below,
of that file: a path relative to the repository root (--repo), no `..`, not
absolute, not outside the root (symlinks followed) and not under target/,
node_modules/ or .git/. It is not compiled (the repository's own CI compiles
the file) and cannot be `fails` or `fragment`. A quote that no longer matches
means the file changed and the lesson must follow.

Excerpts. A block is an excerpt of a file when its lines appear in the file
as consecutive lines, exactly, after: trailing whitespace is dropped from every
line; blank lines at the block's top and bottom are dropped (blank lines
inside must match blank lines in the file); and the common leading indent of
the block, and of the matched lines of the file, is removed (so a method body
indented by a tab in the file may be shown flush left). A plain block matches
only ordinary example files, a `fails` block only `*.fails.*` files. When a
block matches nothing, the nearest window of the lesson's example files is
reported with its first differing line.

Compiling is native and batched: every block and example file needing a
compiler becomes a target of one generated Cargo project (one `cargo check
--examples --keep-going` run) or a directory of one generated Go module (one
`go list` and one `go build -o /dev/null`). Both live in a persistent cache directory
(default target/code-blocks, or --cache-dir, or $CODE_BLOCKS_CACHE) holding
their own CARGO_HOME, GOMODCACHE and GOCACHE; targets are named by a hash of
their code, so a second run recompiles only what changed. Dependencies come
from solutions/examples/rust/{Cargo.toml,Cargo.lock} and
solutions/examples/go/{go.mod,go.sum}: fetched with the network the first
time (or when a lockfile changes), offline after that (`cargo --offline
--locked`, GOPROXY=off, -mod=readonly). Rust test code (#[cfg(test)],
#[test] and the like: RUST_TEST_CODE) exists only in test mode, so a block or
file with some is checked a second time, `cargo check --profile test` (never
run); Go test functions are ordinary code to `go build`, since every unit is
written as x.go, never *_test.go. Warnings never fail a block:
RUSTFLAGS and similar are cleared for the run. Nothing touches a database:
every toolchain run gets this process's environment without database URLs and
secret-looking variables (SECRET_SUFFIXES) and with SQLX_OFFLINE=true, so
sqlx's query macros never connect, whatever a `.env` says; code using them
cannot compile here and is reported as needing to be a `fragment`.

Toolchains: lesson code is compiled with what learners' code is compiled
with in production, the Rust and Go pinned in crates/builder/toolchain/
(rust-version, go-version). Rust is the pinned toolchain when rustup has it
installed (its cargo, called directly), else the cargo on PATH; Go is the go
on PATH. Another version gets a notice (results may differ from
production), and without cargo or go that language is not compiled (a notice
says so); with `--require` (CI) both are errors. Arguments: lesson files or directories
to check a subset (default: every lesson in the language tracks).

Usage: python3 scripts/check_code_blocks.py [--require] [-v] [--cache-dir DIR] [--repo DIR] [LESSON ...]
Exit code 1 on any problem.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import dataclasses
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import textwrap

import tomllib

try:
    import yaml  # type: ignore
except ImportError:  # pragma: no cover
    print("pip install pyyaml (or: uv pip install pyyaml)", file=sys.stderr)
    sys.exit(2)

# The language tracks: track slug -> what it teaches. A track is checked when
# its track.md has this slug and `elective: true`. Blocks of either language
# are checked in any of them (a Rust lesson may contrast a Go snippet).
TRACKS = {
    "rust": "Rust, Idiomatically (content/tracks/16-rust)",
    "go": "Go, Idiomatically (content/tracks/17-go)",
}
LANGS = {"rust": "rs", "go": "go"}
MODES = {"fails", "fragment"}
# `repo:<path>`: the block quotes this repository's own file (any language).
REPO_WORD = "repo:"
# A `repo:` path may not reach into these (build output, dependencies, git).
REPO_EXCLUDED = {"target", "node_modules", ".git"}
# First line of an example file that need not be excerpted, with its reason.
AUX = re.compile(r"^//\s*aux:(.*)$")
# A lesson fails when more than this share of its rust/go blocks are fragments.
FRAGMENT_MAX_RATIO = 0.25
# Lines of compiler output shown per failure.
MESSAGE_LINES = 8
# Seconds: fetching dependencies (network), and one batched compile.
FETCH_TIMEOUT = 900
COMPILE_TIMEOUT = 1800

ROOT = pathlib.Path(__file__).resolve().parent.parent
# The pinned learner-facing toolchains (see the module docstring).
PINNED = ROOT / "crates" / "builder" / "toolchain"
FRONT = re.compile(r"^---\n(.*?)\n---\n", re.DOTALL)
OPEN = re.compile(r"^( *)(`{3,}|~{3,})(.*)$")
# As the content loader finds special blocks (crates/core/src/content/blocks.rs):
# opened at column 0, closed by the first ``` line at column 0.
SPECIAL_OPEN = re.compile(r"^```(exercise|quiz|viz)\b")
SPECIAL_CLOSE = re.compile(r"^```[ \t]*$")
RUST_MAIN = re.compile(r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+main\s*\(")
# Rust test code, which only a test-mode compile sees: an attribute whose last
# path segment names a test (#[test], #[tokio::test(..)], #[sqlx::test],
# #[rstest], #[test_case(..)]), #[should_panic], or cfg(test) in any form
# (#[cfg(test)], #[cfg_attr(test, ..)], cfg!(test)). Generous on purpose: a
# false hit costs one test-mode compile of code that has none.
RUST_TEST_CODE = re.compile(
    r"#!?\[\s*(?:\w+\s*::\s*)*(?:\w*test\w*|should_panic)\b"
    r"|\bcfg(?:_attr)?!?\s*\([^)]*\btest\b"
)
GO_PACKAGE = re.compile(r"(?m)^package\s+\w+")
# rustc's wording for a crate it cannot find (2024 edition, 1.98).
RUST_MISSING_CRATE = re.compile(
    r"(?:unlinked crate|missing a crate named|cannot find module or crate|can't find crate for) `([^`]+)`"
)
GO_MISSING_PACKAGE = re.compile(
    r"(?:no required module provides package|cannot find module providing package) ([^\s;:]+)"
    r"|package ([^\s;:]+) is not in std"
)
# Dropped from every toolchain's environment (toolchain_env): DATABASE_URL,
# TEST_DATABASE_URL, tokens, keys, passwords (PGPASSWORD too).
SECRET_SUFFIXES = ("_URL", "_TOKEN", "_KEY", "_SECRET", "PASSWORD")
# sqlx's query macros under SQLX_OFFLINE=true with no query cache
# (sqlx-macros-core 0.9, src/query/mod.rs).
SQLX_OFFLINE_ERROR = "`SQLX_OFFLINE=true` but there is no cached data for this query"


def rel(path: pathlib.Path) -> str:
    """Relative to the working directory when under it, else absolute."""
    r = os.path.relpath(path)
    return str(pathlib.Path(path).resolve()) if r.startswith("..") else r


# --------------------------------------------------------------------------- lessons


@dataclasses.dataclass
class Fence:
    info: str
    line: int  # 1-based line of the opening fence in the scanned text
    code: str  # content, with the fence's own indent removed


@dataclasses.dataclass
class Block:
    lesson: Lesson
    lang: str
    mode: str  # "", "fails" or "fragment"
    line: int  # line of the opening fence in the lesson file
    code: str
    where: str = ""  # "" for prose, else "quiz question N"
    repo: str | None = None  # `repo:<path>`: an excerpt of this repository's file

    @property
    def label(self) -> str:
        kind = f"{self.lang} {self.mode}".strip() if self.repo is None else f"{self.lang} repo:{self.repo}"
        return f"{kind} block" + (f" in {self.where}" if self.where else "")


@dataclasses.dataclass
class Lesson:
    path: pathlib.Path
    slug: str  # track/module/lesson
    blocks: list[Block] = dataclasses.field(default_factory=list)
    problems: list[tuple[int, str, list[str]]] = dataclasses.field(default_factory=list)
    aux: list[str] = dataclasses.field(default_factory=list)  # example files marked `// aux:`

    def problem(self, line: int, message: str, details: list[str] | None = None) -> None:
        self.problems.append((line, message, details or []))


def front(path: pathlib.Path) -> dict:
    m = FRONT.match(path.read_text())
    return (yaml.safe_load(m.group(1)) or {}) if m else {}


def scan(lines: list[str], first_line: int = 1, top_level: bool = True):
    """Yield (Fence, special) for every fenced block in `lines`, CommonMark-style:
    a fence of 3+ backticks or tildes, closed by a fence of the same character,
    at least as long, indented at most 3 more than the opening. At top level,
    exercise/quiz/viz blocks are delimited as the content loader does, so the
    fences nested in their YAML are not seen as blocks (special=True)."""
    i = 0
    while i < len(lines):
        line = lines[i]
        if top_level and SPECIAL_OPEN.match(line):
            j = i + 1
            while j < len(lines) and not SPECIAL_CLOSE.match(lines[j]):
                j += 1
            yield Fence(line[3:].strip(), first_line + i, "\n".join(lines[i + 1 : j])), True
            i = j + 1
            continue
        m = OPEN.match(line)
        if not m or (m.group(2)[0] == "`" and "`" in m.group(3)):
            i += 1
            continue
        indent, fence, info = len(m.group(1)), m.group(2), m.group(3).strip()
        close = re.compile(rf"^ {{0,{indent + 3}}}{re.escape(fence[0])}{{{len(fence)},}}[ \t]*$")
        j = i + 1
        while j < len(lines) and not close.match(lines[j]):
            j += 1
        body = [ln[min(indent, len(ln) - len(ln.lstrip(" "))) :] for ln in lines[i + 1 : j]]
        yield Fence(info, first_line + i, "\n".join(body) + ("\n" if body else "")), False
        i = j + 1


def classify(info: str) -> tuple[str, str, str | None, str | None] | None:
    """(lang, mode, repo path, error) for a rust/go info string or one with a
    `repo:` word (any language), None for any other."""
    words = info.split()
    repo = [w[len(REPO_WORD):] for w in words[1:] if w.startswith(REPO_WORD)]
    if not words or (words[0] not in LANGS and not repo):
        return None
    lang = words[0]
    if repo:
        if len(repo) > 1:
            return lang, "", None, "one `repo:` path per block"
        if any(w in MODES for w in words[1:]):
            return lang, "", None, "a `repo:` block cannot also be `fails` or `fragment`"
        if lang not in LANGS:
            return lang, "", repo[0], None  # other words are that language's business
        rest = [w for w in words[1:] if not w.startswith(REPO_WORD)]
        if rest:
            return lang, "", None, f"unknown word(s) in the info string: {' '.join(rest)}"
        return lang, "", repo[0], None
    rest = words[1:]
    unknown = [w for w in rest if w not in MODES]
    if unknown:
        return lang, "", None, (f"unknown word(s) in the info string: {' '.join(unknown)}"
                                " (only `fails`, `fragment` or `repo:<path>`)")
    if len(set(rest)) > 1:
        return lang, "", None, "a block is `fails` or `fragment`, not both"
    return lang, (rest[0] if rest else ""), None, None


def load_lesson(path: pathlib.Path, slug: str) -> Lesson:
    lesson = Lesson(path, slug)
    text = path.read_text()
    m = FRONT.match(text)
    offset = text[: m.end()].count("\n") if m else 0
    lines = text.split("\n")[offset:]
    for fence, special in scan(lines, offset + 1):
        if special:
            if fence.info.split()[0] == "quiz":
                quiz_blocks(lesson, fence)
            continue
        add_block(lesson, fence.info, fence.line, fence.code)
    return lesson


def add_block(lesson: Lesson, info: str, line: int, code: str, where: str = "") -> None:
    c = classify(info)
    if c is None:
        return
    lang, mode, repo, error = c
    if error:
        lesson.problem(line, f"{lang} block{' in ' + where if where else ''}: {error}")
        return
    lesson.blocks.append(Block(lesson, lang, mode, line, code, where, repo))


def quiz_blocks(lesson: Lesson, quiz: Fence) -> None:
    """Blocks inside the quiz's questions (`q`, `explanation`), at the line of
    their inner fence in the lesson. The YAML strings say which blocks belong
    to a question; the raw lines of the quiz block say where each one is."""
    try:
        questions = yaml.safe_load(quiz.code) or []
    except yaml.YAMLError as e:
        lesson.problem(quiz.line, f"quiz YAML does not parse ({e}); the content validator says more")
        return
    if not isinstance(questions, list):
        return
    raw = [f for f, _ in scan(quiz.code.split("\n"), quiz.line + 1, top_level=False)]
    used: set[int] = set()
    for n, question in enumerate(questions, 1):
        if not isinstance(question, dict):
            continue
        for key in ("q", "explanation"):
            value = question.get(key)
            if not isinstance(value, str):
                continue
            for fence, _ in scan(value.split("\n"), 1, top_level=False):
                line = quiz.line
                for k, r in enumerate(raw):
                    if k not in used and r.info == fence.info and r.code.rstrip() == fence.code.rstrip():
                        used.add(k)
                        line = r.line
                        break
                add_block(lesson, fence.info, line, fence.code, f"quiz question {n} ({key})")


def language_tracks(content: pathlib.Path) -> list[tuple[str, pathlib.Path]]:
    out = []
    for track_md in sorted(content.glob("*/track.md")):
        fm = front(track_md)
        if fm.get("slug") in TRACKS and fm.get("elective") is True:
            out.append((fm["slug"], track_md.parent))
    return out


def discover(content: pathlib.Path, only: list[pathlib.Path]) -> tuple[list[Lesson], list[str]]:
    """Every lesson in the language tracks (or those under `only`)."""
    errors: list[str] = []
    found: list[Lesson] = []
    wanted = [p.resolve() for p in only]
    seen: set[pathlib.Path] = set()
    for track, track_dir in language_tracks(content):
        for module_md in sorted(track_dir.glob("*/module.md")):
            module = front(module_md).get("slug")
            for path in sorted(module_md.parent.glob("*.md")):
                if path.name == "module.md":
                    continue
                r = path.resolve()
                if wanted and not any(r == w or w in r.parents for w in wanted):
                    continue
                seen.add(r)
                slug = front(path).get("slug")
                if not slug:
                    errors.append(f"{rel(path)}: no slug in the front matter")
                    continue
                found.append(load_lesson(path, f"{track}/{module}/{slug}"))
    for w in wanted:
        if w.is_file() and w not in seen:
            errors.append(f"{rel(w)}: not a lesson of a language track ({', '.join(TRACKS)})")
    return found, errors


# --------------------------------------------------------------------------- excerpts


def normalize(lines: list[str]) -> list[str]:
    lines = [ln.rstrip() for ln in lines]
    while lines and not lines[0]:
        lines.pop(0)
    while lines and not lines[-1]:
        lines.pop()
    return textwrap.dedent("\n".join(lines)).split("\n") if lines else []


@dataclasses.dataclass
class Example:
    path: pathlib.Path
    lang: str
    fails: bool
    code: str
    lines: list[str] = dataclasses.field(default_factory=list)  # rstripped
    index: dict[str, list[int]] = dataclasses.field(default_factory=dict)  # stripped line -> positions
    excerpted: bool = False
    aux: str | None = None  # the reason after `// aux:` on the first line ("" when missing)

    def __post_init__(self) -> None:
        self.lines = [ln.rstrip() for ln in self.code.split("\n")]
        if m := AUX.match(self.lines[0]):
            self.aux = m.group(1).strip()
        for i, ln in enumerate(self.lines):
            if ln.strip():
                self.index.setdefault(ln.strip(), []).append(i)

    def matches(self, block: list[str]) -> int | None:
        """0-based line of the file where `block` (normalized) is an excerpt."""
        if not block:
            return None
        n = len(block)
        for i in self.index.get(block[0].strip(), []):
            window = self.lines[i : i + n]
            if (
                len(window) == n
                and all(a.strip() == b.strip() for a, b in zip(window, block, strict=True))
                and textwrap.dedent("\n".join(window)).split("\n") == block
            ):
                return i
        return None

    def votes(self, block: list[str]) -> dict[int, int]:
        """For each alignment (file line - block line), how many of the block's lines match there."""
        votes: dict[int, int] = {}
        for j, ln in enumerate(block):
            for i in self.index.get(ln.strip(), []):
                votes[i - j] = votes.get(i - j, 0) + 1
        return votes

    def nearest(self, block: list[str]) -> tuple[int, int]:
        """(start, lines in common) of the window that shares most lines with `block`."""
        votes = self.votes(block)
        if not votes:
            return 0, 0
        start = max(votes, key=lambda s: (votes[s], -abs(s)))
        return start, votes[start]


def examples_for(examples_root: pathlib.Path, lesson: Lesson) -> list[Example]:
    d = examples_root / lesson.slug
    out = []
    if d.is_dir():
        for p in sorted(d.iterdir()):
            if p.is_file() and p.suffix in (".rs", ".go"):
                lang = "rust" if p.suffix == ".rs" else "go"
                out.append(Example(p, lang, p.name.endswith(f".fails{p.suffix}"), p.read_text()))
    return out


def near_miss(block: Block, examples: list[Example]) -> list[str]:
    norm = normalize(block.code.split("\n"))
    best = None
    for ex in examples:
        if ex.lang != block.lang:
            continue
        start, common = ex.nearest(norm)
        if common and (best is None or common > best[2]):
            best = (ex, start, common)
    if best is None:
        return []
    ex, start, common = best
    # Worth showing when half the block matches here, in one run or two (an elision).
    top = sorted(ex.votes(norm).values(), reverse=True)[:2]
    if sum(top) * 2 < len(norm):
        return []
    lo, hi = max(start, 0), min(start + len(norm), len(ex.lines))
    window = ex.lines[lo:hi]
    dedented = textwrap.dedent("\n".join(window)).split("\n") if window else []
    out = [f"nearest excerpt: {rel(ex.path)}:{lo + 1} ({common} of {len(norm)} lines match)"]
    for j, ln in enumerate(norm):
        k = j + start - lo
        theirs = dedented[k] if 0 <= k < len(dedented) else None
        if theirs != ln:
            out.append(f"  block:   {ln!r}")
            out.append(f"  example: {theirs!r}" if theirs is not None else "  example: (past the end of the file)")
            break
    # Two runs of the block matching the file at different places: lines
    # were left out (an elision comment), which an excerpt cannot do.
    if any(n >= 2 for s, n in ex.votes(norm).items() if s != start):
        out.append("parts of the block match the file at different places: an excerpt is consecutive lines,"
                   " with nothing left out")
    return out


# --------------------------------------------------------------------------- compiling


@dataclasses.dataclass
class Unit:
    """One thing to compile: a block on its own or an example file."""

    lang: str
    code: str
    name: str = ""
    lib: bool = False
    tests: bool = False  # Rust with test code (RUST_TEST_CODE): compiled in test mode too
    # Filled in by the compiler pass.
    status: str = "pending"  # ok | errors | missing | database | crash | skipped
    messages: list[str] = dataclasses.field(default_factory=list)  # rendered errors, generated paths
    missing: set[str] = dataclasses.field(default_factory=set)  # crates / packages not provided
    test_messages: list[str] = dataclasses.field(default_factory=list)  # errors in test mode, when "ok"

    def __post_init__(self) -> None:
        self.lib = self.lang == "rust" and not RUST_MAIN.search(self.code)
        self.tests = self.lang == "rust" and RUST_TEST_CODE.search(self.code) is not None
        h = hashlib.sha1(f"{self.lang}\0{self.lib}\0{self.code}".encode()).hexdigest()[:16]
        self.name = f"b_{h}"


def write_if_changed(path: pathlib.Path, text: str) -> None:
    """Keep the mtime of unchanged files: cargo's freshness check reads it."""
    if not path.exists() or path.read_text() != text:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


def run(cmd: list[str], cwd: pathlib.Path, env: dict, timeout: int) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout,
                              check=False)
    except subprocess.TimeoutExpired as e:
        return subprocess.CompletedProcess(cmd, 124, e.stdout or "", f"timed out after {timeout} s: {' '.join(cmd)}")


def toml_value(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, str):
        return json.dumps(v)
    if isinstance(v, list):
        return "[" + ", ".join(toml_value(x) for x in v) + "]"
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{toml_key(k)} = {toml_value(x)}" for k, x in v.items()) + " }"
    raise TypeError(f"unsupported TOML value {v!r}")


def toml_key(k: str) -> str:
    return k if re.fullmatch(r"[A-Za-z0-9_-]+", k) else json.dumps(k)


def toolchain_env() -> dict:
    """What every cargo, rustc and go run (and the build scripts and macros
    they run) starts from: this process's environment without the variables
    ending in SECRET_SUFFIXES, and with SQLX_OFFLINE=true. sqlx's query macros
    then read only a query cache (none here) and never connect; a variable set
    here wins over a `.env` (sqlx-macros-core 0.9.0, src/query/metadata.rs)."""
    env = {k: v for k, v in os.environ.items() if not k.upper().endswith(SECRET_SUFFIXES)}
    env["SQLX_OFFLINE"] = "true"
    return env


def pinned(name: str) -> str:
    """A pinned version: crates/builder/toolchain/rust-version or go-version."""
    return (PINNED / name).read_text().strip()


def rust_bin(version: str) -> pathlib.Path | None:
    """The directory of the cargo to compile with: the pinned toolchain's when
    rustup has it (never installing it), else the one of the cargo on PATH."""
    if rustup := shutil.which("rustup"):
        r = subprocess.run([rustup, "which", "--toolchain", version, "cargo"], capture_output=True, text=True,
                           env=dict(toolchain_env(), RUSTUP_AUTO_INSTALL="0"), check=False)
        if r.returncode == 0 and r.stdout.strip():
            return pathlib.Path(r.stdout.strip()).parent
    cargo = shutil.which("cargo")
    return pathlib.Path(cargo).parent if cargo else None


def first_line(cmd: list[str], env: dict) -> str | None:
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=60, check=False)
    except OSError:
        return None
    return r.stdout.strip().splitlines()[0] if r.returncode == 0 and r.stdout.strip() else None


class Rust:
    lang = "rust"
    tool = "cargo"
    pin = "rust-version"

    def __init__(self, cache: pathlib.Path, examples_root: pathlib.Path, bin_dir: pathlib.Path | None) -> None:
        self.dir = cache / "rust"
        self.manifest = examples_root / "rust" / "Cargo.toml"
        self.bin = bin_dir
        env = toolchain_env()
        for k in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS", "RUSTDOCFLAGS", "RUSTC_WRAPPER",
                  "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET", "CARGO_TARGET_DIR", "CARGO_INCREMENTAL"):
            env.pop(k, None)
        # SQLX_OFFLINE_DIR: the generated project's own query cache, which
        # never exists, so a `.env` cannot point sqlx's macros at another.
        env.update(CARGO_HOME=str(cache / "cargo-home"), CARGO_TARGET_DIR=str(self.dir / "target"),
                   CARGO_TERM_COLOR="never", SQLX_OFFLINE_DIR=str(self.dir / ".sqlx"))
        if bin_dir is not None:
            # The toolchain's own rustc, whatever PATH or a rustup override says.
            env.update(PATH=f"{bin_dir}{os.pathsep}{env.get('PATH', '')}", RUSTC=str(bin_dir / "rustc"))
        self.env = env

    def available(self) -> bool:
        return self.bin is not None and (self.bin / "cargo").exists()

    def version(self) -> str | None:
        """`1.98.1` from `rustc -V`."""
        line = first_line([str(self.bin / "rustc"), "-V"], self.env) if self.bin else None
        return line.split()[1] if line and len(line.split()) > 1 else None

    @property
    def cargo(self) -> str:
        return str(self.bin / "cargo") if self.bin else "cargo"

    def project(self, units: list[Unit]) -> None:
        spec = tomllib.loads(self.manifest.read_text())
        pkg = spec["package"]
        out = [
            "# Generated by scripts/check_code_blocks.py from solutions/examples/rust/Cargo.toml.",
            "[package]",
            f"name = {toml_value(pkg['name'])}",
            f"version = {toml_value(pkg.get('version', '0.0.0'))}",
            'edition = "2024"',
            "publish = false",
            "autobins = false\nautoexamples = false\nautotests = false\nautobenches = false",
            "",
            "[lib]",
            'path = "lib.rs"',
            "",
            "[dependencies]",
        ]
        out += [f"{toml_key(k)} = {toml_value(v)}" for k, v in spec.get("dependencies", {}).items()]
        for u in sorted({u.name: u for u in units}.values(), key=lambda u: u.name):
            out += ["", "[[example]]", f'name = "{u.name}"', f'path = "blocks/{u.name}.rs"', "test = false"]
            if u.lib:
                out.append('crate-type = ["lib"]')
            write_if_changed(self.dir / "blocks" / f"{u.name}.rs", u.code)
        out += ["", "[workspace]", ""]
        write_if_changed(self.dir / "Cargo.toml", "\n".join(out))
        write_if_changed(self.dir / "Cargo.lock", (self.manifest.parent / "Cargo.lock").read_text())
        write_if_changed(self.dir / "lib.rs", "")

    def fetch(self) -> str | None:
        base = [self.cargo, "fetch", "--locked", "--manifest-path", str(self.dir / "Cargo.toml")]
        if run(base + ["--offline"], self.dir, self.env, FETCH_TIMEOUT).returncode == 0:
            return None
        r = run(base, self.dir, self.env, FETCH_TIMEOUT)
        return None if r.returncode == 0 else f"cargo fetch failed:\n{r.stderr.strip()}"

    def compile(self, units: list[Unit]) -> str | None:
        by_name: dict[str, list[Unit]] = {}
        for u in units:
            by_name.setdefault(u.name, []).append(u)
        self.project(units)
        if err := self.fetch():
            return err
        r, built, errors = self.cargo_check(["--examples"])
        for name, us in by_name.items():
            for u in us:
                if name in errors:
                    diags = errors[name]
                    u.messages = [d["rendered"] or d["message"] for d in diags]
                    if any("internal compiler error" in d["level"] for d in diags):
                        u.status = "crash"
                        continue
                    for d in diags:
                        texts = [d["message"]] + [s.get("label") or "" for s in d["spans"]]
                        texts += [c["message"] for c in d["children"]]
                        if (d.get("code") or {}).get("code") == "E0463" or any(
                            RUST_MISSING_CRATE.search(t) for t in texts
                        ):
                            u.missing.update(m.group(1) for t in texts for m in RUST_MISSING_CRATE.finditer(t))
                    own = f"blocks/{name}.rs"
                    if u.missing:
                        u.status = "missing"
                    elif any(SQLX_OFFLINE_ERROR in d["message"] for d in diags):
                        # Reported at sqlx's own source, not this code's.
                        u.status = "database"
                    elif any(s["file_name"] == own for d in diags for s in d["spans"]):
                        u.status = "errors"
                    else:
                        # Errors, but none at a line of this code: not a
                        # compile error in it that a `fails` block may show.
                        u.status = "crash"
                elif name in built:
                    u.status = "ok"
                else:
                    u.status = "crash"
                    u.messages = [f"cargo did not compile this target (exit {r.returncode}):\n{r.stderr.strip()[-2000:]}"]
        # Test code (#[cfg(test)], #[test], ...) is compiled only with cfg(test)
        # on, so code that has some and compiled is checked again in test mode
        # (`--profile test`; never run). Only errors count, as above.
        tested = sorted({u.name for u in units if u.tests and u.status == "ok"})
        if tested:
            r, built, errors = self.cargo_check(["--profile", "test", *[a for n in tested for a in ("--example", n)]])
            for name in tested:
                for u in by_name[name]:
                    if name in errors:
                        u.test_messages = [d["rendered"] or d["message"] for d in errors[name]]
                    elif name not in built:
                        u.test_messages = [f"cargo did not compile this target in test mode (exit {r.returncode}):\n"
                                           f"{r.stderr.strip()[-2000:]}"]
        return None

    def cargo_check(self, args: list[str]) -> tuple[subprocess.CompletedProcess, set[str], dict[str, list[dict]]]:
        """One `cargo check` of the generated project: the targets it built, and each target's errors."""
        cmd = [self.cargo, "check", *args, "--keep-going", "--message-format=json", "--offline", "--locked",
               "--manifest-path", str(self.dir / "Cargo.toml")]
        r = run(cmd, self.dir, self.env, COMPILE_TIMEOUT)
        built: set[str] = set()
        errors: dict[str, list[dict]] = {}
        for line in r.stdout.splitlines():
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            name = (msg.get("target") or {}).get("name")
            if msg.get("reason") == "compiler-artifact" and name:
                built.add(name)
            elif msg.get("reason") == "compiler-message" and name:
                m = msg["message"]
                if m["level"].startswith("error") and not m["message"].startswith("aborting due to"):
                    errors.setdefault(name, []).append(m)
        return r, built, errors

    @staticmethod
    def remap(text: str, unit: Unit, path: str, offset: int) -> str:
        return re.sub(
            rf"blocks/{unit.name}\.rs:(\d+)", lambda m: f"{path}:{int(m.group(1)) + offset}", text
        )


class Go:
    lang = "go"
    tool = "go"
    pin = "go-version"

    def __init__(self, cache: pathlib.Path, examples_root: pathlib.Path) -> None:
        self.dir = cache / "go" / "module"
        self.manifest = examples_root / "go"
        env = {k: v for k, v in toolchain_env().items() if not k.startswith("GO") or k in ("GOPROXY", "GOROOT")}
        env.update(GOMODCACHE=str(cache / "go" / "modcache"), GOCACHE=str(cache / "go" / "build"),
                   GOFLAGS="-mod=readonly -modcacherw", GOWORK="off", GOTOOLCHAIN="local", GOENV="off",
                   CGO_ENABLED="0", GO111MODULE="on")
        self.env = env
        self.offline = dict(env, GOPROXY="off")

    def available(self) -> bool:
        return shutil.which("go") is not None

    def version(self) -> str | None:
        """`1.27.5`: the version of GOROOT's go, whose compiler builds the
        blocks (a GOROOT in the environment can point away from PATH's go)."""
        goroot = first_line(["go", "env", "GOROOT"], self.env)
        go = str(pathlib.Path(goroot) / "bin" / "go") if goroot else "go"
        line = first_line([go, "env", "GOVERSION"], self.env)
        return line.removeprefix("go") if line else None

    def project(self, units: list[Unit]) -> None:
        write_if_changed(self.dir / "go.mod", (self.manifest / "go.mod").read_text())
        write_if_changed(self.dir / "go.sum", (self.manifest / "go.sum").read_text())
        for u in units:
            write_if_changed(self.dir / u.name / "x.go", u.code)

    def fetch(self) -> str | None:
        if run(["go", "mod", "download"], self.dir, self.offline, FETCH_TIMEOUT).returncode == 0:
            return None
        r = run(["go", "mod", "download"], self.dir, self.env, FETCH_TIMEOUT)
        return None if r.returncode == 0 else f"go mod download failed:\n{r.stderr.strip()}"

    def compile(self, units: list[Unit]) -> str | None:
        by_name: dict[str, list[Unit]] = {}
        for u in units:
            by_name.setdefault(u.name, []).append(u)
        self.project(units)
        if err := self.fetch():
            return err
        pkgs = [f"./{n}" for n in sorted(by_name)]
        # Packages whose imports do not resolve stop `go build` for every
        # package, so find them first: `go list -e` reports them and goes on.
        r = run(["go", "list", "-e", "-json=ImportPath,Error,DepsErrors", *pkgs], self.dir, self.offline,
                COMPILE_TIMEOUT)
        if r.returncode != 0:
            return f"go list failed:\n{r.stderr.strip()}"
        clean = []
        dec, s, i = json.JSONDecoder(), r.stdout, 0
        while (i := len(s) - len(s[i:].lstrip())) < len(s):
            pkg, i = dec.raw_decode(s, i)
            name = pkg["ImportPath"].rsplit("/", 1)[-1]
            errs = [e["Err"] for e in ([pkg["Error"]] if pkg.get("Error") else []) + (pkg.get("DepsErrors") or [])]
            if not errs:
                clean.append(name)
                continue
            for u in by_name.get(name, []):
                u.messages = errs
                u.missing = {m.group(1) or m.group(2) for e in errs for m in GO_MISSING_PACKAGE.finditer(e)}
                u.status = "missing" if u.missing else "errors"
        if not clean:
            return None
        # `-o /dev/null` discards every result. Without it, one main package
        # alone is written to ./b_<hash>, its own directory, and go build
        # refuses ("build output ... already exists and is a directory").
        r = run(["go", "build", "-o", os.devnull, *[f"./{n}" for n in clean]], self.dir, self.offline,
                COMPILE_TIMEOUT)
        current = None
        per: dict[str, list[str]] = {}
        for line in r.stderr.splitlines():
            m = re.match(r"^(?:\./)?(b_[0-9a-f]+)/x\.go:\d+", line)
            if m:
                current = m.group(1)
                per.setdefault(current, []).append(line)
            elif line.startswith("# "):
                current = None
            elif current and line.startswith(("\t", " ")):
                per[current].append(line)
        for name in clean:
            for u in by_name[name]:
                if name in per:
                    u.status, u.messages = "errors", ["\n".join(per[name])]
                elif r.returncode == 0 or per:
                    # go build reports every package's own errors; a package
                    # with none compiled, whatever failed elsewhere.
                    u.status = "ok"
                else:
                    u.status, u.messages = "crash", [f"go build failed (exit {r.returncode}):\n{r.stderr.strip()}"]
        return None

    @staticmethod
    def remap(text: str, unit: Unit, path: str, offset: int) -> str:
        return re.sub(
            rf"(?:\./)?{unit.name}/x\.go:(\d+)", lambda m: f"{path}:{int(m.group(1)) + offset}", text
        )


# --------------------------------------------------------------------------- the check


@dataclasses.dataclass
class Task:
    """A compiled unit and who asked for it."""

    unit: Unit
    lesson: Lesson
    line: int  # where to report: the block's fence, or 0 for an example file
    path: str  # file the generated lines map to
    offset: int  # generated line k is line k + offset of `path`
    expect_fail: bool
    block: Block | None = None
    example: Example | None = None
    nearest: list[str] = dataclasses.field(default_factory=list)


@dataclasses.dataclass
class Report:
    lessons: list[Lesson]
    errors: list[str]
    notices: list[str]
    stats: dict[str, int]

    def problems(self) -> list[str]:
        out = list(self.errors)
        for lesson in self.lessons:
            for line, message, details in sorted(lesson.problems, key=lambda p: p[0]):
                where = f"{rel(lesson.path)}:{line}" if line else rel(lesson.path)
                out.append("\n".join([f"{where}: {message}", *("    " + d for d in details)]))
        return out


def first_lines(text: str, n: int = MESSAGE_LINES) -> list[str]:
    lines = text.rstrip().split("\n")
    return lines[:n] + ([f"... ({len(lines) - n} more lines)"] if len(lines) > n else [])


def check(content: pathlib.Path, examples_root: pathlib.Path, cache: pathlib.Path, only: list[pathlib.Path],
          require: bool, repo_root: pathlib.Path = ROOT, require_pinned: bool | None = None) -> Report:
    """`require`: a missing compiler is an error, not a notice; so is one that
    is not the pinned version, unless `require_pinned` says otherwise."""
    require_pinned = require if require_pinned is None else require_pinned
    lessons, errors = discover(content, only)
    notices: list[str] = []
    stats = {"lessons": len(lessons), "blocks": 0, "compiled": 0, "excerpts": 0, "fails": 0, "fragments": 0,
             "examples": 0, "repo": 0, "tests": 0}
    tasks: list[Task] = []

    quoted: dict[pathlib.Path, Example] = {}
    for lesson in lessons:
        examples = examples_for(examples_root, lesson)
        for b in lesson.blocks:
            stats["blocks"] += 1
            if b.repo is not None:
                if repo_excerpt(b, repo_root, quoted):
                    stats["repo"] += 1
                continue
            if b.mode == "fragment":
                stats["fragments"] += 1
                continue
            norm = normalize(b.code.split("\n"))
            if not norm:
                lesson.problem(b.line, f"{b.label} is empty")
                continue
            hits = [ex for ex in examples if ex.lang == b.lang and ex.fails == (b.mode == "fails")
                    and ex.matches(norm) is not None]
            for ex in hits:
                ex.excerpted = True
            if hits:
                stats["excerpts"] += 1
                if b.mode == "fails":
                    stats["fails"] += 1
                continue
            other = next((ex for ex in examples if ex.lang == b.lang and ex.fails != (b.mode == "fails")
                          and ex.matches(norm) is not None), None)
            pool = [ex for ex in examples if ex.fails == (b.mode == "fails")]
            if b.lang == "go" and not GO_PACKAGE.search(b.code):
                msg = f"{b.label} is not an excerpt of an example file in {rel(examples_root / lesson.slug)}/"
                msg += " and has no `package` clause to compile on its own"
                details = near_miss(b, pool)
                if other:
                    details.append(hint(b, other))
                lesson.problem(b.line, msg, details)
                continue
            t = Task(Unit(b.lang, b.code), lesson, b.line, rel(lesson.path), b.line, b.mode == "fails", block=b)
            t.nearest = near_miss(b, pool)
            if other:
                t.nearest.append(hint(b, other))
            tasks.append(t)
        for ex in examples:
            stats["examples"] += 1
            if ex.aux is not None:
                lesson.aux.append(ex.path.name)
                if not ex.aux:
                    lesson.problem(0, f"{rel(ex.path)}: `// aux:` needs a reason (what the lesson shows of this program)")
            tasks.append(Task(Unit(ex.lang, ex.code), lesson, 0, rel(ex.path), 0, ex.fails, example=ex))

    if not only:
        orphans(content, examples_root, lessons, errors)

    compilers = {"rust": Rust(cache, examples_root, rust_bin(pinned(Rust.pin))), "go": Go(cache, examples_root)}
    batches: dict[str, list[Unit]] = {}
    for t in tasks:
        batches.setdefault(t.unit.lang, []).append(t.unit)
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        futures = {}
        for lang, units in batches.items():
            c = compilers[lang]
            if not c.available():
                for u in units:
                    u.status = "skipped"
                if require:
                    errors.append(f"{c.tool} is not on PATH (--require): {len(units)} {lang} block(s) and file(s) not compiled")
                else:
                    notices.append(f"notice: {c.tool} not on PATH: {len(units)} {lang} block(s) and file(s) not compiled")
                continue
            want, have = pinned(c.pin), c.version()
            if have != want:
                what = (f"{lang} is compiled with {have or 'an unknown version'}, not the pinned {want}"
                        f" (crates/builder/toolchain/{c.pin}) that learners' code is compiled with")
                if require_pinned:
                    for u in units:
                        u.status = "skipped"
                    errors.append(f"{what} (--require): {len(units)} {lang} block(s) and file(s) not compiled")
                    continue
                notices.append(f"notice: {what}: results may differ from production")
            futures[lang] = pool.submit(c.compile, units)
        for lang, f in futures.items():
            if err := f.result():
                errors.append(f"{lang}: {err}")
                for u in batches[lang]:
                    if u.status == "pending":
                        u.status = "skipped"

    for t in tasks:
        judge(t, compilers[t.unit.lang], stats)

    for lesson in lessons:
        n = sum(1 for b in lesson.blocks if b.lang in LANGS)
        frags = sum(1 for b in lesson.blocks if b.mode == "fragment")
        if n and frags > FRAGMENT_MAX_RATIO * n:
            lesson.problem(0, f"{frags} of {n} rust/go blocks are fragments; at most {FRAGMENT_MAX_RATIO:.0%} may be"
                              " (make them excerpts of an example file)")
    return Report(lessons, errors, notices, stats)


def repo_file(root: pathlib.Path, path: str) -> tuple[pathlib.Path | None, str | None]:
    """The file a `repo:` path names, or why it may not be quoted."""
    pure = pathlib.PurePosixPath(path)
    if not path or pure.is_absolute() or "\\" in path or ".." in pure.parts:
        return None, f"`repo:{path}` must be a path relative to the repository root, without `..`"
    if REPO_EXCLUDED & set(pure.parts):
        return None, f"`repo:{path}` is under {', '.join(sorted(REPO_EXCLUDED & set(pure.parts)))}/, which is not source"
    root = root.resolve()
    full = (root / pure).resolve()  # symlinks followed: the target must be inside too
    if root not in full.parents:
        return None, f"`repo:{path}` is outside the repository"
    if REPO_EXCLUDED & set(full.relative_to(root).parts):
        return None, f"`repo:{path}` resolves to {full.relative_to(root)}, which is not source"
    if not full.is_file():
        return None, f"`repo:{path}`: no such file in the repository"
    return full, None


def repo_excerpt(b: Block, root: pathlib.Path, quoted: dict[pathlib.Path, Example]) -> bool:
    """True when `b` is an excerpt of the repository file it names; else a problem."""
    full, error = repo_file(root, b.repo or "")
    if error or full is None:
        b.lesson.problem(b.line, f"{b.lang} block{' in ' + b.where if b.where else ''}: {error}")
        return False
    norm = normalize(b.code.split("\n"))
    if not norm:
        b.lesson.problem(b.line, f"{b.label} is empty")
        return False
    if full not in quoted:
        quoted[full] = Example(full, b.lang, False, full.read_text(errors="replace"))
    ex = quoted[full]
    if ex.matches(norm) is not None:
        return True
    ex.lang = b.lang  # near_miss compares like with like
    b.lesson.problem(b.line, f"{b.label} is no longer an excerpt of {b.repo}: the quoted file has changed,"
                             " so update the lesson's quote (and what it says about it)", near_miss(b, [ex]))
    return False


def hint(b: Block, ex: Example) -> str:
    if ex.fails:
        return f"it is an excerpt of {rel(ex.path)}, which must not compile: mark the block `{b.lang} fails`"
    return f"it is an excerpt of {rel(ex.path)}, which compiles: drop `fails`, or excerpt a `.fails` file"


def judge(t: Task, compiler, stats: dict[str, int]) -> None:
    u, lesson = t.unit, t.lesson
    if t.example and not t.example.excerpted and t.example.aux is None:  # matching needs no compiler
        lesson.problem(0, f"{t.path} is stale: no block in the lesson is an excerpt of it (a program the lesson"
                          " shows only through its output starts with a `// aux: <reason>` line)")
    if u.status == "skipped":
        return
    what = t.block.label if t.block else f"example file {t.path}"

    def shown(messages: list[str]) -> list[str]:
        out = [ln for m in messages[:1] for ln in first_lines(compiler.remap(m, u, t.path, t.offset))]
        return out + ([f"(and {len(messages) - 1} more error(s))"] if len(messages) > 1 else [])

    msgs = shown(u.messages)
    line = t.line
    if u.status == "crash":
        lesson.problem(line, f"{what}: the toolchain failed, not the code", msgs)
        return
    if u.status == "missing":
        manifest = "solutions/examples/rust/Cargo.toml" if u.lang == "rust" else "solutions/examples/go/go.mod"
        names = ", ".join(sorted(u.missing))
        verb = "fails only because" if t.expect_fail else "does not compile because"
        lesson.problem(line, f"{what} {verb} {names} is not a dependency in {manifest}", msgs)
        return
    if u.status == "database":
        fix = "mark the block `fragment`" if t.block else "show the code in a `fragment` block, not an example file"
        lesson.problem(line, f"{what} uses sqlx's compile-time-checked query macros, which need a database at build"
                             f" time, and this check never connects to one: {fix}, with the output the lesson shows"
                             " taken from a real build", msgs)
        return
    if t.expect_fail:
        if u.status == "ok":
            extra = [] if t.example else t.nearest
            lesson.problem(line, f"{what} compiles, but it is marked to fail", extra)
        elif t.block:
            stats["fails"] += 1
        return
    if u.status == "ok":
        if u.test_messages:
            lesson.problem(line, f"{what} compiles, but its test code does not (compiled in test mode, as"
                                 " `cargo test` would, never run)", shown(u.test_messages))
            return
        if t.block:
            stats["compiled"] += 1
        if u.tests:
            stats["tests"] += 1
        return
    if t.block:
        msg = f"{what} does not compile on its own and is not an excerpt of an example file"
        lesson.problem(line, msg, msgs + t.nearest)
    else:
        lesson.problem(line, f"{what} does not compile", msgs)


def orphans(content: pathlib.Path, examples_root: pathlib.Path, lessons: list[Lesson], errors: list[str]) -> None:
    """Example directories with no lesson (a renamed slug leaves one behind)."""
    known = {lesson.slug for lesson in lessons}
    for track in TRACKS:
        base = examples_root / track
        if not base.is_dir():
            continue
        for d in sorted(p for p in base.glob("*/*") if p.is_dir()):
            if any(d.glob("*.rs")) or any(d.glob("*.go")):
                slug = d.relative_to(examples_root).as_posix()
                if slug not in known:
                    errors.append(f"{rel(d)}: example files for lesson '{slug}', which does not exist")


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("lessons", nargs="*", type=pathlib.Path, help="lesson files or directories (default: all)")
    ap.add_argument("--require", action="store_true",
                    help="fail, not skip, when cargo or go is missing or not the pinned version")
    ap.add_argument("--content", type=pathlib.Path, default=ROOT / "content" / "tracks")
    ap.add_argument("--examples", type=pathlib.Path, default=ROOT / "solutions" / "examples")
    ap.add_argument("--cache-dir", type=pathlib.Path,
                    default=pathlib.Path(os.environ.get("CODE_BLOCKS_CACHE") or ROOT / "target" / "code-blocks"))
    ap.add_argument("--repo", type=pathlib.Path, default=ROOT, help="root that `repo:` paths are relative to")
    ap.add_argument("-v", "--verbose", action="store_true", help="a line per lesson")
    args = ap.parse_args(argv)

    report = check(args.content, args.examples, args.cache_dir.resolve(), args.lessons, args.require, args.repo)
    for n in report.notices:
        print(n)
    for lesson in report.lessons:
        frags = sum(1 for b in lesson.blocks if b.mode == "fragment")
        if args.verbose or frags:
            repo = sum(1 for b in lesson.blocks if b.repo is not None)
            aux = f", aux: {', '.join(lesson.aux)}" if lesson.aux else ""
            print(f"{rel(lesson.path)}: {len(lesson.blocks)} blocks, {frags} fragment(s), {repo} repo{aux}")
    problems = report.problems()
    for p in problems:
        print(p)
    s = report.stats
    print(f"{s['lessons']} lessons, {s['blocks']} blocks: {s['compiled']} compiled, {s['excerpts']} excerpts matched,"
          f" {s['fails']} fails verified, {s['repo']} repo excerpts, {s['fragments']} fragments;"
          f" {s['examples']} example files; {s['tests']} with test code, compiled in test mode too;"
          f" {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
