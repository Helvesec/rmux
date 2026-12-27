# Human-friendly starter config

RMUX supports native local runtime backends on Linux, macOS, and Windows. It provides tmux-style commands and many tmux-compatible defaults, but it is not a byte-for-byte tmux clone.

This guide shows an ergonomic interactive profile for people who want normal terminal selection by default, easier cwd-preserving split bindings, and explicit clipboard hooks.

## Configuration files

On Linux/macOS, RMUX reads `/etc/rmux.conf`, `~/.rmux.conf`,
`$XDG_CONFIG_HOME/rmux/rmux.conf` and `~/.config/rmux/rmux.conf` in that order.
Automatic discovery loads the same file only once, even through symbolic or
hard links. Separate files with identical contents are still loaded separately.
Explicit repeated `source-file` commands or `-f` arguments are not suppressed.

On Windows, the locations are `%XDG_CONFIG_HOME%\rmux\rmux.conf`,
`%USERPROFILE%\.rmux.conf`, `%APPDATA%\rmux\rmux.conf` and `%RMUX_CONFIG_FILE%`.
If no RMUX config is found, RMUX tries standard `tmux.conf` paths. Unsupported
plugin lines are reported without aborting startup. Set
`RMUX_DISABLE_TMUX_FALLBACK=1` to disable this fallback.

## Starter config

See [`docs/examples/human-friendly.conf`](examples/human-friendly.conf) for the full file.

```tmux
# Safer prefix for heavy shell work.
set -g prefix C-a
unbind C-b
bind C-a send-prefix

# Native selection works like a normal terminal until you opt into pane mouse mode.
set -g mouse off
bind T if-shell -F '#{mouse}' 'set -g mouse off ; display-message "mouse OFF: native terminal selection enabled"' 'set -g mouse on ; display-message "mouse ON: pane mouse mode enabled"'

# Quality-of-life.
set -g history-limit 100000
set -g renumber-windows on
set -g base-index 1
setw -g pane-base-index 1
setw -g mode-keys vi
set -g status-keys vi

# Easier split bindings for keyboard layouts where %, ", or | are awkward.
bind % split-window -h -c "#{pane_current_path}"
bind '"' split-window -v -c "#{pane_current_path}"
bind v split-window -h -c "#{pane_current_path}"
bind b split-window -v -c "#{pane_current_path}"
bind c new-window -c "#{pane_current_path}"

# Pick one clipboard command for your platform, then uncomment it.
# set -s copy-command 'powershell -NoProfile -NonInteractive -Command "[Console]::InputEncoding=[Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())"'
# set -s copy-command 'pbcopy'
# set -s copy-command 'wl-copy'
# set -s copy-command 'xclip -selection clipboard'
bind [ copy-mode
bind -T copy-mode-vi v send-keys -X begin-selection
bind -T copy-mode-vi y send-keys -X copy-pipe-and-cancel
bind -T copy-mode-vi C-c send-keys -X copy-pipe-and-cancel
```

## Why `mouse off` is the ergonomic default here

When RMUX mouse mode is on, the multiplexer receives mouse drag and double-click events. That enables pane-aware selection, resizing, and copy-mode interactions, but it also means native terminal selection no longer behaves like a plain shell.

A common compromise for interactive use is:

- keep `mouse off` by default so drag and double-click selection feel normal
- toggle it on only when you want pane mouse behavior with `prefix + T`

Many terminals also offer a modifier such as `Shift` plus drag to force native selection even when the multiplexer has mouse mode enabled.

## Cwd-preserving splits

`new-window -c "#{pane_current_path}"` and `split-window -c "#{pane_current_path}"` start new shells in the active pane's current directory. The starter config applies this to both the classic tmux-compatible split bindings and the keyboard-layout friendly alternatives.

## Keyboard-layout friendly splits

The classic tmux-compatible split bindings remain important:

