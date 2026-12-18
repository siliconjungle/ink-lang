#!/usr/bin/env python3
"""Install a relocatable Ink CLI and optional pinned tools into a fresh prefix."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

if __package__:
    from .portable_build import portable_env
else:
    from portable_build import portable_env


def git(repo, *args):
    return subprocess.check_output(['git', '-C', str(repo), *args])


def digest(path):
    h = hashlib.sha256()
    with path.open('rb') as source:
        for chunk in iter(lambda: source.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def write_manifest(resources, metadata):
    """Walk the installed tree in deterministic order without a file table.

    The largest store has hundreds of thousands of small objects. Retain one
    directory of file names and one digest buffer, then stream the JSON pairs.
    """
    path = resources / 'distribution.json'
    with path.open('x', encoding='utf-8') as out:
        out.write('{\n')
        for key, value in sorted(metadata.items()):
            out.write('  ' + json.dumps(key) + ': ' + json.dumps(value, sort_keys=True) + ',\n')
        out.write('  "resources": {')
        first = True
        def fail(error):
            raise error
        for parent, directories, files in os.walk(resources, onerror=fail):
            directories.sort()
            files.sort()
            for name in files:
                item = Path(parent) / name
                if item == path or not item.is_file():
                    continue
                out.write(('\n' if first else ',\n') + '    ' +
                          json.dumps(str(item.relative_to(resources))) + ': "' + digest(item) + '"')
                first = False
        out.write('\n  }\n}\n')


def notice(repo, name, destination):
    # In a filtered clone even a path-limited Git archive can prefetch unrelated
    # blobs. Copy only the regular file named by this committed tree entry.
    entry = git(repo, 'ls-tree', '-z', 'HEAD', '--', ':(literal)' + name)
    info, _, path = entry.partition(b'\t')
    fields = info.split()
    if (path != os.fsencode(name) + b'\0' or len(fields) != 3 or
            fields[0] not in (b'100644', b'100755') or fields[1] != b'blob'):
        raise ValueError(f'expected committed notice file: {name}')
    output = destination / name
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open('xb') as out:
        subprocess.run(['git', '-C', str(repo), 'cat-file', 'blob', fields[2].decode('ascii')],
                       stdout=out, check=True)


def committed(repo, paths, destination):
    # Stream committed blobs from a fixed revision. A large store must not
    # require an in-memory copy of the archive, even for a full installation.
    command = ['git', '-C', str(repo), 'archive', '--format=tar', 'HEAD', '--', *paths]
    options = {'stream': True} if sys.version_info >= (3, 13) else {}
    with subprocess.Popen(command, stdout=subprocess.PIPE) as process:
        with process.stdout as archive:
            with tarfile.open(fileobj=archive, mode='r|', bufsize=256 << 10, **options) as source:
                for member in source:
                    if not member.isfile():
                        continue
                    name = Path(member.name)
                    if name.anchor or '..' in name.parts:
                        raise ValueError('invalid committed resource path')
                    path = destination / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    with source.extractfile(member) as blob, path.open('xb') as out:
                        shutil.copyfileobj(blob, out, length=256 << 10)
                    if not options:
                        # Older tarfile versions keep references to previous
                        # entries. We never resolve links or seek backwards.
                        source.members.clear()
            # Consume any trailing tar record padding before waiting on git.
            while archive.read(256 << 10):
                pass
        if process.wait():
            raise subprocess.CalledProcessError(process.returncode, command)


def authoring(root, resources, profile):
    scripts = [name for name in git(root / 'planner', 'ls-files', '-z').decode().split('\0')
               if name and len(Path(name).parts) == 1 and Path(name).suffix == '.py']
    committed(root / 'planner', ['LICENSE', 'ink_planner', *scripts], resources / 'planner')
    committed(root / 'runtime', ['hosts/adaptive-state.mjs', 'hosts/adaptive-profile.mjs',
              'hosts/usage-window.mjs', 'hosts/adaptive-collections.mjs', 'hosts/objective.mjs'],
              resources / 'runtime')
    committed(root / 'abi', ['src/selection.mjs', 'selection.wasm'], resources / 'abi')
    paths = ['LICENSE', 'ink_knowledge', 'research/general-laws', 'producers',
             'libraries', 'research/verified-kernel']
    paths.append('store' if profile == 'full' else ':(exclude)libraries/proofs')
    committed(root / 'knowledge', paths, resources / 'knowledge')
    subprocess.run([sys.executable, '-m', 'pip', 'install', '--disable-pip-version-check',
                    '--no-compile', '--target', str(resources / 'python-site'),
                    'python-sat==1.9.dev5'], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--prefix', type=Path, required=True, help='new, dedicated installation directory')
    source = parser.add_mutually_exclusive_group()
    source.add_argument('--binary', type=Path, help='package an already-built CLI instead of running cargo install')
    source.add_argument('--bundled-sandbox', action='store_true',
                        help='require a sandbox compiler guest when building (default: auto-detect Wasm support)')
    parser.add_argument('--profile', choices=['compiler', 'tools', 'full'], default='full',
                        help='compiler only, authoring tools with an external proof store, or the full pinned distribution')
    parser.add_argument('--cargo', default=os.environ.get('INK_CARGO', 'cargo'))
    args = parser.parse_args()
    guest_file = "INK_BUILD_GUEST_FILE" in os.environ
    guest_pin = "INK_BUILD_GUEST_PIN" in os.environ
    if args.binary and (guest_file or guest_pin):
        parser.error("guest pins apply at build time. Unset them before copying an existing --binary")
    if guest_file != guest_pin:
        parser.error("supply both INK_BUILD_GUEST_FILE and INK_BUILD_GUEST_PIN")
    require_guest = args.bundled_sandbox or guest_pin
    if require_guest and "INK_SKIP_SANDBOX_BUILD" in os.environ:
        parser.error("unset INK_SKIP_SANDBOX_BUILD before requiring a sandbox compiler guest")
    root = Path(__file__).resolve().parents[1]
    packages = {name: git(root / name, 'rev-parse', 'HEAD').decode().strip() for name in ['planner', 'knowledge']}
    for name, revision in packages.items():
        entry = git(root, 'ls-tree', 'HEAD', name).decode().split()
        if len(entry) < 3 or entry[2] != revision:
            parser.error(f'{name} checkout differs from the distribution pin; run git submodule update --init {name}')
    prefix = args.prefix.expanduser().absolute()
    if prefix.exists():
        parser.error('prefix already exists; choose a fresh dedicated prefix, then switch PATH after validation')
    prefix.parent.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(prefix='.ink-install-', dir=prefix.parent))
    try:
        binary = stage / 'bin' / ('ink.exe' if os.name == 'nt' else 'ink')
        if args.binary:
            binary.parent.mkdir(parents=True)
            shutil.copy2(args.binary, binary)
        else:
            build_env = dict(portable_env(root, native=True), PATH=str(stage / 'bin') + os.pathsep + os.environ.get('PATH', ''))
            command = [args.cargo, 'install', '--path', str(root), '--locked', '--bin', 'ink', '--root', str(stage)]
            if require_guest:
                command.extend(['--features', 'bundled-sandbox'])
            subprocess.run(command, check=True, env=build_env)
        if not binary.is_file():
            raise ValueError('installation did not produce the Ink executable')
        resources = stage / 'share' / 'ink'
        notice(root, 'LICENSE', resources)
        for package in ['abi', 'native-support', 'runtime', 'lowerings/rust',
                        'lowerings/js', 'lowerings/wasm', 'lowerings/gpu']:
            notice(root / package, 'LICENSE', resources / 'licenses' / package)
        if args.profile == 'compiler':
            # Embedded standard modules remain available without a planner,
            # the Python dependencies, a discovery index or any proof corpus.
            for name in ['LICENSE', 'libraries/LIBM-NOTICE.md']:
                notice(root / 'knowledge', name, resources / 'licenses' / 'knowledge')
        else:
            authoring(root, resources, args.profile)
        manifest = dict(schema=1, profile=args.profile,
                        source_revision=git(root, 'rev-parse', 'HEAD').decode().strip(), packages=packages,
                        source_checkout_dirty=bool(git(root, 'status', '--porcelain')),
                        binary_source='explicit --binary input' if args.binary else 'cargo install of the current checkout',
                        binary_sha256=digest(binary),
                        scope='Packaging provenance only. Proof authority comes from locally checked evidence, not this manifest.')
        write_manifest(resources, manifest)
        # Every path is relative; moving the complete prefix preserves discovery.
        # Never replace an existing installation or expose an incomplete prefix.
        if prefix.exists():
            raise ValueError('prefix appeared during installation')
        stage.rename(prefix)
        print(json.dumps(dict(prefix=str(prefix), profile=args.profile, executable=str(prefix / 'bin' / binary.name),
                              resources=str(prefix / 'share' / 'ink'), packages=packages)))
    finally:
        if stage.exists():
            shutil.rmtree(stage)


if __name__ == '__main__':
    main()
