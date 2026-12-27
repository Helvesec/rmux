# Terminal graphics

RMUX forwards image escape sequences from a pane to the terminal you attached
from. That outer terminal renders the image; RMUX does not decode it.

## Enable passthrough

Forwarding is off by default. Both conditions must be met:

1. Allow passthrough for the pane with `allow-passthrough`.
2. Declare the outer terminal's protocol: `sixel` or `kitty-graphics`.

For SIXEL, add this to your configuration:

```tmux
set -g allow-passthrough on
set -as terminal-features 'xterm*:sixel'
```

You can also declare the capability when attaching:

```sh
rmux -T sixel attach -t work
```

`-T` takes a comma-separated list, may be repeated, and also applies to commands
such as `new-session` that attach a client. Use `-T kitty-graphics` for Kitty
graphics. Changes to `allow-passthrough`, `terminal-features`, and
`terminal-overrides` affect clients already attached. A client's `-T`
declaration stays fixed until it exits.

## Terminal names

Configuration selectors match the attaching client's terminal name from `TERM`.
With an empty or unset `TERM`, only selectors made entirely of stars match:

```tmux
set -as terminal-features '*:sixel'
```

`**` and other all-star forms also match. The `terminal-overrides` equivalent
is `*:Sxl`. Named selectors, `?`, bracket classes, escaped literals such as
`\*`, and empty or malformed selectors do not match an empty name.

RMUX accepts an attach with no terminal name; tmux 3.7b refuses it. This is a
deliberate difference, not a compatibility claim. Stock defaults use named
selectors and are unaffected.

Native Windows attaches without `TERM`, so use an all-star selector or `-T`.
Windows adds context features late in resolution, so removing a feature with
`terminal-overrides` may not win there. Configuration alone does not prove
that a particular console and terminal emulator will render an image.

## Auto-detection

| Protocol | Detected terminals |
| :--- | :--- |
| SIXEL | foot, mintty, mlterm, WezTerm |
| Kitty graphics | Kitty, Ghostty, WezTerm |

Detection reads `TERM` and `TERM_PROGRAM`. Other terminals need an explicit
feature declaration.

## Limits

- Only the attached session's active pane forwards graphics.
- `allow-passthrough=all` is accepted but currently behaves like `on`.
- Forwarding pauses while the pane is in copy mode or another pane mode.
- Images are not stored in the text grid, replayed on reattach, or repainted
  on redraw. Programs that depend on retained images may not display correctly;
  see [#259](https://github.com/Helvesec/rmux/issues/259).

## Kitty Keyboard

Kitty Keyboard is disabled by default. RMUX ignores Kitty keyboard
negotiation and keeps legacy and xterm extended keys. Kitty graphics is
independent.

To try experimental Kitty Keyboard support, run
`cargo build --release --features kitty-keyboard` and restart the daemon
with the new binary. Full protocol support has not been verified.
