#!/usr/bin/env python3
"""Local CLI and HTTP interoperability test. Publishes only to ephemeral loopback storage."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import platform
from pathlib import Path
import re
from subprocess import run
import sys
from tempfile import TemporaryDirectory
from threading import Thread

ROOT = Path(__file__).resolve().parents[1]
ENTRY = ROOT / "examples/packages/counter"
PREFIX = "/arbitrary/deep/base/"
HEAD = PREFIX + "catalog.json"


def tag(data):
    return '"' + sha256(data).hexdigest() + '"'


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def finish_request(self, code, body=b"", extra=None):
        self.send_response(code)
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.server.ops.append(("GET", self.path))
        if self.path.startswith("/redirect/"):
            return self.finish_request(302, extra={"Location": HEAD})
        if self.path.startswith("/too-large/"):
            self.send_response(200)
            self.send_header("Content-Length", str(64 << 20))
            self.end_headers()
            return
        if self.path.startswith("/bad/"):
            return self.finish_request(200, b"unsigned")
        if self.headers.get("Authorization"):
            return self.finish_request(403)
        # Serve a real signed transition exactly between admission and commit.
        # Keep the new head active for the host's final authorization check.
        if self.path == HEAD and self.server.admit_once is not None:
            data, self.server.admit_once = self.server.admit_once, None
        else:
            data = self.server.objects.get(self.path)
        if data is None:
            return self.finish_request(404)
        return self.finish_request(200, data, {"ETag": tag(data)})

    def do_PUT(self):
        self.server.ops.append(("PUT", self.path))
        if self.path != HEAD and not re.fullmatch(PREFIX + r"objects/[a-f0-9]{64}\.inkpkg", self.path):
            return self.finish_request(403)
        size = int(self.headers.get("Content-Length", "-1"))
        if not 0 < size <= 32 << 20:
            return self.finish_request(400)
        incoming = self.rfile.read(size)
        old = self.server.objects.get(self.path)
        if self.headers.get("If-None-Match") == "*":
            if old is not None:
                return self.finish_request(412)
        elif old is None or self.headers.get("If-Match") != tag(old) or self.path != HEAD:
            return self.finish_request(412)
        if self.path == HEAD and self.server.conflict:
            return self.finish_request(412)
        self.server.objects[self.path] = incoming
        return self.finish_request(201)


# This verifier has no dependency on the Rust signer, key files or serde.
VERIFY = r"""
const {createPublicKey,verify}=require('node:crypto');
const assert=require('node:assert/strict');
const data=JSON.parse(require('node:fs').readFileSync(0,'utf8'));
function check(prefix,body,id,sig){
  const key=createPublicKey({key:Buffer.from('302a300506032b6570032100'+id,'hex'),format:'der',type:'spki'});
  const message=Buffer.concat([Buffer.from('ink.'+prefix+'.v1\0'),Buffer.from(JSON.stringify(body))]);
  const signature=Buffer.from(sig,'hex');
  assert(verify(null,message,key,signature));
  message[0]^=1;
  assert(!verify(null,message,key,signature));
}
if(data.next){
  const {next,previous_authority,previous_signature,previous_issued,previous_expires}=data;
  const prior={...next.catalog,authority:previous_authority,sequence:next.catalog.sequence-1,
    issued:previous_issued,expires:previous_expires};
  check('catalog',prior,previous_authority,previous_signature);
  check('authority-rotation',{format:data.format,registry:next.catalog.registry,
    sequence:next.catalog.sequence,previous_authority,previous_signature,
    next_authority:next.catalog.authority,next_signature:next.signature},previous_authority,data.authorization);
}
const head=data.next??data;
check('catalog',head.catalog,head.catalog.authority,head.signature);
for(const {release,signature} of head.catalog.releases)
    check(release.format===2?'data.release':'release',release,release.publisher,signature);
