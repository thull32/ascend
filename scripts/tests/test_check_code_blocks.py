"""Tests for scripts/check_code_blocks.py, on a small content tree built in a
temporary directory, compiled for real (one cargo and one go run for all of
it, in the checker's usual cache directory, so a warm run takes seconds).

    python3 -m unittest discover -s scripts/tests

Skipped without cargo and go on PATH, unless CODE_BLOCKS_REQUIRE=1 (CI).
"""
from __future__ import annotations

import json
import os
import pathlib
import shutil
import sys
import tempfile
import textwrap
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

import check_code_blocks as ccb

HAVE_TOOLS = shutil.which("cargo") is not None and shutil.which("go") is not None
REQUIRED = os.environ.get("CODE_BLOCKS_REQUIRE") == "1"
T = "```"


def md(text: str) -> str:
    return textwrap.dedent(text).lstrip("\n")


# Each lesson exercises one rule; the file name is the key in `problems`.
LESSONS = {
    "a-passes.md": md(f"""
        ---
        slug: passes
        title: Passes
        ---
        A program that stands alone:

        {T}rust
        fn main() {{
            let unused = 1; // a warning, which never fails a block
            println!("hi");
        }}
        {T}

        A library (no `fn main`), using a blessed crate:

        {T}rust
        #[derive(Debug, thiserror::Error)]
        pub enum E {{
            #[error("bad")]
            Bad,
        }}
        {T}

        A Go program that stands alone:

        {T}go
        package main

        import "fmt"

        func main() {{ fmt.Println("hi") }}
        {T}

        1. An excerpt inside a list item, with the file's indent removed:

            {T}go
            if n > 0 {{
            	return n
            }}
            {T}

        A real compile error, marked:

        {T}rust fails
        pub fn f() -> u32 {{
            "not a number"
        }}
        {T}

        An excerpt of a `.fails.go` file:

        {T}go fails
        	var x int = "s"
        {T}

        A fragment, one of eight blocks:

        {T}go fragment
        defer t.Stop()
        {T}

        An exercise's nested fences are not checked:

        {T}exercise
        id: ignored
        prompt: |
          Broken on purpose:

          {T}rust
          fn main() {{ this is not rust }}
          {T}
        {T}

        {T}quiz
        - q: |-
            What does this print?

            {T}go
            	fmt.Println(n)
            {T}
          options: ["a", "b"]
          answer: 0
          explanation: Because.
        {T}
        """),
    "b-near-miss.md": md(f"""
        ---
        slug: near-miss
        title: Near miss
        ---
        {T}go
        if n > 0 {{
        	return n + 1
        }}
        {T}
        """),
    "c-fails-compiles.md": md(f"""
        ---
        slug: fails-compiles
        title: Fails but compiles
        ---
        {T}rust fails
        pub fn f() -> u32 {{
            1
        }}
        {T}
        """),
    "d-fails-crate.md": md(f"""
        ---
        slug: fails-crate
        title: Fails for want of a crate
        ---
        {T}rust fails
        use no_such_crate::Thing;

        pub fn f() -> Thing {{
            Thing::new()
        }}
        {T}
        """),
    "h-go-missing.md": md(f"""
        ---
        slug: go-missing
        title: A Go package the module does not provide
        ---
        {T}go fails
        package main

        import "example.com/nope"

        func main() {{ nope.X() }}
        {T}

        {T}go
        package main

        func main() {{
        	x := 1
        }}
        {T}
        """),
    "i-aux.md": md(f"""
        ---
        slug: aux
        title: Programs shown through their output
        ---
        {T}go
        	n := measure()
        {T}
        """),
    "j-repo.md": md(f"""
        ---
        slug: repo
        title: Quoting the repository
        ---
        {T}rust repo:crates/api/src/error.rs
        let status = match &self {{
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }};
        {T}

        {T}rust repo:crates/api/src/error.rs
        let status = match &self {{
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Internal(_) => StatusCode::BAD_GATEWAY,
        }};
        {T}

        {T}ts repo:web/src/lib/api.ts
        export async function post(path: string, body: unknown): Promise<Response> {{
        {T}

        {T}ts
        not checked: no repo word, not rust or go
        {T}

        {T}rust repo:../outside.rs
        pub fn outside() {{}}
        {T}

        {T}rust repo:/etc/hostname
        x
        {T}

        {T}rust repo:link.rs
        pub fn outside() {{}}
        {T}

        {T}rust repo:target/debug/x.rs
        pub fn built() {{}}
        {T}

        {T}rust repo:crates/api/src/missing.rs
        x
        {T}

        {T}rust fragment repo:crates/api/src/error.rs
        x
        {T}

        {T}quiz
        - q: |-
            Which header does this send?

            {T}ts repo:web/src/lib/api.ts
            return fetch(path, {{ method: "POST", headers: {{ "x-csrf": csrf() }}, body: JSON.stringify(body) }});
            {T}
          options: ["a", "b"]
          answer: 0
          explanation: Because.
        {T}
        """),
    "e-stale.md": md(f"""
        ---
        slug: stale
        title: Stale example
        ---
        {T}go
        package main

        func main() {{ println("hi") }}
        {T}
        """),
    "f-fragments.md": md(f"""
        ---
        slug: fragments
        title: Too many fragments
        ---
        {T}rust fragment
        x?
        {T}

        {T}rust fragment
        y?
        {T}

        {T}rust
        pub fn ok() {{}}
        {T}
        """),
    "g-quiz.md": md(f"""
        ---
        slug: quiz
        title: Quiz code is checked
        ---
        {T}rust
        pub fn ok() {{}}
        {T}

        {T}quiz
        - q: |-
            Does this compile?

            {T}rust
            pub fn f() -> u32 {{ "no" }}
            {T}
          options: ["yes", "no"]
          answer: 1
          explanation: |-
            It does not; this does:

            {T}rust
            pub fn f() -> u32 {{ 1 }}
            {T}
        {T}
        """),
    "k-tests.md": md(f"""
        ---
        slug: tests
        title: Test code is compiled in test mode
        ---
        A program whose `main` is unused in test mode (a warning, not a problem):

        {T}rust
        fn main() {{}}

        #[cfg(test)]
        mod tests {{
            #[test]
            fn adds() {{
                assert_eq!(1 + 1, 2);
            }}
        }}
        {T}

        {T}rust
        pub async fn one() -> u32 {{ 1 }}

        #[tokio::test]
        async fn is_one() {{
            assert_eq!(one().await, 1);
        }}
        {T}

        Compiles, but its test does not:

        {T}rust
        pub fn f() -> u32 {{ 1 }}

        #[cfg(test)]
        mod tests {{
            #[test]
            fn wrong() {{
                let s: String = super::f();
            }}
        }}
        {T}

        `fails` still means the normal build fails, whatever the tests do:

        {T}rust fails
        pub fn f() -> u32 {{ "no" }}

        #[test]
        fn t() {{}}
        {T}
        """),
}

