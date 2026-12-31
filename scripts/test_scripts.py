#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The scripts must not pass when their inputs are missing, empty or cut, when a program they
run crashes, or when the reference is another commit; and the fault runner must not call a
crash a catch. Run on a copy of the repository with stand-ins for cargo, the reference and
this crate's programs: no network, no build. ``python3 scripts/test_scripts.py``"""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# Stands for the reference's interpreter: at the pin, and equal to what it is sent.
PYTHON = """case "$*" in
*check_reference.py) echo "$REFERENCE_PROBLEM"; [ -z "$REFERENCE_PROBLEM" ] ;;
*timing_reference.py\\ inputs) printf "$FORMS" ;;
*timing_reference.py\\ answers) cat ;;
*random_programs.py*) made=$("$3") && [ "$made" = trace ] && echo identical || exit 1 ;;
*"conformance diff"*) if [ "$(cat)" = trace ]; then echo identical; else echo differs; exit 1; fi ;;
*) exit 99 ;;
esac"""

# Passes on the unchanged crate; with ei-no-delay in it does what FAULTY says.
CARGO = """pass() { echo 'test result: ok. 3 passed; 0 failed'; exit 0; }
cmp -s "$(dirname "$4")/src/control.rs" "$ORIGINAL" && eval "$SOUND"
case "$* " in *--no-run*) eval "$BUILD"; exit 0 ;; esac
eval "$FAULTY"
"""
FAILED = "echo 'test a_name ... FAILED'; echo 'test result: FAILED. 2 passed; 1 failed'; exit 101"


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
        # What the caller has set must not reach the rungs under test.
        inherited = {key: value for key, value in os.environ.items()
                     if key not in ("FUSE_TESTS", "EMU_TOOLS_GPL2")}  # fmt: skip
        result = subprocess.run(
            [str(self.root / "scripts" / name), *map(str, arguments)],
            capture_output=True, text=True,
            env={**inherited, "PATH": f"{self.root / 'bin'}:{os.environ['PATH']}",
                 "REFERENCE_PROBLEM": "", "FORMS": "00\\n", **environment},
        )  # fmt: skip
        return result.returncode, result.stdout + result.stderr

    def test_a_rung_without_its_inputs_says_not_run(self):
        for number in range(1, 9):
            with self.subTest(rung=number):
                status, text = self.run_script(f"rung{number}.sh")
                self.assertEqual(status, 2, text)
                self.assertIn(f"rung {number}: NOT RUN: ", text)

    def test_a_rung_refuses_a_reference_that_is_not_at_the_pin(self):
        for name, *arguments in (("rung1.sh", self.root, self.python), ("rung5.sh", self.python),
                                 ("rung7.sh", self.python), ("rung8.sh", self.python),
                                 ("rung3.sh", "zexall", self.python)):  # fmt: skip
            with self.subTest(name):
                status, text = self.run_script(name, *arguments, REFERENCE_PROBLEM="another commit")
                self.assertEqual(status, 2, text)
                self.assertIn("NOT RUN: another commit", text)

    def test_the_ladder_is_green_only_when_every_step_passes(self):
        made = ("make_digests.py", "gen_access_timing.py")
        for name in ("test_scripts.py", *made):
            (self.root / "scripts" / name).write_text("")
        runs_them = PYTHON.replace("*) exit 99", '*" --check") python3 "$2" ;; *) exit 99')
        self.python = self.program("python", runs_them)
        for number in (2, 3, 4):  # their inputs are not here; tested by themselves
            self.program(f"scripts/rung{number}.sh", "exit 0")
        self.program("target/release/z80-fuse", "exit 0")
        fuse = self.fuse_folder("fuse")
        (self.root / "external" / "z80-python").mkdir(parents=True)
        names = [f"rung{number}.sh" for number in range(1, 9)]

        def ladder(**environment):
            environment = environment or {"FUSE_TESTS": str(fuse)}
            return self.run_script("ladder.sh", "--zex", PYTHON=str(self.python), **environment)

        status, text = ladder()
        self.assertEqual(status, 0, text)
        self.assertIn("LADDER GREEN", text)
        status, text = ladder(FUSE_TESTS="")
        self.assertEqual(status, 1, text)
        self.assertIn("rung 6: NOT RUN: ", text)
        self.assertIn("LADDER RED: rung 6 (exit 2);", text)
        for name in (*names, "../bin/cargo", "test_scripts.py", *made):
            path = self.root / "scripts" / name
            before = path.read_text()
            body = "import sys; sys.exit(1)\n" if name.endswith(".py") else "#!/bin/bash\nexit 2\n"
            path.write_text(body)
            with self.subTest(name):
                status, text = ladder()
                self.assertEqual(status, 1, text)
                self.assertIn("LADDER RED", text)
                self.assertNotIn("GREEN", text)
            path.write_text(before)

    def test_the_lockstep_rungs_pass_and_fail(self):
        for name, *arguments in (("rung1.sh", self.root, self.python), ("rung5.sh", self.python),
                                 ("rung8.sh", self.python)):  # fmt: skip
            for body, expected in (("echo trace", 0), ("echo other", 1), ("exit 0", 1),
                                   ("echo trace; kill -9 $$", 1)):  # fmt: skip
                with self.subTest(name, body=body):
                    self.program("target/release/z80-trace", body)
                    self.assertEqual(self.run_script(name, *arguments)[0], expected)

    def test_the_rungs_judge_what_was_just_built(self):
        """Programs that pass are left from before, and cargo now makes ones that fail."""
        self.program("bin/sha256sum", "cat > /dev/null")
        inputs = self.fuse_folder("inputs")
        for name in ("z80full", "z80ccf", "z80memptr"):
            (inputs / f"{name}.tap").write_text("ours\n")
        whole = "TOTAL: 1604000 passed, 0 failed, 0 not implemented / 1604000 cases"
        old = {"z80-trace": "echo trace", "z80-timing": "cat", "z80-vectors": f"echo '{whole}'",
               "z80-z80test": "exit 0", "z80-fuse": "exit 0"}  # fmt: skip
        cargo = f"""target=${{CARGO_TARGET_DIR:-{self.root}/target}}
            while [ $# != 0 ]; do if [ "$1" = --target-dir ]; then target=$2; fi; shift; done
            folder=$target/${{CARGO_BUILD_TARGET:+$CARGO_BUILD_TARGET/}}release
            mkdir -p "$folder"
            for name in {" ".join(old)}; do
                printf '#!/bin/bash\\nexit 1\\n' > "$folder/$name"; chmod +x "$folder/$name"
            done"""
        rungs = {1: (self.root, self.python), 2: (inputs,), 3: ("zexall", self.python), 4: (inputs,),
                 5: (self.python,), 6: (inputs,), 7: (self.python,), 8: (self.python,)}  # fmt: skip
        elsewhere = {"CARGO_TARGET_DIR": str(self.root / "elsewhere")}
        for environment in ({}, elsewhere, {"CARGO_BUILD_TARGET": "another-machine"}):
            for number, arguments in rungs.items():
                with self.subTest(rung=number, **environment):
                    for name, body in old.items():
                        self.program(f"target/release/{name}", body)
                    for makes, passes in (("exit 0", True), (cargo, False)):
                        self.program("bin/cargo", makes)
                        status, text = self.run_script(f"rung{number}.sh", *arguments, SEGMENT="0", **environment)
                        self.assertEqual(status == 0, passes, text)

    def test_rung5_without_all_its_manifests_is_not_run(self):
        folder = self.root / "conformance" / "interrupts"
        next(folder.iterdir()).unlink()
        for how in ("one is gone", "all are gone", "the folder is gone"):
            with self.subTest(how):
                status, text = self.run_script("rung5.sh", self.python)
                self.assertEqual(status, 2, text)
                self.assertIn("rung 5: NOT RUN: ", text)
            if folder.exists():
                shutil.rmtree(folder)
                if how == "one is gone":
                    folder.mkdir()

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
        script.write_text(text.replace("COMMIT=ba08ba6", f"COMMIT={pin}"))
        self.assertEqual(check(), (0, ""))
        (source / "__init__.py").write_text("changed = 1\n")
        self.assertIn("has changes", check()[1])
        self.assertIn("has no z80-python", check(self.root)[1])

    def fuse_folder(self, name):
        """A folder with files of the names of FUSE's two, and nothing of FUSE's in them."""
        folder = self.root / name
        folder.mkdir(parents=True)
        for file in ("tests.in", "tests.expected"):
            (folder / file).write_text("ours\n")
        return folder

    def test_rung6_reads_the_folder_it_is_given_from_outside(self):
        self.program("target/release/z80-fuse", 'echo "read $1"')
        given, named = self.fuse_folder("given"), self.fuse_folder("named")
        tool = self.fuse_folder("tools-gpl2/tools/fuse-tests/build")
        named_too = {"FUSE_TESTS": str(named), "EMU_TOOLS_GPL2": str(self.root / "tools-gpl2")}
        for folder, arguments, environment in (
            (given, [given], named_too),
            (named, [], named_too),
            (tool, [], {**named_too, "FUSE_TESTS": ""}),
        ):
            with self.subTest(folder.name):
                status, text = self.run_script("rung6.sh", *arguments, **environment)
                self.assertEqual((status, text), (0, f"read {folder}\n"))

    def test_rung6_without_both_files_is_not_run(self):
        self.program("target/release/z80-fuse", "exit 0")
        nowhere = str(self.root / "nowhere")
        missing, empty = self.fuse_folder("missing"), self.fuse_folder("empty")
        (missing / "tests.expected").unlink()
        (empty / "tests.in").write_text("")
        # The folder that nothing reads any more must not be found either.
        self.fuse_folder("external/fuse_tests")
        for environment in ({}, {"FUSE_TESTS": nowhere}, {"EMU_TOOLS_GPL2": nowhere},
                            {"FUSE_TESTS": str(missing)}, {"FUSE_TESTS": str(empty)}):  # fmt: skip
            with self.subTest(**environment):
                status, text = self.run_script("rung6.sh", **environment)
                self.assertEqual(status, 2, text)
                self.assertIn("rung 6: NOT RUN: ", text)
                self.assertIn("FUSE_TESTS", text)

    def test_rungs_4_and_6_end_as_their_programs_do(self):
        folder = self.fuse_folder("inputs")
        for name in ("z80full", "z80ccf", "z80memptr"):
            (folder / f"{name}.tap").write_text("ours\n")
        for rung, program in (("rung4.sh", "z80-z80test"), ("rung6.sh", "z80-fuse")):
            for body, passes in (("exit 0", True), ("exit 1", False), ("kill -9 $$", False)):
                with self.subTest(rung, body=body):
                    self.program(f"target/release/{program}", body)
                    self.assertEqual(self.run_script(rung, folder)[0] == 0, passes)

    def faults(self, *arguments, sound="pass", build="", faulty="pass"):
        self.program("bin/cargo", CARGO)
        arguments = arguments or ("--only", "ei-no-delay")
        return self.run_script("seeded_faults.py", *arguments, "--jobs", "1", "--limit", "2",
                               ORIGINAL=str(self.root / "src" / "control.rs"),
                               SOUND=sound, BUILD=build, FAULTY=faulty)  # fmt: skip

    def test_the_fault_runners_verdicts(self):
        for verdict, status, how in (
            ("caught", 0, dict(faulty=FAILED)),
            ("MISSED", 1, {}),
            ("BREAKS", 1, dict(build="echo 'error[E0308]: no'; exit 101")),
            ("NOT JUDGED", 1, dict(faulty="echo 'signal: 9, SIGKILL'; exit 101")),
            ("NOT JUDGED", 1, dict(faulty="kill -9 $$")),
            ("NOT JUDGED", 1, dict(faulty="sleep 60")),
            ("NOT JUDGED", 1, dict(faulty="exit 0")),
        ):
            with self.subTest(verdict, **how):
                got, text = self.faults(**how)
                self.assertIn(f"{verdict}: ei-no-delay", text)
                self.assertEqual(got, status, text)

    def test_the_fault_runner_stops_when_its_control_fails(self):
        status, text = self.faults(sound=FAILED, faulty=FAILED)
        self.assertEqual(status, 2, text)
        self.assertNotIn("caught: ei-no-delay", text)

    def test_the_fault_runner_refuses_what_it_does_not_know(self):
        for arguments in (("--only", "nosuch"), ("--random", "0"), ("--random", "5", "--file", "no.rs")):
            status, text = self.faults(*arguments)
            self.assertEqual(status, 2, text)
            self.assertNotIn("0 MISSED", text)


if __name__ == "__main__":
    unittest.main()
