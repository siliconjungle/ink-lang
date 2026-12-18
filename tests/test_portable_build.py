"""Exercise path handling with the real rustc and a directory containing spaces."""
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from portable_build import portable_env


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
