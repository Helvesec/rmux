"""Published benchmark metadata and reproducible documentation output."""

import datetime as dt
import csv
import hashlib
from html.parser import HTMLParser
import json
from pathlib import Path
import re


PLATFORMS = ("linux", "macos", "windows")
ASSET_NAMES = ("campaign.json", "linux.csv", "macos.csv", "windows.csv",
               "hero-v0.11.0-rmux-dark.svg", "hero-v0.11.0-rmux-light.svg")


class Tables(HTMLParser):
    def __init__(self):
        super().__init__()
        self.tables = []
        self.row = self.cell = None

    def handle_starttag(self, tag, attrs):
        if tag == "table":
            self.tables.append([])
        elif tag == "tr":
            if not self.tables:
                raise ValueError("benchmark row outside a table")
            self.row = []
        elif tag in ("td", "th"):
            self.cell = ""

    def handle_data(self, data):
        if self.cell is not None:
            self.cell += data

    def handle_endtag(self, tag):
        if tag in ("td", "th") and self.cell is not None:
            if self.row is None:
                raise ValueError("benchmark cell outside a row")
            self.row.append(self.cell.strip())
            self.cell = None
        elif tag == "tr" and self.row is not None:
            self.tables[-1].append(self.row)
            self.row = None


def table_errors(page, directory):
    parsed = Tables()
    parsed.feed(page)
    if len(parsed.tables) != 3:
        return ["docs/benchmarks.md: expected three measured tables"]
    errors = []
    for platform, table in zip(("linux", "windows", "macos"), parsed.tables):
        with (directory / (platform + ".csv")).open(encoding="utf-8", newline="") as stream:
            medians = {(row["scenario"], row["tool"]): float(row["p50_ms"])
                       for row in csv.DictReader(stream)}
        if not table or len(table) != 11:
            errors.append(f"docs/benchmarks.md: expected ten {platform} operations")
            continue
        columns = table[0][1:]
        expected = {"linux": ["rmux", "tmux", "zellij", "screen", "vs tmux"],
                    "macos": ["rmux", "tmux", "screen", "vs tmux"], "windows": ["rmux"]}
        if columns != expected[platform]:
            errors.append(f"docs/benchmarks.md: {platform} measured columns differ")
        for row in table[1:]:
            if len(row) != len(columns) + 1:
                errors.append(f"docs/benchmarks.md: malformed {platform} row")
                continue
            for column, cell in zip(columns, row[1:]):
                if column == "vs tmux":
                    own, base = (medians.get((row[0], tool)) for tool in ("rmux", "tmux"))
                    if own is None or base is None:
                        expected = "-"
                    elif 0.80 <= base / own <= 1.25:
                        expected = "≈ same speed"
                    elif base < own:
                        expected = f"{own / base:.1f}x slower"
                    else:
                        expected = f"{base / own:.1f}x faster"
                    if not cell.endswith(expected):
                        errors.append(f"docs/benchmarks.md: {platform} ratio differs from CSV")
                else:
                    median = medians.get((row[0], column))
                    expected = "-" if median is None else f"{median:.3f} ms"
                    if cell != expected:
                        errors.append(f"docs/benchmarks.md: {platform} {column} value differs from CSV")
    return errors


def read_campaign(path):
    campaign = json.loads(Path(path).read_text(encoding="utf-8"))
    fields = {"version", "scripts_sha", "binary_sha", "campaign_url", "comparison_url",
              "generated_at", "inputs"}
    if not isinstance(campaign, dict) or set(campaign) != fields:
        raise ValueError("benchmark campaign fields differ")
    if campaign["version"] != "0.11.0":
        raise ValueError("unsupported benchmark publication version")
    for field in ("scripts_sha", "binary_sha"):
        if not isinstance(campaign[field], str) or not re.fullmatch(r"[0-9a-f]{40}", campaign[field]):
            raise ValueError("benchmark campaign needs exact script and binary revisions")
    base = "https://github.com/Helvesec/rmux-packages/releases/"
    if campaign["campaign_url"] != base + "tag/benchmarks-0.11.0-20261201":
        raise ValueError("unexpected benchmark campaign URL")
    if campaign["comparison_url"] != (base + "download/benchmarks-0.11.0-20261201/"
                                      "annexe-0.10.0-contre-0.11.0.md"):
        raise ValueError("unexpected benchmark comparison URL")
    dt.datetime.strptime(campaign["generated_at"], "%Y-%m-%dT%H:%M:%SZ")
    if not isinstance(campaign["inputs"], dict) or set(campaign["inputs"]) != set(PLATFORMS):
        raise ValueError("benchmark publication needs all three platforms")
    for entry in campaign["inputs"].values():
        if not isinstance(entry, dict) or set(entry) != {"json_sha256", "csv_sha256"} or any(
                not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{64}", value)
                for value in entry.values()):
            raise ValueError("benchmark publication needs exact JSON and CSV hashes")
    return campaign


