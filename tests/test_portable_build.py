"""Exercise portable builds and the installer's choice of Cargo features."""
import contextlib
import io
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import install
from portable_build import portable_env


class InstallSandboxTest(unittest.TestCase):
    def invoke(self, env, *options):
        # Exercise argument parsing and both submodule checks before observing
        # the actual Cargo invocation. No compiler build or checkout is needed.
        with tempfile.TemporaryDirectory(prefix="ink install ") as tmp:
            args = ["install.py", "--prefix", str(Path(tmp) / "out"),
                    "--profile", "compiler", "--cargo", "test-cargo", *options]
            rev = b"0" * 40

            def git(directory, op, *rest):
                if op == "rev-parse":
                    return rev
                self.assertEqual(op, "ls-tree")
                return b"160000 commit " + rev + b"\t" + rest[-1].encode()

            with mock.patch.object(sys, "argv", args), mock.patch.dict(os.environ), \
                    mock.patch.object(install, "git", git), \
                    mock.patch.object(install.subprocess, "run", side_effect=InterruptedError) as cargo:
                for name in ("INK_BUILD_GUEST_FILE", "INK_BUILD_GUEST_PIN", "INK_SKIP_SANDBOX_BUILD"):
                    os.environ.pop(name, None)
                os.environ.update(env)
                with self.assertRaises(InterruptedError):
                    install.main()
                command, = cargo.call_args.args
                self.assertEqual(command[:2], ["test-cargo", "install"])
                self.assertIn("--locked", command)
                return command[command.index("--features"):] if "--features" in command else []

    def test_submodule_pins_do_not_require_a_guest(self):
        self.assertEqual(self.invoke({}), [])
        self.assertEqual(self.invoke({"INK_SKIP_SANDBOX_BUILD": "1"}), [])

    def test_required_and_pinned_guests_enable_the_feature(self):
        flags = ["--features", "bundled-sandbox"]
        self.assertEqual(self.invoke({}, "--bundled-sandbox"), flags)
        pins = {"INK_BUILD_GUEST_FILE": "image.wasm", "INK_BUILD_GUEST_PIN": "0" * 64}
        self.assertEqual(self.invoke(pins), flags)
        self.assertEqual(self.invoke(pins, "--bundled-sandbox"), flags)

    def test_inconsistent_requests_fail_before_installation(self):
        for env, options, message in [
            ({"INK_BUILD_GUEST_FILE": "image.wasm"}, [], "supply both"),
            ({"INK_BUILD_GUEST_PIN": "x"}, [], "supply both"),
            ({"INK_SKIP_SANDBOX_BUILD": "1"}, ["--bundled-sandbox"], "INK_SKIP_SANDBOX_BUILD"),
            ({"INK_SKIP_SANDBOX_BUILD": "1", "INK_BUILD_GUEST_FILE": "image.wasm",
              "INK_BUILD_GUEST_PIN": "0" * 64}, [], "INK_SKIP_SANDBOX_BUILD"),
            ({}, ["--binary", "ink", "--bundled-sandbox"], "--binary"),
        ]:
            with self.subTest(options=options, env=env), contextlib.redirect_stderr(io.StringIO()) as err:
                with self.assertRaises(SystemExit) as result:
                    self.invoke(env, *options)
                self.assertEqual(result.exception.code, 2)
                self.assertIn(message, err.getvalue())


class PortableBuildTest(unittest.TestCase):
    def test_flags_preserve_encoded_precedence_and_nested_paths(self):
        with tempfile.TemporaryDirectory(prefix="ink names=") as tmp:
            root = Path(tmp).resolve()
            cache = root / "cache dir"
            original = {"CARGO_HOME": str(cache), "RUSTFLAGS": "-C  opt-level=1",
                        "CARGO_ENCODED_RUSTFLAGS": "-L\x1f/a b"}
            env = portable_env(root, original)
            self.assertEqual(env["INK_PORTABLE_BUILD"], "1")
            self.assertNotIn("RUSTFLAGS", env)
            flags = env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
            self.assertEqual(flags[:2], ["-L", "/a b"])
            self.assertNotIn("opt-level=1", flags)
            del original["CARGO_ENCODED_RUSTFLAGS"]
            plain = portable_env(root, original)["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
            self.assertEqual(plain[:2], ["-C", "opt-level=1"])
            self.assertEqual(plain[2:], flags[2:])
            self.assertEqual(original["RUSTFLAGS"], "-C  opt-level=1")
            cache.mkdir()
            path = cache / "fixture.rs"
            path.write_text('fn main() { print!("{}", file!()); }\n')
            exe = root / ("fixture.exe" if os.name == "nt" else "fixture")
            subprocess.run([os.environ.get("RUSTC", "rustc"), *plain, str(path), "-o", exe],
                           check=True)
            name = subprocess.check_output([str(exe)], text=True)
            self.assertEqual(name.replace("\\", "/"), "/cargo/fixture.rs")
            self.assertNotIn(os.fsencode(root), exe.read_bytes())

    def test_no_flag_injection(self):
        with self.assertRaisesRegex(ValueError, "separator"):
            portable_env(Path.cwd(), {"CARGO_HOME": "/cache\x1f--cfg=example"})

    @unittest.skipUnless(os.name == "posix", "Clang and GCC packaging")
    def test_native_http_dependency_macro_paths(self):
        with tempfile.TemporaryDirectory(prefix="ink native ") as tmp:
            root = Path(tmp).resolve()
            cache = root / "cargo home"
            cache.mkdir()
            source = cache / "file.c"
            source.write_text('#include <stdio.h>\nint main(void) { puts(__FILE__); return 0; }\n')
            env = portable_env(root, {"CARGO_HOME": str(cache), "CFLAGS": "-O1"}, native=True)
            self.assertEqual(env["CC_SHELL_ESCAPED_FLAGS"], "1")
            flags = shlex.split(env["CFLAGS"])
            self.assertEqual(flags[0], "-O1")
            exe = root / "example"
            subprocess.run(["cc", *flags, str(source), "-o", exe], check=True)
            self.assertEqual(subprocess.check_output([str(exe)], text=True).strip(), "/cargo/file.c")

    def test_resolve_relative_cache_at_cargo_working_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            settings = {"CARGO_HOME": "cache", "CARGO_TARGET_DIR": "target"}
            env = portable_env(root, settings, cwd=root)
            flags = env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
            for relative, display in [("cache", "/cargo"), ("target", "/target")]:
                self.assertIn(f"--remap-path-prefix={root / relative}={display}", flags)

    def test_guest_builds_the_original_compiler_with_its_dependencies(self):
        root = Path(__file__).resolve().parents[1]
        # Both manifests use the original source tree. The guest avoids the
        # external Cargo package ID while keeping the standalone core intact.
        def package(path):
            lines = (root / path).read_text().split("[workspace]")[0].splitlines()
            return [line for line in lines if line.strip() and not line.startswith("#")]

        core = package("core/Cargo.toml")
        guest = package("sandbox/guest/core/Cargo.toml")
        self.assertIn('path = "../../../core/src/lib.rs"', guest)
        self.assertEqual([s.replace("../../../core/", "") for s in guest], core)


if __name__ == "__main__":
    unittest.main()