"""


def exercise(ink, base, server):
    def call(*args, reject=None, raw=False):
        output = run([ink, *map(str, args)], cwd=ROOT, capture_output=True, timeout=90)
        if reject is not None:
            assert output.returncode and reject in output.stderr.decode(), (args[:2], output.stderr[:240])
            return output.stdout
        assert output.returncode == 0, (args[:2], output.stderr[:240])
        return output.stdout.decode().strip() if raw else json.loads(output.stdout)

    address = f"http://127.0.0.1:{server.server_port}"
    mirror = address + PREFIX.rstrip("/")
    registry, seed, author, trust = [base / key for key in ("public", "operator", "author", "trust.json")]
    archive, proof, copy = [base / key for key in ("sample.inkpkg", "proof.json", "copy.inkpkg")]
    root = ["--root", seed]
    access = ["--cache", base / "publisher-cache", "--trust", trust, "--source", registry]
    policy = ["--trust", trust, "--cache", base / "reader-cache"]
    remote = [*policy, "--source", mirror]
    call("package", "pack", ENTRY, "-o", archive, raw=True)
    identity = call("registry", "keygen", seed, raw=True)
    publisher = call("registry", "keygen", author, raw=True)
    assert identity != publisher and len(identity) == len(publisher) == 64
    call("registry", "init", registry, "--id", "test.scope", *root, "-o", trust)
    call("registry", "grant", registry, "sample.counter", publisher, *root)
    call("registry", "sign", archive, "--key", author, "-o", proof)
    call("registry", "publish", registry, archive, "--signature", proof, *root)
    # Arbitrary files in the working tree are never traversed during mirror.
    (registry / "not-public.txt").write_text("omit")
    answer = call("registry", "mirror", mirror, *access)
    assert answer["active_objects"] == 1 and len(server.objects) == 2
    assert [path for op, path in server.ops if op == "PUT"][-1] == HEAD
    prior = server.objects[HEAD]
    run(["node", "-e", VERIFY], input=prior, check=True)
    result = call("registry", "list", "counter", *remote)
    assert len(result["releases"]) == 1
    digest = sha256(archive.read_bytes()).hexdigest()
    assert result["releases"][0]["sha256"] == digest
    opts = ["registry", "fetch", "sample.counter", "^1", "--sha256", digest]
    object_name = PREFIX + "objects/" + digest + ".inkpkg"
    server.objects[object_name] = b"X" + archive.read_bytes()[1:]
    call(*opts, *remote, "-o", copy, reject="does not match")
    assert not copy.exists()
    server.objects[object_name] = archive.read_bytes()
    call(*opts, *remote, "-o", copy)
    assert copy.read_bytes() == archive.read_bytes()
    downloaded = len(server.ops)
    call(*opts, *policy, "--offline", "-o", base / "offline.inkpkg")
    assert len(server.ops) == downloaded
    for path, diagnostic in [("/too-large", "byte limit"), ("/bad", "invalid registry object"), ("/redirect", "302")]:
        before = len(server.ops)
        call("registry", "list", *policy, "--source", address + path, reject=diagnostic)
        assert len(server.ops) == before + 1
    if call("sandbox", "status")["available"]:
        inspected = call("sandbox", "inspect", copy, *remote)
        assert inspected["provenance"]["release"]["publisher"] == publisher
    call("registry", "renew", registry, *root)
    server.conflict = True
    call("registry", "mirror", mirror, *access, reject="changed during upload")
    assert server.objects[HEAD] == prior
    server.conflict = False
    call("registry", "mirror", mirror, *access)
    # Signed data and executable archives share the same transport and storage.
    api, pack, sig, received = [base / k for k in ("host.inki", "counts", "attestation", "received")]
    rules = "examples/data/counter-policy.json"
    call("package", "api", ENTRY, "-o", api)
    meta = call("registry", "pack-data", api, rules, "1.0.0", "examples/data/readings.json", "-o", pack)
    call("registry", "grant", registry, "sample.readings", publisher, *root)
    call("registry", "sign", pack, "--key", author, "-o", sig)
    call("registry", "publish", registry, pack, "--signature", sig, *root)
    assert call("registry", "mirror", mirror, *access)["active_objects"] == 2
    run(["node", "-e", VERIFY], input=server.objects[HEAD], check=True)
    call("registry", "fetch", "sample.readings", "^1", "--sha256", meta["sha256"], *remote, "-o", received)
    assert received.read_bytes() == pack.read_bytes()
    read = ["registry", "load-data", api, rules, received]
    values = call(*read, *remote)
    assert values["items"][1]["value"]["value"] == 55
    assert call(*read, *policy, "--offline") == values
    call("registry", "vendor", "sample.readings", "^1", *remote, "-o", base / "invalid", reject="data pack")
    if call("sandbox", "status")["available"]:
        call("sandbox", "inspect", received, *remote, reject="data pack")
    before_revoke = server.objects[HEAD]
    call("registry", "revoke", registry, "publisher", publisher, *root)
    assert call("registry", "mirror", mirror, *access)["active_objects"] == 0
    checked = []
    if call("sandbox", "status")["available"]:
        # Both modes must recheck the same immutable source bytes before
        # exposing any outputs. An unrestricted runner cannot satisfy --isolated.
        modes = [()]
        supported_linux = sys.platform.startswith("linux") and platform.machine() in ("x86_64", "aarch64")
        if supported_linux or "--isolated" in sys.argv[2:]:
            modes.append(("--isolated",))
        for index, mode in enumerate(modes):
            record, state = base / "old.trace", base / "old.save"
            args = ("sandbox", "run", copy, ENTRY / "host-policy.json", ENTRY / "calls.json",
                    "--state", state, "--record", record, *mode)
            call(*args)
            before = record.read_bytes(), state.read_bytes()
            reader = ("--source", mirror, "--trust", trust, "--cache", base / f"late-{index}")
            server.admit_once = before_revoke
            count = len(server.ops)
            leaked = call(*args, *reader, reject="revoked publisher")
            assert not leaked and not list(base.glob(".ink-*.tmp"))
            assert server.ops[count:] == [("GET", HEAD), ("GET", HEAD)]
            assert before == (record.read_bytes(), state.read_bytes())
            # The denial must also survive a second invocation without network.
            call("registry", "verify", copy, *reader[2:], "--offline", reject="revoked publisher")
            checked.append("isolated" if mode else "local")
    call(*read, *remote, reject="revoked")
    call(*read, *policy, "--offline", reject="revoked")
    call("registry", "verify", copy, *remote, reject="revoked")
    call("registry", "verify", copy, *policy, "--offline", reject="revoked")
    server.objects[HEAD] = prior
    call("registry", "verify", copy, *remote, reject="rollback")
    call("sandbox", "inspect", copy, *policy, "--offline", reject="revoked")
    # Replacing the authority leaves the blocked release blocked, even with
    # only the cached object and a portable transition at the recipient.
    old = registry / "catalog.json"
    call("registry", "refresh", old, *policy)
    key, transition, new = (base / n for n in ("new-root", "transition", "replacement"))
    next_authority = call("registry", "keygen", key, raw=True)
    call("registry", "rotate", registry, *root, "--new-root", key, "-o", transition)
    run(["node", "-e", VERIFY], input=transition.read_bytes(), check=True)
    adopted = call("registry", "adopt", transition, *policy, "-o", new)
    assert adopted["authority"] == next_authority and adopted["retired_authorities"] == [identity]
    call("registry", "verify", copy, *policy, "--offline", reject="pinned scope")
    call("registry", "verify", copy, "--trust", new, "--cache", base / "reader-cache",
         "--offline", reject="revoked")
    print(json.dumps(dict(independent_verification="Node Ed25519", requests=len(server.ops),
                         content=digest, data=meta["sha256"], published_objects=3, revocation=True, late_revocation=checked,
                         rollback=True, rotation=True)))


if __name__ == "__main__":
    if len(sys.argv) < 2 or sys.argv[2:] not in ([], ["--isolated"]):
        raise SystemExit("usage: python3 tools/check_package_registry.py INK_BINARY [--isolated]")
    with TemporaryDirectory(prefix="ink-http-") as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Handler) as host:
        host.objects, host.ops, host.conflict, host.admit_once = {}, [], False, None
        thread = Thread(target=host.serve_forever, daemon=True)
        thread.start()
        try:
            exercise(str(Path(sys.argv[1]).resolve()), Path(tmp), host)
        finally:
            host.shutdown()
            thread.join()
