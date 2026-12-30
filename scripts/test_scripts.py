#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The scripts must not pass when their inputs are missing, empty or cut, when a program they
run crashes, or when the reference is another commit. Run on a copy of the repository with
stand-ins for cargo, curl, the reference and this crate's programs: no network, no build.
``python3 scripts/test_scripts.py``"""

import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Stands for the reference's interpreter: at the pin, and equal to what it is sent.
PYTHON = """case "$*" in
*check_reference.py) echo "$REFERENCE_PROBLEM"; [ -z "$REFERENCE_PROBLEM" ] ;;
*timing_reference.py\\ inputs) printf "$FORMS" ;;
*timing_reference.py\\ answers) cat ;;
*"conformance diff"*) if [ "$(cat)" = trace ]; then echo identical; else echo differs; exit 1; fi ;;
*) exit 99 ;;
esac"""


class Scripts(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name) / "z80-rust"
        self.root.mkdir()
        for name in ("scripts", "src", "tests", "conformance"):
            shutil.copytree(ROOT / name, self.root / name, ignore=shutil.ignore_patterns("*.com"))
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copyfile(ROOT / name, self.root / name)
        self.python = self.program("python", PYTHON)
        self.program("bin/cargo", "exit 0")
        self.program("target/release/z80-trace", "echo trace")
        self.program("target/release/z80-timing", "cat")

    def program(self, name, body):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"#!/bin/bash\n{body}\n")
        path.chmod(0o755)
        return path

    def run_script(self, name, *arguments, **environment):
        result = subprocess.run(
            [str(self.root / "scripts" / name), *map(str, arguments)],
            capture_output=True, text=True,
            env={**os.environ, "PATH": f"{self.root / 'bin'}:{os.environ['PATH']}",
                 "REFERENCE_PROBLEM": "", "FORMS": "00\\n", **environment},
        )  # fmt: skip
        return result.returncode, result.stdout + result.stderr

    def test_a_rung_without_its_inputs_says_not_run(self):
        for number in range(1, 8):
            with self.subTest(rung=number):
                status, text = self.run_script(f"rung{number}.sh")
                self.assertEqual(status, 2, text)
                self.assertIn(f"rung {number}: NOT RUN: ", text)

    def test_a_rung_refuses_a_reference_that_is_not_at_the_pin(self):
        for name, *arguments in (("rung1.sh", self.root, self.python), ("rung5.sh", self.python),
                                 ("rung7.sh", self.python), ("rung3.sh", "zexall", self.python)):  # fmt: skip
            with self.subTest(name):
                status, text = self.run_script(name, *arguments, REFERENCE_PROBLEM="another commit")
                self.assertEqual(status, 2, text)
                self.assertIn("NOT RUN: another commit", text)

    def test_the_lockstep_rungs_pass_and_fail(self):
        for name, *arguments in (("rung1.sh", self.root, self.python), ("rung5.sh", self.python)):
            for body, expected in (("echo trace", 0), ("echo other", 1), ("exit 0", 1),
                                   ("echo trace; kill -9 $$", 1)):  # fmt: skip
                with self.subTest(name, body=body):
                    self.program("target/release/z80-trace", body)
                    self.assertEqual(self.run_script(name, *arguments)[0], expected)

    def test_rung2_passes_only_the_whole_corpus(self):
        corpus = self.root / "v1"
        corpus.mkdir()
        for passed, status, expected in ((1604000, 0, 0), (1, 0, 1), (0, 0, 1), (1604000, 137, 137)):
            line = f"TOTAL: {passed} passed, 0 failed, 0 not implemented / {passed} cases"
            self.program("target/release/z80-vectors", f"echo '{line}'; exit {status}")
            with self.subTest(passed=passed, status=status):
                self.assertEqual(self.run_script("rung2.sh", corpus)[0], expected)

    def rung3(self, trace, **environment):
        self.program("bin/sha256sum", "cat > /dev/null")  # there is no zexall.com here
        self.program("target/release/z80-trace", trace)
        return self.run_script("rung3.sh", "zexall", self.python, JOBS="1", **environment)

    def test_rung3_wants_every_segment_and_the_programs_end(self):
        run = """if [ "$2" = --no-trace ]; then
            touch "$6"/a.json "$6"/b.json; echo "2 records, stopped on %s"; else %s; fi"""
        status, text = self.rung3(run % ("cpm_exit", "echo trace"))
        self.assertEqual(status, 0, text)
        self.assertEqual(text.count("identical"), 3)
        self.assertEqual(self.rung3(run % ("max_steps", "echo trace"))[0], 1)
        self.assertEqual(self.rung3(run % ("cpm_exit", "kill -9 $$"))[0], 1)
        self.assertNotEqual(self.rung3("kill -9 $$")[0], 0)
        # Every record is there, and then the program crashes.
        self.assertEqual(self.rung3(run % ("cpm_exit", "echo trace; kill -9 $$"))[0], 1)
        self.assertNotEqual(self.rung3("echo trace; kill -9 $$", SEGMENT="0")[0], 0)

    def test_rung3_in_one_piece_ends_with_its_own_result(self):
        status, text = self.rung3("echo trace", SEGMENT="0")
        self.assertEqual(status, 0, text)
        self.assertEqual(self.rung3("echo other", SEGMENT="0")[0], 1)

    def test_rung7_passes_equal_answers_and_not_none(self):
        self.assertEqual(self.run_script("rung7.sh", self.python)[0], 0)
        self.assertEqual(self.run_script("rung7.sh", self.python, FORMS="")[0], 2)
        self.program("target/release/z80-timing", "echo other")
        self.assertEqual(self.run_script("rung7.sh", self.python)[0], 1)
        self.program("target/release/z80-timing", "cat > /dev/null")
        self.assertEqual(self.run_script("rung7.sh", self.python)[0], 1)
        silent = PYTHON.replace("answers) cat ;;", "answers) ;;")
        self.assertNotEqual(silent, PYTHON)
        self.program("python", silent)  # both sides answer nothing, and so alike
        status, text = self.run_script("rung7.sh", self.python)
        self.assertEqual(status, 1, text)
        self.assertNotIn("identical", text)

    def test_check_reference_knows_the_pin(self):
        source = self.root / "reference" / "z80_python"
        source.mkdir(parents=True)
        (source / "__init__.py").write_text("")
        script = self.root / "scripts" / "fetch_z80python.sh"
        text = script.read_text()

        def git(*arguments):
            command = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                       "-c", "commit.gpgsign=false", "-C", str(source), *arguments]  # fmt: skip
            return subprocess.run(command, check=True, capture_output=True, text=True).stdout

        def check(path=source.parent):
            command = [sys.executable, "-B", str(self.root / "scripts" / "check_reference.py")]
            run = subprocess.run(command, capture_output=True, text=True,
                                 env={**os.environ, "PYTHONPATH": str(path)})  # fmt: skip
            return run.returncode, run.stderr

        self.assertIn("no known commit", check()[1])
        git("init", "-q")
        git("add", ".")
        git("commit", "-qm", "one")
        self.assertIn("not at the pin", check()[1])
        pin = git("rev-parse", "--short", "HEAD").strip()
        script.write_text(text.replace("COMMIT=4eb77a6", f"COMMIT={pin}"))
        self.assertEqual(check(), (0, ""))
        (source / "__init__.py").write_text("changed = 1\n")
        self.assertIn("has changes", check()[1])
        self.assertIn("has no z80-python", check(self.root)[1])

    def test_fetch_fuse_tests_leaves_nothing_half_done(self):
        made = self.root / "made" / "fuse-1.6.0"
        (made / "z80" / "tests").mkdir(parents=True)
        for name in ("COPYING", "z80/tests/tests.in", "z80/tests/tests.expected"):
            (made / name).write_text("ours\n")
        archive = self.root / "made.tar.gz"
        with tarfile.open(archive, "w:gz") as bundle:
            bundle.add(made, "fuse-1.6.0")
        self.program("bin/sha256sum", "cat > /dev/null")
        self.program("bin/curl", f"""while [ "$1" != -o ]; do shift; done; {{ $CURL {archive}; }} > "$2" """)
        folder = self.root / "fuse"
        self.assertNotEqual(self.run_script("fetch_fuse_tests.sh", folder, CURL="head -c 60")[0], 0)
        self.assertEqual(list(folder.iterdir()), [])
        (folder / "tests.in").touch()  # what a stopped run of the old script could leave
        (folder / "tests.expected").touch()
        status, text = self.run_script("fetch_fuse_tests.sh", folder, CURL="cat")
        self.assertEqual(status, 0, text)
        self.assertEqual((folder / "tests.expected").read_text(), "ours\n")
        self.assertIn("already", self.run_script("fetch_fuse_tests.sh", folder, CURL="false")[1])


if __name__ == "__main__":
    unittest.main()