- `prefix + %` for left/right panes
- `prefix + "` for top/bottom panes

For users on keyboard layouts where those keys are awkward, it is useful to add plain-letter alternatives:

- `prefix + v` for left/right panes
- `prefix + b` for top/bottom panes

Keeping both bindings means the session stays familiar to tmux users while also becoming easier to operate on non-US keyboards.

## Copying text

With `copy-command` configured, copy-mode actions can send text directly to your platform clipboard.

Common clipboard commands:

- Windows: `powershell -NoProfile -NonInteractive -Command "[Console]::InputEncoding=[Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())"`
- macOS: `pbcopy`
- Linux Wayland: `wl-copy`
- Linux X11: `xclip -selection clipboard`

### The copy-command encoding contract

RMUX writes the selection to the command's standard input as **raw UTF-8
bytes**, byte for byte, exactly like tmux. It never transcodes, and the command
is responsible for declaring how it reads those bytes.

That contract is invisible on Unix, where `pbcopy`, `wl-copy`, and `xclip` all
read UTF-8. It is not invisible on Windows: RMUX runs the command in a hidden
console, and a Windows console child that does not say otherwise decodes its
standard input with the machine's **OEM code page** (`437` on a US install,
`850` on a Western European one). Feeding UTF-8 to such a command turns every
non-ASCII glyph into mojibake: on code page `437`, `─` (`E2 94 80`) arrives as
`ΓöÇ` and `│` (`E2 94 82`) as `Γöé`.

`clip.exe` and a bare `$input | Set-Clipboard` both take the OEM path, so
neither is safe for box-drawing characters, accents, CJK, or emoji. The Windows
command above sets `[Console]::InputEncoding` to UTF-8 before reading, which is
why it round-trips the full selection unchanged.

To avoid an external command entirely, `set-clipboard on` routes copies to the
outer terminal over OSC 52 instead; that payload is base64, so it is immune to
code pages end to end.

`set-clipboard` defaults to `on`: pane applications can store OSC 52 copies
in RMUX buffers and relay them to an attached terminal with OSC 52 support,
including over SSH. This deliberately differs from tmux 3.7b's `external`
default. To ignore application writes while keeping RMUX selections enabled:

```tmux
set -s set-clipboard external
```

`application-clipboard auto` (the default) also writes admitted UTF-8 copies
to an available local backend using the emitting session's environment.
`application-clipboard off` disables that local write and preserves terminal
relay. Missing or failed backends preserve buffers and relay; `copy-command`
is independent. Raw DCS passthrough does not enter this local write path.

Clipboard **reads** are disabled by default, matching measured tmux 3.7b
`get-clipboard off`. With `set-clipboard on`, opt in with
`set -s get-clipboard buffer` (RMUX's latest buffer), `request` (query an eligible
attached terminal), or `both` (query and also store its reply). The terminal
must support and permit OSC 52 reads; Neovim's OSC 52 provider uses the same
pane query path. `external` and `off` keep application queries silent.
Writable native CLI render attachments are eligible for `request`/`both`;
read-only, suspended, closing, stale, wrong-session and desynchronized clients
are excluded.

