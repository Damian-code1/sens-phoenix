param([Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'
Set-Location (Resolve-Path "$PSScriptRoot\..\..")

function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program $($Arguments -join ' ') failed" }
}

if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$') { throw "write the version like 1.0.1, without the v" }
if (git tag --list "v$Version") { throw "v$Version already exists" }
$current = [regex]::Match([IO.File]::ReadAllText("$PWD\Cargo.toml"), '(?m)^version = "([^"]+)"').Groups[1].Value

if ($current -ne $Version) {
    $manifest = [IO.File]::ReadAllText("$PWD\Cargo.toml")
    $manifest = [regex]::new('(?m)^version = "[^"]+"').Replace($manifest, "version = `"$Version`"", 1)
    [IO.File]::WriteAllText("$PWD\Cargo.toml", $manifest)
    Invoke-Checked cargo @('update', '--workspace')
}

git status --short
$answer = Read-Host "Publish these changes as v$Version (now $current)? [y/N]"
if ($answer -notin 'y', 'Y', 's', 'S') { throw 'nothing was published' }

Invoke-Checked git @('add', '--all')
git diff --cached --quiet
if ($LASTEXITCODE -ne 0) { Invoke-Checked git @('-c', 'user.name=Damian-code1', '-c', 'user.email=175708218+Damian-code1@users.noreply.github.com', 'commit', '-m', "Release v$Version") }
Invoke-Checked git @('tag', "v$Version")
Invoke-Checked git @('push', 'sens', 'HEAD:main', "v$Version")
"GitHub is building v${Version}: https://github.com/Damian-code1/sens-phoenix/actions"
