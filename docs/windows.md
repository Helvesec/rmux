# Windows setup

## Install from the ZIP

Download the Windows x86_64 ZIP from the [0.11.0 release](https://github.com/Helvesec/rmux/releases/tag/v0.11.0).
Extract the whole archive, then run its `install.ps1` or add the extracted
package root to your `PATH`.

Keep `rmux.exe`, `rmux-daemon.exe`, `libexec/rmux/rmux.exe`, and the companion
files together. Copying only `rmux.exe` is not a complete installation.
Set `RMUX_DISABLE_TINY_CLI=1` to use the full CLI helper while diagnosing a
command compatibility issue.

Before upgrading from 0.10, save your work and stop the old server. Stopping
it ends its sessions. See the [release notes](release/0.11.0.md#before-upgrading).

## Remove an archive installation

Use the installer from the same archive as the installed version:

```powershell
& .\install.ps1 -Uninstall -InstallDir 'C:\rmux-local\bin' -PreviousPackageRoot 'C:\packages\rmux-0.11.0-windows-x86_64'
```

`-InstallDir` names the directory containing `rmux.exe`, not its parent.
`-PreviousPackageRoot` must contain the original package, including
`share/rmux/package-layout.tsv` and `SHA256SUMS.txt`. Removal supports package
layouts v3 and v4; it does not support the v2 layout used by 0.10.0.

The installer verifies hashes before removal. It refuses missing, modified,
locked or redirected package files and repeated removal. It preserves unrelated
files and user configuration, and rolls back if removal fails. It does not
remove package-manager installations or persistent PATH/registry entries.

## Daemon lifetime

Windows applications can run inside a job that controls their child processes.
RMUX first tries to start its daemon outside that job. If Windows refuses,
the CLI and SDK start it inside the job without inheriting launcher handles.
The client prints a `job-bound` warning; the startup event also reports this
through `StartupReadyEvent::is_job_bound`.

A job-bound daemon can be stopped when its enclosing job closes. This includes
ancestor jobs that remain after partial breakaway. The explicit breakaway
helper keeps its stricter policy for API compatibility.

## Keyboard behavior

With `cmd` as the target shell, Ctrl+A sends C-Home followed by S-End. This
selects the command line instead of sending tmux 3.7b's `0x01` byte, regardless
of `extended-keys`. Other shells use mode-dependent encoding, including `0x01`
with `extended-keys=off`.

Sending C-c through `send-keys` to Windows PowerShell has a known limitation;
the follow-up is planned for 0.11.1. Do not treat it as a reliable interrupt
for automation in 0.11.0.

## Bundled console runtime

Windows x64/MSVC archives include Microsoft.Windows.Console.ConPTY
1.24.260710001: `conpty.dll` and `OpenConsole.exe`, file version
1.24.2607.10001. Copies sit beside the daemon and the full CLI helper.

`share/rmux/conpty-runtime.json` records the upstream package, hashes and
architecture. Its Microsoft MIT license is under
`share/licenses/Microsoft.Windows.Console.ConPTY/LICENSE`. Packaging checks
the official NuGet digest and Microsoft's Authenticode signatures; this does
not mean the RMUX executable itself is Authenticode-signed. RMUX does not
download the companion runtime at startup.

For a local packaging build, pass `-ConptyPackage <verified.nupkg>` to
`scripts/package-windows.ps1`. For diagnosis, set
`RMUX_CONPTY_NO_PASSTHROUGH=1` before starting a new daemon to use the system
console instead. Its OSC and fragmented Kitty behavior can differ from the
bundled runtime.

Windows 10 is not qualified for RMUX 0.11. Windows 11 results and Microsoft's
upstream minimum build do not establish Windows 10 support. See [#238](https://github.com/Helvesec/rmux/issues/238).
The release's Windows package targets x86_64 MSVC, not ARM64, x86, GNU targets
or execution under architecture emulation.

See [terminal graphics](terminal-graphics.md) for passthrough configuration
and its limits.