If a clipboard request goes unanswered, check whether the outer terminal
allows OSC 52 reads. Large copies can fail intermittently on macOS. See the
[clipboard compatibility matrix](tmux-compat-decisions.md#clipboard-policy-target-0111)
for results by terminal and platform.

One practical flow is:

1. `prefix + [` to enter copy-mode
2. move with arrows or `h/j/k/l`
3. press `v` to begin selection
4. press `y`, `Enter`, or a custom `C-c` binding to copy and exit

This keeps shell `Ctrl+C` behavior unchanged outside copy-mode while still giving a fast copy shortcut inside copy-mode.

## Read-only attachments

In RMUX 0.11.1, either command attaches a read-only viewer.

```sh
rmux attach-session -r -t work
rmux attach-session -f read-only -t work
```

The full CLI, the tiny attach path and `new-session -A` when it attaches all
select the same local protection from their attach request. `readonly` is
also accepted as a spelling of the read-only flag. An ordinary attach keeps
its existing behavior.

### What the viewer refuses

A protected client never runs a command delivered through detach-and-exec or
locking, and never obeys a server suspension order. With an older daemon,
including 0.11.0, detach-and-exec restores the terminal and finishes the attach
successfully (exit 0) without running the command. Lock/suspend orders are
answered with `Unlock`; the viewer does not run the lock command or suspend.
This protects the viewer locally, independently of whether the daemon has
been updated. On Unix, input/output resume before that acknowledgement so an
immediate server reply is not lost.

The updated daemon also refuses to enqueue these orders for a client that
has been read-only during its current attachment:

| Requested action | Result for a protected client |
| --- | --- |
| `detach-client -t client -E command` | Plain detach; caller receives `client is read-only: -E refused, client detached without command`. |
| `detach-client -a -E command` or `-s session -E command` | Protected clients detach without executing; ordinary clients retain `-E` behavior. |
| `lock-client -t client` | Error `client is read-only: lock-client refused`; no lock or suspension. |
| `suspend-client -t client` | Error `client is read-only: suspend-client refused`; no suspension. |
| `lock-session`, `lock-server`, or automatic `lock-after-time` | Skip protected clients and continue locking eligible ordinary clients. |

Plain detach and display updates remain available. This is protection against
these server-to-client command/suspend orders; read-only attachment is not a
sandbox for applications running in panes or a new daemon access-control role.

### Protection lasts for the attachment

Local protection is selected when the terminal attaches. A positive
`read-only` or `readonly` token makes that policy permanent for the client
process, even if a later `!read-only` cancels the server flag in the same
request. The local selector also treats `restricted-writer` conservatively as
a hardening token; the current daemon does not accept it as a client flag, so
use `-r` or `read-only` for a working CLI invocation.

On the daemon, entering read-only later through `refresh-client -f`,
`switch-client -r`, `server-access -r` or a nested `attach-session` also
permanently refuses execution orders for that attach generation. Clearing the
read-only flag, switching sessions or restoring write access does not clear
this refusal. An originally ordinary client's local policy is not retroactively
changed by the daemon; the updated daemon supplies the later refusal. To
obtain ordinary command handling again, end the protected attachment and
make a fresh ordinary attachment, subject to current server permissions.

### Updating clients and embedding the terminal

| Components updated | Protection supplied |
| --- | --- |
| CLI/tiny client only | A read-only attach request selects local refusal even with a 0.11.0 daemon. |
| Daemon only | Refuses execution orders for registered clients that become read-only, including older clients. |
| Both | Local request policy and daemon attach-generation refusal both apply. |

The client and daemon protections for read-only attachments add no wire
messages and leave the wire version unchanged. To avoid mixing 0.11.0 and
0.11.1, [upgrade the client, daemon and SDK together](release/0.11.1.md#before-upgrading).

`rmux-client` embedders can use `attach_terminal_with_options` with
`AttachTerminalOptions::new().with_policy(AttachTerminalPolicy::hardened())`.
Existing terminal entry points and default options retain `ordinary()`;
embedding code must opt in. Optional resize/Windows console-key capabilities
still require daemon negotiation before enabling them. See the
[policy API](../crates/rmux-client/src/attach/policy.rs) and
[CLI request selector](../src/attach_policy.rs).

For platform-specific limitations, including the Windows 10 launcher issue,
see the [0.11.1 release notes](release/0.11.1.md#known-limitations).

## Window vs pane mental model

If you come from a regular terminal, the biggest usability confusion is usually this:

- `new-window` creates a new tab-like screen
- `split-window` creates another visible pane in the current screen

If you only see one shell after creating a new window, nothing is broken. You opened a new window, not a split pane.