REPO_FILES = {
    "crates/api/src/error.rs": md("""
        impl IntoResponse for AppError {
            fn into_response(self) -> Response {
                let status = match &self {
                    AppError::NotFound => StatusCode::NOT_FOUND,
                    AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
                };
                (status, self.to_string()).into_response()
            }
        }
        """),
    "web/src/lib/api.ts": md("""
        export async function post(path: string, body: unknown): Promise<Response> {
          return fetch(path, { method: "POST", headers: { "x-csrf": token() }, body: JSON.stringify(body) });
        }
        """),
    "target/debug/x.rs": "pub fn built() {}\n",
}

EXAMPLES = {
    "passes/count.go": md("""
        package main

        func count(n int) int {
        	if n > 0 {
        		return n
        	}
        	return 0
        }

        func main() { _ = count(1) }
        """),
    "passes/wrong_type.fails.go": md("""
        package main

        func main() {
        	var x int = "s"
        	_ = x
        }
        """),
    "passes/quiz.go": md("""
        package main

        import "fmt"

        func main() {
        	n := 1
        	fmt.Println(n)
        }
        """),
    "near-miss/count.go": md("""
        package main

        func count(n int) int {
        	if n > 0 {
        		return n
        	}
        	return 0
        }

        func main() { _ = count(1) }
        """),
    "aux/measure.go": md("""
        // aux: measures something; the lesson shows only its output
        package main

        func main() {}
        """),
    "aux/excerpted.go": md("""
        // aux: excerpted all the same, which is allowed
        package main

        func measure() int { return 1 }

        func main() {
        	n := measure()
        	_ = n
        }
        """),
    "aux/no_reason.go": md("""
        // aux:
        package main

        func main() {}
        """),
    "stale/unused.go": md("""
        package main

        func main() {}

        // Nothing in the lesson shows this file.
        func unused() {}
        """),
}


