param([Parameter(Mandatory = $true)][string]$FixtureRoot)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = Split-Path -Parent $PSScriptRoot
. (Join-Path $repo 'scripts/packaging/layout-tool.ps1')
. (Join-Path $repo 'scripts/packaging/stage-layout.ps1')
if (Test-Path -LiteralPath $FixtureRoot) { throw 'use a fresh fixture directory' }
New-Item -ItemType Directory -Path $FixtureRoot | Out-Null
$FixtureRoot = (Resolve-Path -LiteralPath $FixtureRoot).Path
$initialEncoding = [Console]::OutputEncoding
$initialPythonEncoding = $env:PYTHONIOENCODING
try {
    # ASCII source also runs on Windows PowerShell 5.1 without a UTF-8 BOM.
    # Start with a legacy decoder and a Python encoder that cannot emit Japan.
    [Console]::OutputEncoding = [Text.Encoding]::GetEncoding(437)
    $env:PYTHONIOENCODING = 'cp1252'
    foreach ($name in @('ascii space', ('caf' + [char]0xe9), ([string][char]0x65e5 + [char]0x672c))) {
        $root = Join-Path $FixtureRoot $name
        New-Item -ItemType Directory -Path $root | Out-Null
        [IO.File]::WriteAllText((Join-Path $root 'LICENSE-MIT'), $name)
        $plan = @(Invoke-LayoutTool @('stage-plan', '--variant', 'windows-archive', '--repo', $root, '--only-sources', 'repo'))
        if ($plan.Count -lt 2) { throw 'projection lost its line-oriented shape' }
        $row = @($plan | Where-Object { ($_ -split "`t")[1] -ceq 'LICENSE-MIT' })
        if ($row.Count -ne 1 -or ($row[0] -split "`t")[0] -cne (Join-Path $root 'LICENSE-MIT')) {
            throw 'Unicode source path changed at the Python/PowerShell boundary'
        }
        $stage = Join-Path $root 'stage'
        Copy-LayoutStagePlan -Plan $row -Stage $stage | Out-Null
        if ([IO.File]::ReadAllText((Join-Path $stage 'LICENSE-MIT')) -cne $name) { throw 'staging changed the source' }
        if ([Console]::OutputEncoding.CodePage -ne 437 -or $env:PYTHONIOENCODING -cne 'cp1252') {
            throw 'successful projection changed caller encodings'
        }
    }
    $refused = $false
    try { Invoke-LayoutTool @('no-such-projection') | Out-Null } catch { $refused = $true }
    if (-not $refused) { throw 'invalid projection was accepted' }
    if ([Console]::OutputEncoding.CodePage -ne 437 -or $env:PYTHONIOENCODING -cne 'cp1252') {
        throw 'failed projection changed caller encodings'
    }
    # Get-LayoutLine still enforces exactly one line, and an absent environment
    # override stays absent after invocation.
    Remove-Item Env:PYTHONIOENCODING
    if ((Get-LayoutLine @('layout-id', '--variant', 'windows-archive')).Length -eq 0) { throw 'identity missing' }
    if (Test-Path Env:PYTHONIOENCODING) { throw 'projection left an encoding override' }
    Write-Output 'PASS layout UTF-8: ASCII, accent, Japanese, staging, failure and caller restoration'
} finally {
    [Console]::OutputEncoding = $initialEncoding
    $env:PYTHONIOENCODING = $initialPythonEncoding
}
