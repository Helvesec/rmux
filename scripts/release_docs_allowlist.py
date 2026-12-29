#!/usr/bin/env python3
"""Check release prose and exact document/form allowlists using Git and stdlib."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
POLICY = ".github/release/docs-allowlist.json"
RELEASE_REF = "v0.11.1"
RELEASE_URL = f"https://github.com/Helvesec/rmux/releases/tag/{RELEASE_REF}"
BENCHMARK_ASSETS = tuple("docs/benchmarks/" + name for name in (
    "campaign.json", "linux.csv", "macos.csv", "windows.csv",
    "hero-v0.11.0-rmux-dark.svg", "hero-v0.11.0-rmux-light.svg"))
TECHNICAL_DISCLOSURES = {
    "docs/windows.md": ("Windows 10 is not qualified",),
    "docs/terminal-graphics.md": ("Kitty Keyboard is disabled by default",),
    "docs/README.md": ("Floating panes are experimental",),
}


def git(*args):
    return subprocess.check_output(["git", "-C", str(ROOT), *args])


def require_object(ref, kind, label):
    if not isinstance(ref, str) or not re.fullmatch(r"[0-9a-f]{40}", ref):
        raise ValueError(f"{POLICY}: {label} needs an immutable {kind} ref")
    if git("cat-file", "-t", ref).strip().decode() != kind:
        raise ValueError(f"{POLICY}: {label} must name an existing {kind}")


# Exact public history used by both the guide snapshots and the publication receipt.
GUIDE_SOURCE = "d9f8563c07478319ed595c56cbe4cbeba1d483a7"
PUBLIC_SOURCE = "b7078bfc1a43734727078059b1075190c14b7fb6"
PUBLIC_RECEIPT = "4a07073023857d2feed203bbc9d5a4e0a8b7f346"
PUBLIC_RECEIPT_PATH = ".github/release/publication/v0.11.1.json"
PUBLIC_TAG = "f86b36a9382c50e8c431e29757551255e6ff9a85"


def archived_documents():
    """Verify the public Git paths and annotated tag even in a depth-one clone."""
    archive = ROOT / "public-archive"
    manifest = archive / "manifest.json"
    if not manifest.exists():
        return set(), None
    if manifest.resolve() != manifest.absolute() or manifest.stat().st_size > 1024 * 1024:
        raise ValueError("public guide manifest is redirected or too large")
    value = json.loads(manifest.read_bytes())
    objects = value.get("guide_source_objects")
    if objects is None:
        return set(), None
    if (value.get("schema") != "rmux-public-archive/1"
            or value.get("qualification") is not False
            or value.get("private_evidence_included") is not False
            or not isinstance(objects, dict) or not 0 < len(objects) <= 16):
        raise ValueError("invalid public guide witness")
    used = set()

    def object_bytes(oid, kind):
        if not isinstance(oid, str) or not re.fullmatch("[0-9a-f]{40}", oid):
            raise ValueError("invalid public guide object ID")
        row = objects.get(oid)
        if not isinstance(row, dict) or set(row) != {"kind", "hex"} or row["kind"] != kind:
            raise ValueError("public guide witness object missing or wrong type")
        raw = bytes.fromhex(row["hex"])
        if (not 0 < len(raw) <= 65536
                or hashlib.sha1(f"{kind} {len(raw)}\0".encode() + raw).hexdigest() != oid):
            raise ValueError("public guide witness object differs")
        used.add(oid)
        return raw

    def blob_at(commit, path):
        if (not isinstance(path, str) or path.startswith("/")
                or any(p in ("", ".", "..") for p in path.split("/"))):
            raise ValueError("invalid public guide source path")
        raw = object_bytes(commit, "commit")
        match = re.match(rb"tree ([0-9a-f]{40})\n", raw)
        if match is None:
            raise ValueError("public guide commit tree missing")
        oid = match[1].decode()
        parts = path.split("/")
        for index, part in enumerate(parts):
            tree, entries = object_bytes(oid, "tree"), {}
            while tree:
                header, separator, tail = tree.partition(b"\0")
                mode, space, name = header.partition(b" ")
                if (not separator or not space or len(tail) < 20 or not name
                        or name in entries or b"/" in name):
                    raise ValueError("invalid public guide tree")
                entries[name] = (mode, tail[:20].hex())
                tree = tail[20:]
            mode, oid = entries.get(part.encode(), (None, None))
            expected = (b"100644", b"100755") if index == len(parts) - 1 else (b"40000",)
            if mode not in expected:
                raise ValueError("public guide file absent from exact source commit")
        return oid

    rows = value["files"]
    guides = [row for row in rows if row.get("projection") == "byte-exact public file"]
    expected = {"scripts/install-unix-archive.sh": "payloads/install-unix-archive.sh.txt",
                "scripts/install-windows.ps1": "payloads/install-windows.ps1.txt",
                "docs/human-friendly-config.md": "payloads/human-friendly-config.md.txt"}
    if len(guides) != len(expected) or {row["source_path"] for row in guides} != set(expected):
        raise ValueError("public guide witness file allowlist differs")
    bindings = set()
    for row in guides:
        if row["path"] != expected[row["source_path"]]:
            raise ValueError("public guide payload path differs")
        payload = archive / row["path"]
        if (payload.resolve() != payload.absolute() or type(row["bytes"]) is not int
                or not 0 < row["bytes"] <= 1024 * 1024 or payload.stat().st_size != row["bytes"]):
            raise ValueError("public guide payload size or path differs")
        raw = payload.read_bytes()
        if (row["source_git_sha"] != GUIDE_SOURCE
                or hashlib.sha256(raw).hexdigest() != row["sha256"]
                or hashlib.sha1(f"blob {len(raw)}\0".encode() + raw).hexdigest() != row["source_blob"]
                or blob_at(row["source_git_sha"], row["source_path"]) != row["source_blob"]):
            raise ValueError("public guide source binding differs")
        bindings.add((row["source_git_sha"], row["source_path"]))

    receipt_path = ROOT / PUBLIC_RECEIPT_PATH
    if receipt_path.resolve() != receipt_path.absolute() or receipt_path.stat().st_size > 1024 * 1024:
        raise ValueError("invalid public guide receipt path or size")
    raw = receipt_path.read_bytes()
    if hashlib.sha1(f"blob {len(raw)}\0".encode() + raw).hexdigest() != blob_at(
            PUBLIC_RECEIPT, PUBLIC_RECEIPT_PATH):
        raise ValueError("public guide publication receipt binding differs")
    tag = object_bytes(PUBLIC_TAG, "tag")
    if used != set(objects):
        raise ValueError("public guide witness contains unrelated objects")
    return bindings, (raw, tag)


def publication_url(policy, archived):
    """Bind prose to archived receipt identity; not a live/attestation verifier."""
    release = policy["release"]
    fields = {"status", "url", "source_ref", "receipt_ref", "receipt_path"}
    if not isinstance(release, dict) or set(release) != fields:
        raise ValueError(f"{POLICY}: release phase fields are incomplete or unknown")
    if release["status"] == "pending":
        if any(release[field] is not None for field in fields - {"status"}):
            raise ValueError(f"{POLICY}: pending release URL and evidence must be null")
        return None
    if release["status"] != "published" or release["url"] != RELEASE_URL:
        raise ValueError(f"{POLICY}: release phase or versioned URL is invalid")
    source, ref, path = (release[field] for field in ("source_ref", "receipt_ref", "receipt_path"))
    frozen = archived is not None and (source, ref, path) == (
        PUBLIC_SOURCE, PUBLIC_RECEIPT, PUBLIC_RECEIPT_PATH)
    if frozen:
        receipt = json.loads(archived[0])
    else:
        require_object(source, "commit", "release source")
        require_object(ref, "commit", "publication receipt")
        if (not isinstance(path, str) or not path or path.startswith("/")
                or any(part in ("", ".", "..") for part in path.split("/"))):
            raise ValueError(f"{POLICY}: publication receipt needs a repository file path")
        binding = f"{ref}:{path}"
        if git("cat-file", "-t", binding).strip() != b"blob":
            raise ValueError(f"{POLICY}: publication receipt must bind a file at an exact commit")
        receipt = json.loads(git("show", binding))
    if not isinstance(receipt, dict):
        raise ValueError(f"{POLICY}: publication receipt must be an object")
    schema = json.loads((ROOT / ".github/release/schemas/"
                         "publication-receipt-predicate.schema.json").read_text(encoding="utf-8"))
    missing = set(schema["required"]) - receipt.keys()
    extra = receipt.keys() - schema["properties"].keys()
    if missing or extra:
        raise ValueError(f"{POLICY}: publication receipt predicate keys differ: "
                         f"missing={sorted(missing)}, extra={sorted(extra)}")
    identity = {"schema_version": 1,
                "predicate_type": "https://rmux.io/attestations/release-publication-receipt/v1",
                "status": "downstream-authorized", "downstream_authority": True,
                "repository_id": 1239918790, "source_git_sha": source}
    if any(type(receipt.get(key)) is not type(value) or receipt[key] != value
           for key, value in identity.items()):
        raise ValueError(f"{POLICY}: publication receipt identity or authority differs")
    published, candidate, producer = (receipt.get(key) for key in ("release", "candidate", "receipt"))
    if not all(isinstance(value, dict) for value in (published, candidate, producer)):
        raise ValueError(f"{POLICY}: publication receipt source evidence is incomplete")
    if (published.get("ref") != RELEASE_REF or published.get("kind") != "stable"
            or published.get("immutable") is not True
            or candidate.get("source_git_sha") != source
            or type(producer.get("workflow_id")) is not int or producer["workflow_id"] != 316435347
            or producer.get("workflow_path") != ".github/workflows/release-receipt.yml"
            or type(producer.get("run_attempt")) is not int or producer["run_attempt"] != 1
            or any(type(value) is not int or value <= 0
                   for value in (published.get("id"), producer.get("run_id")))):
        raise ValueError(f"{POLICY}: publication receipt release or producer differs")
    assets = receipt.get("assets")
    if (not isinstance(assets, list) or not assets
            or type(receipt.get("asset_count")) is not int or receipt["asset_count"] != len(assets)):
        raise ValueError(f"{POLICY}: publication receipt assets are incomplete")
    tag = published.get("tag_object_sha")
    if frozen:
        if tag != PUBLIC_TAG:
            raise ValueError(f"{POLICY}: publication tag differs from archive")
        tag_bytes = archived[1]
    else:
        require_object(tag, "tag", "release tag")
        tag_bytes = git("cat-file", "tag", tag)
    tag_header = tag_bytes.split(b"\n\n", 1)[0].splitlines()
    if tag_header[:3] != [f"object {source}".encode(), b"type commit", f"tag {RELEASE_REF}".encode()]:
        raise ValueError(f"{POLICY}: publication receipt tag and source differ")
    return release["url"]


def claim_errors(text, path):
    errors = []
    text = re.sub(r"<[^>]*>", " ", text)
    # A soft Markdown line wrap does not end the rendered claim.
    text = re.sub(r"(?<=\S)[ \t]*\n[ \t]*(?=\S)", " ", text)
    for line in re.split(r"[.!?\n]", text):
        plain = line
        windows = re.finditer(r"Windows\s*10(?:(?!Windows\s*10)[^.!?\n]){0,100}?"
                             r"\b(qualified|supported|verified|tested)\b", plain, re.I)
        qualified = any(not re.search(r"\b(not|unqualified|unverified|unsupported)\b",
                                     match.group(), re.I) for match in windows)
        speed = re.search(r"\b(\d+(?:\.\d+)?x\s+faster|faster\s+than\s+tmux|"
                          r"fastest|blazing\s+fast|lightning\s+fast|low\s+latency|"
                          r"(?:engineered|optimized)[^.!?\n]{0,30}for\s+speed)\b", plain, re.I)
        if qualified or speed:
            errors.append(f"{path}: unqualified release claim: {plain.strip()}")
    return errors


def check():
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    errors = claim_errors(readme, "README.md")
    policy = json.loads((ROOT / POLICY).read_text(encoding="utf-8"))
    if policy["version"] != 1:
        raise ValueError(f"{POLICY}: unsupported allowlist version")
    declarations = json.loads((ROOT / "scripts/source-inventory/declarations.json").read_text(encoding="utf-8"))
    allowed = {p for paths in declarations["files"].values() for p in paths}
    tracked = set(git("ls-files", "-z").decode().rstrip("\0").split("\0"))
    forms = set(policy["issue_forms"])
    for path in sorted(tracked):
        if ((path.startswith("docs/") or path.endswith((".md", ".html", ".1")))
                and path not in allowed):
            errors.append(f"{path}: document absent from source-inventory allowlist")
        if path.startswith(".github/ISSUE_TEMPLATE/") and path not in forms:
            errors.append(f"{path}: issue form absent from release allowlist")
        if path.startswith("docs/benchmarks/") and path not in BENCHMARK_ASSETS:
            errors.append(f"{path}: benchmark results belong in campaign artifacts")
    for path in sorted(forms):
        if path not in tracked:
            errors.append(f"{path}: allowlisted issue form missing")
            continue
        form = json.loads((ROOT / path).read_text(encoding="utf-8"))
        if path.endswith("/config.yml"):
            if form.get("blank_issues_enabled") is not False:
                errors.append(f"{path}: blank issue reports must use the forms")
        else:
            fields = {row.get("id"): row for row in form["body"]}
            for field in ("version", "platform", "reproduction"):
                if not fields.get(field, {}).get("validations", {}).get("required"):
                    errors.append(f"{path}: required {field} field missing")
    required = (f"rmux-{RELEASE_REF[1:]}", "Web Share is experimental", "https://formulae.brew.sh/formula/rmux", "Scoop",
                "WinGet", "Chocolatey", "docs/windows.md", "docs/terminal-graphics.md",
                f"rmux-sdk@{RELEASE_REF[1:]}", "docs/benchmarks.md")
    for value in required:
        if value not in readme:
            errors.append(f"README.md: required release disclosure missing: {value}")
    for path, disclosures in TECHNICAL_DISCLOSURES.items():
        text = (ROOT / path).read_text(encoding="utf-8")
        errors.extend(claim_errors(text, path))
        for value in disclosures:
            if value not in text:
                errors.append(f"{path}: required release disclosure missing: {value}")
    guides, archived = archived_documents()
    release_url = publication_url(policy, archived)
    # Live navigation is not immutable evidence of the versioned guide contents.
    references = policy["hosted_reference_urls"]
    if (not isinstance(references, list) or not all(isinstance(url, str) for url in references)
            or len(references) != len(set(references))
            or any(not re.fullmatch(r"https://rmux\.io/docs/(?:get-started/|cli/|api/|"
                                   r"examples/|faq/|web-share/(?:#/(?:security|tunnels))?)?", url)
                   for url in references)):
        raise ValueError(f"{POLICY}: invalid hosted reference navigation")
    published_urls = set()
    source_index = (ROOT / "docs/README.md").read_text(encoding="utf-8")
    for name, guide in policy["external_guides"].items():
        ref, source = guide["source_ref"], guide["source_path"]
        # A supplied digest asserts checkout bytes, independently of the historical ref.
        if "source_sha256" in guide:
            source_sha = guide["source_sha256"]
            source_path = ROOT / source
            if not isinstance(source_sha, str) or not re.fullmatch(r"[0-9a-f]{64}", source_sha):
                errors.append(f"{POLICY}: {name} needs an exact source digest")
            elif (Path(source).is_absolute() or ".." in Path(source).parts
                  or source_path.resolve() != source_path.absolute()
                  or not source_path.is_file() or source not in tracked
                  or hashlib.sha256(source_path.read_bytes()).hexdigest() != source_sha):
                errors.append(f"{POLICY}: {name} source snapshot differs")
        if not re.fullmatch(r"[0-9a-f]{40}", ref):
            errors.append(f"{POLICY}: {name} needs an immutable source ref")
            continue
        if ((ref, source) not in guides
                and (git("cat-file", "-t", ref).strip() != b"commit"
                     or git("cat-file", "-t", f"{ref}:{source}").strip() != b"blob")):
            errors.append(f"{POLICY}: {name} must bind a file at an exact commit")
        source_binding = f"{ref}:{source}"
        if source_binding not in source_index:
            errors.append(f"docs/README.md: {name} immutable guide source link missing")
        if guide["status"] == "pending":
            if guide["url"] is not None:
                errors.append(f"{POLICY}: {name} pending URL must be null")
        elif (guide["status"] != "published" or not isinstance(guide["url"], str)
              or not guide["url"].startswith("https://rmux.io/docs/") or ref not in guide["url"]):
            errors.append(f"{POLICY}: {name} guide URL must be versioned by source SHA")
        else:
            published_urls.add(guide["url"])
    for path in ("README.md", "docs/README.md"):
        text = (ROOT / path).read_text(encoding="utf-8")
        for url in re.findall(rf'(?:https?://[^\s"<>`()]*)?/releases/tag/{re.escape(RELEASE_REF)}[^\s"<>`()]*', text):
            if url != release_url:
                errors.append(f"{path}: release URL requires matching published receipt evidence")
        for url in re.findall(r'https://rmux\.io/docs/[^\s"<>)]*', text):
            if url not in published_urls and url not in references:
                errors.append(f"{path}: hosted guide absent from versioned or navigation allowlist")
    from bench.publication import snapshot_errors
    errors.extend(snapshot_errors(ROOT))
    return errors


def main():
    try:
        errors = check()
    except (OSError, ValueError, KeyError, TypeError, ImportError, subprocess.CalledProcessError) as error:
        errors = claim_errors((ROOT / "README.md").read_text(encoding="utf-8"), "README.md") + [str(error)]
    for error in errors:
        print(f"release-docs: {error}", file=sys.stderr)
    if errors:
        return 1
    print("release-docs-allowlist=ok")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