@unittest.skipUnless(HAVE_TOOLS or REQUIRED, "cargo and go are not both on PATH")
class CheckCodeBlocks(unittest.TestCase):
    report: ccb.Report
    problems: dict[str, list[str]]

    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = pathlib.Path(tempfile.mkdtemp(prefix="code-blocks-test-"))
        content = cls.tmp / "content" / "tracks"
        module = content / "17-go" / "01-basics"
        module.mkdir(parents=True)
        (content / "17-go" / "track.md").write_text("---\nslug: go\ntitle: Go\nelective: true\n---\nGo.\n")
        (module / "module.md").write_text("---\nslug: basics\ntitle: Basics\n---\nBasics.\n")
        # Not a language track (no `elective: true`): never read.
        other = content / "01-other" / "01-m"
        other.mkdir(parents=True)
        (content / "01-other" / "track.md").write_text("---\nslug: rust\ntitle: Not elective\n---\n")
        (other / "module.md").write_text("---\nslug: m\ntitle: M\n---\n")
        (other / "x.md").write_text(md(f"""
            ---
            slug: x
            title: X
            ---
            {T}rust
            this would not compile
            {T}
            """))
        for name, text in LESSONS.items():
            (module / name).write_text(text)
        examples = cls.tmp / "examples"
        for lang, files in (("rust", ["Cargo.toml", "Cargo.lock", "lib.rs"]), ("go", ["go.mod", "go.sum"])):
            (examples / lang).mkdir(parents=True)
            for f in files:
                shutil.copy(ROOT / "solutions" / "examples" / lang / f, examples / lang / f)
        for rel_path, text in EXAMPLES.items():
            p = examples / "go" / "basics" / rel_path
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text)
        cache = pathlib.Path(os.environ.get("CODE_BLOCKS_CACHE") or ROOT / "target" / "code-blocks")
        repo = cls.tmp / "repo"
        for rel_path, text in REPO_FILES.items():
            (repo / rel_path).parent.mkdir(parents=True, exist_ok=True)
            (repo / rel_path).write_text(text)
        (cls.tmp / "outside.rs").write_text("pub fn outside() {}\n")
        (repo / "link.rs").symlink_to(cls.tmp / "outside.rs")
        # What the checker makes of blocks; which compiler versions it accepts
        # is PinnedToolchains' business.
        cls.report = ccb.check(content, examples, cache, [], require=True, repo_root=repo, require_pinned=False)
        cls.problems = {}
        for lesson in cls.report.lessons:
            cls.problems[lesson.path.name] = [
                "\n".join([f"{line}: {msg}", *details]) for line, msg, details in lesson.problems
            ]

    @classmethod
    def tearDownClass(cls) -> None:
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def only(self, lesson: str) -> str:
        found = self.problems[lesson]
        self.assertEqual(len(found), 1, found)
        return found[0]

    def test_only_language_tracks_are_read(self):
        self.assertEqual(sorted(self.problems), sorted(LESSONS))
        self.assertEqual(self.report.errors, [])

    def test_standalone_lib_excerpt_fails_fragment_and_quiz_pass(self):
        self.assertEqual(self.problems["a-passes.md"], [])
        lesson = next(x for x in self.report.lessons if x.path.name == "a-passes.md")
        # The exercise's nested rust block is not a block; the quiz's go block is.
        self.assertEqual(
            [(b.lang, b.mode, b.where) for b in lesson.blocks],
            [("rust", "", ""), ("rust", "", ""), ("go", "", ""), ("go", "", ""), ("rust", "fails", ""),
             ("go", "fails", ""), ("go", "fragment", ""), ("go", "", "quiz question 1 (q)")],
        )
        # The quiz block is reported at its inner fence's line in the lesson.
        text = lesson.path.read_text().split("\n")
        self.assertEqual(text[lesson.blocks[-1].line - 1].strip(), "```go")

    def test_near_miss_names_the_differing_line(self):
        found = self.problems["b-near-miss.md"]
        # count.go is then stale too: nothing excerpts it.
        self.assertEqual(len(found), 2, found)
        self.assertIn("count.go is stale", found[1])
        p = found[0]
        self.assertIn("not an excerpt", p)
        self.assertIn("nearest excerpt: ", p)
        self.assertIn("count.go:4 (2 of 3 lines match)", p)
        self.assertIn("block:   '\\treturn n + 1'", p)
        self.assertIn("example: '\\treturn n'", p)

    def test_a_fails_block_that_compiles_is_an_error(self):
        self.assertIn("rust fails block compiles, but it is marked to fail", self.only("c-fails-compiles.md"))

    def test_a_fails_block_missing_a_crate_is_an_error(self):
        p = self.only("d-fails-crate.md")
        self.assertIn("fails only because no_such_crate is not a dependency", p)
        self.assertIn("d-fails-crate.md:6:", p)  # the compiler's location, mapped to the lesson

    def test_go_missing_package_and_compile_error(self):
        found = self.problems["h-go-missing.md"]
        self.assertEqual(len(found), 2, found)
        self.assertIn("go fails block fails only because example.com/nope is not a dependency", found[0])
        self.assertIn("h-go-missing.md:17:2: declared and not used: x", found[1])

    def test_repo_quotes(self):
        found = sorted(self.problems["j-repo.md"], key=lambda p: int(p.split(":")[0]))
        lesson = next(x for x in self.report.lessons if x.path.name == "j-repo.md")
        # Every block with a `repo:` word, in any language, and no other ts block.
        self.assertEqual([(b.lang, b.repo) for b in lesson.blocks],
                         [("rust", "crates/api/src/error.rs"), ("rust", "crates/api/src/error.rs"),
                          ("ts", "web/src/lib/api.ts"), ("rust", "../outside.rs"), ("rust", "/etc/hostname"),
                          ("rust", "link.rs"), ("rust", "target/debug/x.rs"), ("rust", "crates/api/src/missing.rs"),
                          ("ts", "web/src/lib/api.ts")])
        self.assertEqual(len(found), 8, found)
        stale, outside, absolute, link, target, missing, both, quiz = found
        self.assertTrue(stale.startswith("12: rust repo:crates/api/src/error.rs block is no longer an excerpt"), stale)
        self.assertIn("the quoted file has changed", stale)
        self.assertIn("error.rs:3 (3 of 4 lines match)", stale)
        self.assertIn("block:   '    AppError::Internal(_) => StatusCode::BAD_GATEWAY,'", stale)
        self.assertIn("example: '    AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,'", stale)
        self.assertIn("without `..`", outside)
        self.assertIn("without `..`", absolute)
        self.assertIn("outside the repository", link)
        self.assertIn("target/, which is not source", target)
        self.assertIn("no such file in the repository", missing)
        self.assertIn("cannot also be `fails` or `fragment`", both)
        self.assertIn("ts repo:web/src/lib/api.ts block in quiz question 1 (q) is no longer an excerpt", quiz)
        # The matching rust and ts quotes pass, are counted, and are not compiled.
        self.assertEqual(self.report.stats["repo"], 2)

    def test_a_stale_example_file_is_an_error(self):
        p = self.only("e-stale.md")
        self.assertIn("unused.go is stale", p)
        self.assertIn("`// aux: <reason>`", p)  # says how to keep it

    def test_aux_files_need_no_excerpt_but_a_reason(self):
        p = self.only("i-aux.md")
        self.assertIn("no_reason.go: `// aux:` needs a reason", p)
        lesson = next(x for x in self.report.lessons if x.path.name == "i-aux.md")
        self.assertEqual(lesson.aux, ["excerpted.go", "measure.go", "no_reason.go"])

    def test_too_many_fragments(self):
        self.assertIn("2 of 3 rust/go blocks are fragments", self.only("f-fragments.md"))

    def test_quiz_code_is_compiled_and_located(self):
        p = self.only("g-quiz.md")
        self.assertTrue(p.startswith("13: rust block in quiz question 1 (q) does not compile"), p)
        self.assertIn("g-quiz.md:14:", p)

    def test_test_code_is_compiled_in_test_mode(self):
        p = self.only("k-tests.md")
        self.assertTrue(p.startswith("30: rust block compiles, but its test code does not (compiled in test mode"), p)
        self.assertIn("k-tests.md:37:25", p)  # the compiler's location, mapped to the lesson
        self.assertIn("mismatched types", p)
        # The two that pass, and nothing else here has test code.
        self.assertEqual(self.report.stats["tests"], 2)

    def test_info_strings(self):
        self.assertEqual(ccb.classify("rust"), ("rust", "", None, None))
        self.assertEqual(ccb.classify("go fails"), ("go", "fails", None, None))
        self.assertEqual(ccb.classify("ts repo:web/a.ts"), ("ts", "", "web/a.ts", None))
        self.assertIsNone(ccb.classify("python"))
        self.assertIsNone(ccb.classify("ts"))
        self.assertIsNotNone(ccb.classify("rust ignore")[3])
        self.assertIsNotNone(ccb.classify("rust fails fragment")[3])
        self.assertIsNotNone(ccb.classify("rust fails repo:a.rs")[3])
        self.assertIsNotNone(ccb.classify("rust repo:a.rs repo:b.rs")[3])


