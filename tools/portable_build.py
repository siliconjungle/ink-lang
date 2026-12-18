"""Keep local checkout and dependency paths out of packaged Rust artifacts."""
import os
from pathlib import Path
import shlex


def remap_roots(root, env, cwd):
    roots = {}

    def add(path, label):
        path = Path(cwd) / path
        for source in (path.absolute(), path.resolve()):
            if source.parent != source:
                roots.setdefault(str(source), label)

    add(root, "/ink")
    if env.get("CARGO_HOME"):
        add(env["CARGO_HOME"], "/cargo")
    add(Path.home() / ".cargo", "/cargo")
    if env.get("CARGO_TARGET_DIR"):
        add(env["CARGO_TARGET_DIR"], "/target")
    # Last matching prefix wins. Keep nested cache identities stable.
    return sorted(roots.items(), key=lambda pair: len(Path(pair[0]).parts))


def portable_env(root, env=None, *, cwd=None, native=False):
    env = dict(os.environ if env is None else env)
    encoded = "CARGO_ENCODED_RUSTFLAGS"
    flags = env.get(encoded)
    if flags is None:
        flags = "\x1f".join(s for s in env.get("RUSTFLAGS", "").split(" ") if s)
    options = [flags] if flags else []
    roots = remap_roots(root, env, cwd or Path.cwd())
    for source, label in roots:
        if "\x1f" in source:
            raise ValueError("build directory contains Cargo's rustflags separator")
        options.append(f"--remap-path-prefix={source}={label}")
    env[encoded] = "\x1f".join(options)
    env.pop("RUSTFLAGS", None)
    env["INK_PORTABLE_BUILD"] = "1"
    if native and os.name == "posix" and "msvc" not in env.get("CARGO_BUILD_TARGET", ""):
        # The HTTP client's C dependencies embed __FILE__ independently of
        # rustc. Quote whitespace for cc-rs without invoking a shell.
        flags = []
        for source, label in roots:
            if label != "/cargo":
                continue
            # C compilers split at the first '='. Move to an enclosing
            # directory if a cache component contains an equals sign.
            directory = Path(source)
            while "=" in str(directory):
                directory = directory.parent
            if directory.parent != directory:
                flags.append(f"-ffile-prefix-map={directory}={label}")
        if flags:
            prefix = env.get("CFLAGS", "")
            parts = shlex.join(flags)
            if parts != " ".join(flags):
                if not env.get("CC_SHELL_ESCAPED_FLAGS"):
                    prefix = shlex.join(prefix.split())
                env["CC_SHELL_ESCAPED_FLAGS"] = "1"
            env["CFLAGS"] = " ".join(filter(None, (prefix, parts)))
    return env
