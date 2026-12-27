# Program status (OSC 7501)

rmux implements revision 0.4 of the terminal-local
[Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status).
A program can report `idle`, `working`, `done`, `blocked` or `error`, or clear
records. Query `OSC 7501 ; ? ST` is answered directly by the pane's terminal
parser, including when detached; no supporting outer terminal is required.
Both BEL and ESC-backslash termination are accepted, with matching replies.
An incomplete, malformed or cancelled sequence (CAN or SUB) leaves status
unchanged and gets no reply.
A program can report without first querying for support.

## Formats

Use `#{pane_program_status_label}` for a human-readable status. A blocked
pane might say `Pane %4 reported an input request (author unknown)`. The
label uses only the pane ID and the state. It is empty without a summary.
RMUX does not add the label to your status line or install shell hooks.

These examples use detached CLI format expansion.

```sh
rmux display-message -p -t work:0.0 '#{pane_program_status_label}'
rmux display-message -p -t work:0.0 '#{pane_program_status_json}'
rmux list-sessions -F '#{session_name} #{session_program_status_json}'
```

`pane_program_status_json` is a JSON object containing `version: 1`, `observed`,
`summary` and `records`. `observed` distinguishes never-reported from a previously
reported terminal whose records were cleared/expired. `summary` is null when
empty; `records` contains all validated records, oldest update first.

The summary prioritizes `blocked > working > error > done > idle`, newest first
on ties, and resolves inherited application IDs. The stored records preserve
explicit application IDs rather than materializing inheritance.

Both the pane JSON and each pane in the session JSON include `pane_id`,
`scope: "pane"` and `author_verified: false`. These fields apply to the
summary and all records. The PTY cannot authenticate the writer. An
`app` value is a claim in the stream and may even come from a parent
record. Never use it or the foreground command to identify who asked a
question. Inspect the pane before answering.

The scalar formats expose the summary.

- `pane_program_status_label` (pane, report and unknown author)
- `pane_program_status` (state)
- `pane_program_status_app`, `pane_program_status_id`, `pane_program_status_kind`
- `pane_program_status_progress`, `pane_program_status_title`, `pane_program_status_message`

`session_program_status_json` returns `version: 1` and `panes`, each with
`pane_id`, `window_index`, `pane_index`, `observed` and `summary`. It supports a
single batched `list-sessions` request without changing binary protocol frames.
Missing summary values are empty in scalar expansion. JSON should be preferred
when consuming free text through a delimited format.

## Lifetime and bounds

Records belong to the pane, not its primary/alternate screen. Resize, scrollback
clearing, screen switching and DECSTR preserve records. RIS clears records and
resets `observed`. A respawn creates a new transcript with no old records.

A shell prompt (OSC 133 A) or attached-process exit expires `working`,
`blocked` and `idle` records. `done` and `error` results survive. Late
buffered output cannot restore an active status after exit. A reader
from a previous generation cannot populate a respawned pane.

On Unix, RMUX also uses ordered OSC 133 marks if the shell emits them.
A starts a prompt, C after A starts command output, and D after C ends
the command. RIS clears records but leaves a running command open
for its matching D. Each boundary expires earlier active records
as soon as BEL or the complete ST arrives, even within a single read.
D accepts an optional decimal exit status from 0 to 255. A new A starts
over. An out-of-order C or D cannot dismiss a question. No C is required
to report a status. Windows keeps prompt and process-exit expiry.

Unix foreground group changes retire `working` and `idle` reports. A
child can write before taking the foreground, so each `blocked` report
survives its first group change. A further change retires it unless a
publication probe failed. RMUX checks the group after each read, at
publication and when displaying status.
A failed probe alone never indicates exit. If the publication probe
failed, the first recovered group can already be the one waiting for
input, so its observation preserves pending requests.

During a Unix foreground handoff, RMUX accepts a valid `blocked` request immediately,
including one spanning reads with different or missing foreground
samples. Normal record replacement by ID still applies. Other ambiguous
reports, including `clear`, cannot change the records. Queries still get
replies. All reports can resume at the start of the final run of reads
whose group matches the publication sample, or once the queue and parser
have drained. A carried fragment keeps the handoff rule only through its
own terminator. A following independent report can take effect right away.

Parsing is atomic and bounded: 4096-byte sequences, protocol text/key/ID limits,
strict base64 UTF-8 decoding without control characters, hierarchical clears,
complete record replacement and nearest-ancestor application inheritance. At
most 256 records are retained, evicting the least recently updated record.
Reports never echo untrusted data back into the PTY. Presentation consumers must
treat decoded text as plain text and disarm invisible direction controls.

## Shared terminals and isolation

OSC 133 orders bytes. It cannot identify the writer. If a command writes
a question **before** its D, the D retires it. If a descendant writes
**after** the next prompt, the same bytes could be a question from the
shell itself. Without marks, a complete report can already be queued
when the foreground changes. Even two matching probes or a key read by
the successor cannot distinguish these cases. A stale report can remain
visible indefinitely with an unknown author, and a stale `blocked` can
outrank another record. There is no delay, retry requirement or heartbeat
timeout. Check `records` for other outstanding requests.

### One command per terminal

On Linux, macOS and Windows, keep the original pane by setting
`remain-on-exit on` **before** the program exits. Save
`#{session_name}:#{pane_id}` and wait for `#{pane_dead}` to become `1`.
For example, if the saved value is `work:%4`, run

```text
rmux respawn-pane --isolated work:%4 -- program arg
```

RMUX resolves the exact session and pane ID in the same daemon. It never
falls back to the current pane or a numbered slot. A live process blocks
the launch. The new process gets a fresh PTY (ConPTY on Windows), empty
history and no previous status records. The pane keeps its ID and
`remain-on-exit` stays on for the next launch.

Supply an executable and its arguments directly. Even one word names
an executable. Use an executable file on Windows (`.bat` and `.cmd` are
rejected). Use `-c` for a working directory and repeat `-e NAME=VALUE`
for environment overrides before `--`. The option conflicts with `-k`
and `-t`.

Ordinary `respawn-pane` without `-k` also starts a fresh history in a
retained, exited pane. For example, on Unix a single shell command can
replace the shell with the program using
`rmux respawn-pane -t work:0.0 'exec /path/to/program'`.
Neither form separates writers within a long-lived command sharing
one terminal or verifies the author of a report.