@unittest.skipUnless(shutil.which("go") is not None or REQUIRED, "go is not on PATH")
class OneGoTarget(unittest.TestCase):
    """A single main package is all go build gets: it must not try to write
    the program over the package's own directory."""

    def test_one_main_package(self):
        tmp = pathlib.Path(tempfile.mkdtemp(prefix="code-blocks-one-go-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        content = tmp / "content" / "tracks"
        module = content / "17-go" / "01-basics"
        module.mkdir(parents=True)
        (content / "17-go" / "track.md").write_text("---\nslug: go\ntitle: Go\nelective: true\n---\nGo.\n")
        (module / "module.md").write_text("---\nslug: basics\ntitle: Basics\n---\nBasics.\n")
        (module / "01-one.md").write_text(md(f"""
            ---
            slug: one
            title: One program
            ---
            {T}go
            	fmt.Println("one")
            {T}
            """))
        examples = tmp / "examples"
        (examples / "go" / "basics" / "one").mkdir(parents=True)
        for f in ("go.mod", "go.sum"):
            shutil.copy(ROOT / "solutions" / "examples" / "go" / f, examples / "go" / f)
        (examples / "go" / "basics" / "one" / "main.go").write_text(md("""
            package main

            import "fmt"

            func main() {
            	fmt.Println("one")
            }
            """))
        cache = pathlib.Path(os.environ.get("CODE_BLOCKS_CACHE") or ROOT / "target" / "code-blocks")
        report = ccb.check(content, examples, cache, [], require=True, repo_root=tmp, require_pinned=False)
        self.assertEqual(report.problems(), [])
        self.assertEqual((report.stats["excerpts"], report.stats["examples"]), (1, 1))


class Excerpts(unittest.TestCase):
    """Matching rules that need no compiler."""

    def example(self, code: str) -> ccb.Example:
        return ccb.Example(pathlib.Path("x.go"), "go", False, code)

    def test_edges_trailing_space_and_indent(self):
        ex = self.example("func f() {\n\tif x {\n\t\ty()  \n\n\t\tz()\n\t}\n}\n")
        self.assertEqual(ex.matches(ccb.normalize(["", "if x {", "\ty()", "", "\tz()", "}", ""])), 1)
        self.assertEqual(ex.matches(ccb.normalize(["    y()", "", "    z()"])), 2)  # both sides dedented
        self.assertEqual(ex.matches(ccb.normalize(["if x {", "    y()", "", "    z()", "}"])), None)  # not tabs
        self.assertEqual(ex.matches(ccb.normalize(["\t\ty()", "\t\tz()"])), None)  # inner blank line kept

    def test_near_miss_names_an_elision(self):
        ex = self.example("a\nb\nc\nd\ne\nf\n")
        block = ccb.Block(ccb.Lesson(pathlib.Path("x.md"), "t/m/x"), "go", "", 1, "a\nb\n// ...\ne\nf\n")
        out = ccb.near_miss(block, [ex])
        self.assertIn("an excerpt is consecutive lines, with nothing left out", out[-1])

    def test_nested_fences_in_special_blocks(self):
        lines = md(f"""
            {T}quiz
            - q: |
                {T}rust
                x
                {T}
            {T}
            {T}rust
            y
            {T}
            """).split("\n")
        found = list(ccb.scan(lines))
        self.assertEqual([(f.info, f.line, special) for f, special in found], [("quiz", 1, True), ("rust", 7, False)])
        self.assertEqual(found[1][0].code, "y\n")


class TestCode(unittest.TestCase):
    """Which Rust code is also compiled in test mode, and what that costs. Needs no compiler."""

    def test_detection(self):
        has = [
            "#[test]\nfn t() {}",
            "#[cfg(test)]\nmod tests {}",
            "#[cfg(all(test, unix))]\nmod tests {}",
            "#[cfg_attr(test, derive(Debug))]\nstruct S;",
            "fn f() -> bool { cfg!(test) }",
            "#[tokio::test]\nasync fn t() {}",
            "#[tokio::test(flavor = \"multi_thread\", worker_threads = 2)]\nasync fn t() {}",
            "#[ sqlx :: test ]\nasync fn t() {}",
            "#[rstest]\nfn t() {}",
            "#[test_case(1)]\nfn t(n: u32) {}",
            "#[should_panic]\nfn t() {}",
            "    #[test]\n    fn indented() {}",
        ]
        hasnt = [
            "fn main() {}",
            "fn test() {}\nfn main() { test() }",  # a function named test is not test code
            "#[derive(Debug)]\nstruct Test;",
            "// tests are elsewhere\nfn f() {}",
            "#[cfg(unix)]\nfn f() {}",
        ]
        for code in has:
            self.assertTrue(ccb.Unit("rust", code).tests, code)
        for code in hasnt:
            self.assertFalse(ccb.Unit("rust", code).tests, code)
        self.assertFalse(ccb.Unit("go", "package main\n\n// #[test]\nfunc main() {}\n").tests)

    def test_a_second_pass_only_for_code_with_tests(self):
        tmp = pathlib.Path(tempfile.mkdtemp(prefix="code-blocks-tests-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        plain = ccb.Unit("rust", "pub fn f() {}\n")
        tested = ccb.Unit("rust", "pub fn f() {}\n\n#[test]\nfn t() {}\n")
        broken = ccb.Unit("rust", "pub fn f() -> u32 { \"no\" }\n\n#[test]\nfn t() {}\n")
        cmds = []

        def fake_run(cmd, cwd, env, timeout):
            cmds.append(cmd)
            lines = [{"reason": "compiler-artifact", "target": {"name": u.name}} for u in (plain, tested)]
            lines.append({"reason": "compiler-message", "target": {"name": broken.name}, "message": {
                "level": "error", "message": "mismatched types", "rendered": "error: mismatched types", "code": None,
                "spans": [{"file_name": f"blocks/{broken.name}.rs", "label": None}], "children": []}})
            return ccb.subprocess.CompletedProcess(cmd, 101, "\n".join(json.dumps(x) for x in lines), "")

        rust = ccb.Rust(tmp / "cache", ROOT / "solutions" / "examples", tmp / "bin")
        with mock.patch.object(ccb.Rust, "fetch", return_value=None), mock.patch.object(ccb, "run", fake_run):
            rust.compile([plain])
            self.assertEqual(len(cmds), 1)  # no test code: one cargo check, as before
            cmds.clear()
            rust.compile([plain, tested, broken])
        self.assertEqual(len(cmds), 2, cmds)
        test_args = cmds[1][cmds[1].index("check") + 1: cmds[1].index("--keep-going")]
        # Only what has test code and compiled: `broken` is already reported.
        self.assertEqual(test_args, ["--profile", "test", "--example", tested.name])
        self.assertEqual((tested.status, tested.test_messages), ("ok", []))
        self.assertEqual(broken.status, "errors")


class NoDatabase(unittest.TestCase):
    """The toolchains never see a database URL or a secret, and sqlx's query
    macros run offline; code using them is told to be a fragment. Needs no
    compiler."""

    PARENT = {
        "DATABASE_URL": "postgres://u:p@localhost:5433/db",
        "TEST_DATABASE_URL": "postgres://u:p@localhost:5433/test",
        "REDIS_URL": "redis://localhost",
        "GITHUB_TOKEN": "t",
        "AWS_SECRET_ACCESS_KEY": "k",
        "SESSION_SECRET": "s",
        "PGPASSWORD": "p",
        "SQLX_OFFLINE": "false",
        "SQLX_OFFLINE_DIR": "/somewhere/.sqlx",
        "CODE_BLOCKS_TEST_KEPT": "1",
    }

    def setUp(self) -> None:
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="code-blocks-env-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def assertHermetic(self, env: dict) -> None:
        # Names only: a failure must not print the environment's values.
        self.assertEqual([k for k in self.PARENT if k in env], ["SQLX_OFFLINE", "SQLX_OFFLINE_DIR",
                                                                "CODE_BLOCKS_TEST_KEPT"])
        self.assertEqual([k for k in env if k.endswith(ccb.SECRET_SUFFIXES)], [])
        self.assertEqual(env["SQLX_OFFLINE"], "true")
        self.assertEqual(env["CODE_BLOCKS_TEST_KEPT"], "1")  # anything else is kept

    def test_every_toolchain_environment_is_without_secrets_and_offline(self):
        seen = []

        def fake_run(cmd, **kwargs):
            seen.append(kwargs["env"])
            return ccb.subprocess.CompletedProcess(cmd, 1, "", "")

        with mock.patch.dict(os.environ, self.PARENT), mock.patch.object(ccb.shutil, "which", return_value="/x"), \
                mock.patch.object(ccb.subprocess, "run", fake_run):
            ccb.rust_bin("1.0.0")  # `rustup which`
            rust = ccb.Rust(self.tmp / "cache", self.tmp, self.tmp / "bin")
            go = ccb.Go(self.tmp / "cache", self.tmp)
        self.assertEqual(len(seen), 1)
        for env in (seen[0], rust.env, go.env, go.offline):
            self.assertHermetic(env)
        # sqlx's query cache is the generated project's, which never exists.
        self.assertEqual(rust.env["SQLX_OFFLINE_DIR"], str(self.tmp / "cache" / "rust" / ".sqlx"))

    def compile_with_sqlx_error(self, code: str) -> ccb.Unit:
        """Rust.compile on cargo output as sqlx 0.9.0's query! gives it offline."""
        u = ccb.Unit("rust", code)
        sqlx_src = "/cargo/registry/src/index.crates.io-x/sqlx-0.9.0/src/macros/mod.rs"
        message = {
            "level": "error",
            "message": f"{ccb.SQLX_OFFLINE_ERROR}, run `cargo sqlx prepare` to update the query cache or unset"
                       " `SQLX_OFFLINE`",
            "rendered": f"error: {ccb.SQLX_OFFLINE_ERROR}\n --> blocks/{u.name}.rs:2:15\n",
            "code": None,
            "spans": [{"file_name": sqlx_src, "label": None}],
            "children": [],
        }
        out = json.dumps({"reason": "compiler-message", "target": {"name": u.name}, "message": message})
        rust = ccb.Rust(self.tmp / "cache", ROOT / "solutions" / "examples", self.tmp / "bin")
        with mock.patch.object(ccb.Rust, "fetch", return_value=None), \
                mock.patch.object(ccb, "run", return_value=ccb.subprocess.CompletedProcess([], 101, out, "")):
            self.assertIsNone(rust.compile([u]))
        return u

    def test_sqlx_offline_error_says_to_make_a_fragment(self):
        code = "pub async fn f(p: &sqlx::PgPool) {\n    sqlx::query!(\"SELECT 1\").fetch_one(p).await.unwrap();\n}\n"
        u = self.compile_with_sqlx_error(code)
        self.assertEqual(u.status, "database")  # not "crash": the error is at sqlx's source
        lesson = ccb.Lesson(pathlib.Path("x.md"), "t/m/x")
        stats = {"compiled": 0, "fails": 0}
        for mode in ("", "fails"):
            block = ccb.Block(lesson, "rust", mode, 10, code)
            ccb.judge(ccb.Task(u, lesson, 10, "x.md", 10, mode == "fails", block=block), ccb.Rust, stats)
        ex = ccb.Example(pathlib.Path("q.rs"), "rust", False, code, excerpted=True)
        ccb.judge(ccb.Task(u, lesson, 0, "q.rs", 0, False, example=ex), ccb.Rust, stats)
        self.assertEqual(len(lesson.problems), 3, lesson.problems)
        for (line, msg, details), fix in zip(lesson.problems, ["mark the block `fragment`"] * 2 + [
                "show the code in a `fragment` block, not an example file"], strict=True):
            self.assertIn("uses sqlx's compile-time-checked query macros, which need a database at build time,"
                          f" and this check never connects to one: {fix}, with the output the lesson shows taken"
                          " from a real build", msg)
            self.assertNotIn("toolchain failed", msg)
            self.assertIn(ccb.SQLX_OFFLINE_ERROR, details[0])
        self.assertEqual(lesson.problems[0][2][1], " --> x.md:12:15")  # mapped to the lesson
        self.assertEqual(stats, {"compiled": 0, "fails": 0})


if __name__ == "__main__":
    unittest.main()


class PinnedToolchains(unittest.TestCase):
    """Lesson code compiles with the Rust and Go learners' code is compiled
    with in production (crates/builder/toolchain/rust-version, go-version)."""

    def setUp(self) -> None:
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="code-blocks-pins-"))
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        fakes = {
            "rustc": 'echo "rustc 0.0.1 (fake 2000-01-01)"',
            # GOROOT is the fakes' parent, so its bin/go is this script.
            "go": 'case "$1 $2" in "env GOVERSION") echo go0.1 ;; "env GOROOT") dirname "$(dirname "$0")" ;; *) exit 1 ;; esac',
            # Never run: another version is not compiled with under --require.
            "cargo": "echo ran >&2; exit 3",
        }
        for name, body in fakes.items():
            (self.bin / name).write_text(f"#!/bin/sh\n{body}\n")
            (self.bin / name).chmod(0o755)
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_pinned_versions_are_a_version_each(self):
        for name in ("rust-version", "go-version"):
            self.assertRegex(ccb.pinned(name), r"^\d+\.\d+\.\d+$")

    def test_without_rustup_the_cargo_on_path_is_used_and_versions_are_read(self):
        with mock.patch.dict(os.environ, {"PATH": str(self.bin)}):
            bin_dir = ccb.rust_bin(ccb.pinned("rust-version"))
            self.assertEqual(bin_dir, self.bin)
            rust = ccb.Rust(self.tmp / "cache", self.tmp, bin_dir)
            self.assertTrue(rust.available())
            self.assertEqual(rust.version(), "0.0.1")
            self.assertEqual(rust.env["RUSTC"], str(self.bin / "rustc"))
            self.assertEqual(ccb.Go(self.tmp / "cache", self.tmp).version(), "0.1")
        self.assertIsNone(ccb.Rust(self.tmp / "cache", self.tmp, None).version())

    def test_another_version_is_an_error_under_require_and_is_not_compiled_with(self):
        content = self.tmp / "content" / "tracks"
        module = content / "17-go" / "01-basics"
        module.mkdir(parents=True)
        (content / "17-go" / "track.md").write_text("---\nslug: go\ntitle: Go\nelective: true\n---\nGo.\n")
        (module / "module.md").write_text("---\nslug: basics\ntitle: Basics\n---\nBasics.\n")
        (module / "01-l.md").write_text(md(f"""
            ---
            slug: l
            title: L
            ---
            {T}rust
            pub fn f() {{}}
            {T}

            {T}go
            package x

            func F() {{}}
            {T}
            """))
        with mock.patch.dict(os.environ, {"PATH": str(self.bin)}):
            report = ccb.check(content, ROOT / "solutions" / "examples", self.tmp / "cache", [], require=True,
                               repo_root=self.tmp)
        problems = "\n".join(report.problems())
        self.assertIn("rust is compiled with 0.0.1, not the pinned", problems)
        self.assertIn("go is compiled with 0.1, not the pinned", problems)
        self.assertIn("crates/builder/toolchain/rust-version", problems)
        self.assertNotIn("ran", problems)