def load_campaign(path, payloads, inputs, csv_renderer):
    campaign = read_campaign(path)
    if len(inputs) != 3 or len(payloads) != 3:
        raise ValueError("benchmark publication needs exactly three JSON inputs")
    expected = {entry["json_sha256"] for entry in campaign["inputs"].values()}
    if {hashlib.sha256(path.read_bytes()).hexdigest() for path in inputs} != expected:
        raise ValueError("benchmark JSON differs from the published campaign")
    if {payload["platform"]["id"] for payload in payloads} != set(PLATFORMS):
        raise ValueError("benchmark platform set differs")
    for payload in payloads:
        platform = payload["platform"]["id"]
        if payload.get("git", {}).get("commit") != campaign["scripts_sha"]:
            raise ValueError("benchmark measurement-script revision differs")
        if payload.get("tool_versions", {}).get("rmux") != "rmux " + campaign["version"]:
            raise ValueError("benchmark binary version differs")
        digest = hashlib.sha256(csv_renderer(payload).encode()).hexdigest()
        if digest != campaign["inputs"][platform]["csv_sha256"]:
            raise ValueError("benchmark CSV differs from the published measurements")
    return campaign


def snapshot_errors(root):
    directory = Path(root) / "docs/benchmarks"
    campaign = read_campaign(directory / "campaign.json")
    errors = []
    for platform in PLATFORMS:
        path = directory / (platform + ".csv")
        if (path.is_symlink() or not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest()
                != campaign["inputs"][platform]["csv_sha256"]):
            errors.append("docs/benchmarks/" + platform + ".csv: published measurements differ")
    page = (Path(root) / "docs/benchmarks.md").read_text(encoding="utf-8")
    for value in (campaign["scripts_sha"], campaign["binary_sha"], campaign["campaign_url"],
                  campaign["comparison_url"], "0.80x to 1.25x", *ASSET_NAMES[1:]):
        if value not in page:
            errors.append("docs/benchmarks.md: published campaign reference missing: " + value)
    errors.extend(table_errors(page, directory))
    return errors


def published_markdown(payloads, asset_dir, rows, campaign, section, picture):
    stem = "hero-v" + campaign["version"] + "-rmux"
    hero = picture(f"{asset_dir.name}/{stem}-dark.svg", f"{asset_dir.name}/{stem}-light.svg",
                   "RMUX 0.11.0 benchmarks")
    sections = "\n\n".join(section(payload, rows, asset_dir, with_icons=True) for payload in payloads)
    return f'''<!-- Generated by scripts/bench/render.py --publish-docs. -->
<div align="center">

{hero}

</div>

[Campaign and source JSON]({campaign['campaign_url']}) · [0.10 vs 0.11]({campaign['comparison_url']})

Measured on December 1, 2026. Scripts: `{campaign['scripts_sha']}`.
Published v0.11.0 binaries: `{campaign['binary_sha']}`.
The measurement-script revision is not public yet.

{sections}

## Method

Lower p50 latency is better. Unix runs use 15 iterations; Windows uses 5.
The CSVs contain every sample, p50 and p95. `≈ same speed` spans 0.80x to 1.25x.
`-` means unavailable or not measured, never an estimated result.

Linux was measured on x86_64; macOS on a Mac mini with Apple Silicon.
Windows 11 was measured natively, with no native comparator and no speed ratio.
Zellij was excluded on macOS because its session cleanup failed intermittently.
Zellij and GNU screen rows cover exact equivalents or close approximations.

Linux timings cluster near the measurement driver's resolution, which can hide
small differences. Results describe these machines and workloads, not a general
speed ranking. On macOS, leftover shells were stopped after each run.

The separate 0.10/0.11 comparison covers Linux and macOS. Windows 0.10 did not
start in this measurement setup.

## Regenerate

Download the campaign JSON files, then run from the repository root:

```sh
python3 scripts/bench/render.py ../campaign/json/*.json --native-only \\
  --publish-docs --campaign docs/benchmarks/campaign.json \\
  --output docs/benchmarks.md --asset-dir docs/benchmarks
```

Campaign recorded at `{campaign['generated_at']}`.
'''


def methodology(
    generated: str,
    commit: str,
    *,
    low: float = 0.80,
    high: float = 1.25,
) -> str:
    return f"""## Reproducing

Run the scripts locally on each OS, gather the JSON files, and generate the Markdown:

```bash
scripts/bench/run-unix.sh --out ../rmux-benchmarks/linux.json
scripts/bench/run-windows.ps1 -Out ../rmux-benchmarks/windows.json
scripts/bench/run-unix.sh --out ../rmux-benchmarks/macos.json
python3 scripts/bench/render.py ../rmux-benchmarks/*.json --native-only --output ../rmux-benchmarks/report.md --asset-dir ../rmux-benchmarks/assets
```

Each OS measures itself locally, so no number here includes SSH or remote-shell latency.

Note: Scripts run safely in isolated sessions and only kill their own test processes.

## Methodology

The `render.py` script writes campaign Markdown and linked CSVs outside the source content, based on the JSON results. Attach them with the original JSON evidence to the campaign; publication URL pending until that campaign exists.

Each JSON artifact records the commit, platform, tool versions and every p50/p95 sample behind a cell.

`-`: Operation is unavailable or not comparable. Missing adapters and failed samples are omitted, never estimated.

Zellij and GNU screen: results only show exact equivalents or close approximations.

The campaign command uses `--native-only`: compatibility-layer columns and ratios are omitted. Windows comparators need an explicit native environment; RMUX is the native Windows collector. Without a native comparator, no ratio is displayed. The original JSON and raw CSV evidence retain all measurements. Without `--native-only`, the diagnostic renderer labels compatibility-layer tools; that output is not the publication campaign.

`≈ same speed` spans {low:.2f}x to {high:.2f}x, the spread repeated samples actually show on these hosts; a narrower claim would publish host noise as a result.

Generated at `{generated}` from commit `{commit}`.
"""
