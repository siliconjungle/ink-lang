"""Exercise the profile build driver without installing another toolchain."""
from argparse import Namespace
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import build_profiled_compiler as pgo
else:
    import build_profiled_compiler as pgo


class ProfileBuild(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="ink profile sample ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.output = self.root / "profiled"
        self.args = Namespace(llvm_profdata=None, cargo="cargo", offline=True, output=self.output)

    def test_only_matching_tools(self):
        tool = self.root / "llvm-profdata"
        tool.touch()
        outputs = ["rustc 1.90.0\nhost: test\nLLVM version: 20.1.8", str(self.root),
                   "LLVM version 19.1.0"]
        with patch.object(pgo, "version", side_effect=outputs):
            with self.assertRaisesRegex(ValueError, "matching LLVM"):
                pgo.toolchain(tool, {})

    def test_flags_are_atomic_and_exclude_existing_profiles(self):
        flags = {"CARGO_ENCODED_RUSTFLAGS": "-Cdebuginfo=1\x1f-Copt-level=3"}
        flag = f"profile-generate={self.root}"
        result = pgo.compilation_env(flags, self.root, flag)
        actual = result["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
        self.assertEqual(actual[:2], ["-Cdebuginfo=1", "-Copt-level=3"])
        self.assertEqual(actual[-1], "-C" + flag)
        with self.assertRaisesRegex(ValueError, "existing profile"):
            pgo.compilation_env({"RUSTFLAGS": "-C profile-use=other"}, self.root, flag)

    def simulate(self, *, mismatch=False, profile=True):
        phases = []

        def run(command, env, **kwargs):
            if command[0] == "cargo":
                self.assertIn("--offline", command)
                self.assertIn("--locked", command)
                host = command[command.index("--target") + 1]
                switch = env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")[-1]
                flag, _, path = switch.partition("=")
                if flag == "-Cprofile-use":
                    self.assertEqual(Path(path).read_bytes(), b"merged")
                self.assertNotIn("LLVM_PROFILE_FILE", env)
                binary = Path(env["CARGO_TARGET_DIR"]) / host / "release" / ("ink" + pgo.EXE)
                binary.parent.mkdir(parents=True, exist_ok=True)
                binary.write_text(flag)
                phases.append(flag)
            else:
                self.assertEqual(command[1:3], ["merge", "-o"])
                self.assertEqual([p.name for p in command[-1].iterdir()], ["ink-42.profraw"])
                command[3].write_bytes(b"merged")
                phases.append("merge")

        def exercise(binary, work, env):
            self.assertEqual(env["INK_BUILD_CACHE"], "")
            if "LLVM_PROFILE_FILE" in env:
                self.assertEqual(binary.read_text(), "-Cprofile-generate")
                if profile:
                    Path(env["LLVM_PROFILE_FILE"].replace("%m", "42")).write_bytes(b"fresh")
                return {"example": "first"}
            self.assertEqual(binary.read_text(), "-Cprofile-use")
            return {"example": "changed" if mismatch else "first"}

        tools = ("some-host", Path("llvm-profdata"), {}, {})
        with patch.dict(os.environ, {"LLVM_PROFILE_FILE": "other", "RUSTFLAGS": "",
                                    "CARGO_ENCODED_RUSTFLAGS": ""}), \
                patch.object(pgo, "toolchain", return_value=tools), \
                patch.object(pgo, "compile_release", side_effect=run), \
                patch.object(pgo.subprocess, "run", side_effect=run), \
                patch.object(pgo, "exercise", side_effect=exercise):
            pgo.build(self.args)
        self.assertEqual(phases, ["-Cprofile-generate", "merge", "-Cprofile-use"])

    def test_profile_mismatch_blocks_publication_even_on_zero_exit(self):
        warning = "warning: function control flow change detected (hash mismatch)"
        command = [sys.executable, "-c", f"import sys; print({warning!r}, file=sys.stderr)"]
        with self.assertRaisesRegex(ValueError, "stale counters"):
            pgo.compile_release(command, os.environ.copy())

    def test_complete_run_publishes_only_the_verified_build(self):
        self.simulate()
        binary = self.output / ("ink" + pgo.EXE)
        receipt = json.loads((self.output / "receipt.json").read_text())
        self.assertEqual(binary.read_text(), "-Cprofile-use")
        self.assertEqual(receipt["compiler_sha256"], pgo.digest(binary))
        self.assertEqual(list(self.root.iterdir()), [self.output])
        with self.assertRaisesRegex(ValueError, "unused output"):
            self.simulate()
        self.assertEqual(binary.read_text(), "-Cprofile-use")

    def test_stale_data_cannot_hide_a_missing_profile(self):
        previous = self.root / "ink-42.profraw"
        previous.write_bytes(b"stale")
        with self.assertRaisesRegex(ValueError, "no profile"):
            self.simulate(profile=False)
        self.assertEqual(list(self.root.iterdir()), [previous])

    def test_different_outputs_leave_no_install_or_scratch_data(self):
        with self.assertRaisesRegex(ValueError, "output changed"):
            self.simulate(mismatch=True)
        self.assertEqual(list(self.root.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
