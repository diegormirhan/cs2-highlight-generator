# Builds dist\CS2 Highlights\ (portable app) and, if Inno Setup is installed, dist\CS2Highlights-Setup.exe.
#   powershell -ExecutionPolicy Bypass -File scripts\build.ps1 [-Ffmpeg C:\path\ffmpeg.exe]
param([string]$Ffmpeg = "")
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot)
$out = "dist\CS2 Highlights"
$version = (Select-String '^version = "(.+)"' src-tauri\Cargo.toml | Select-Object -First 1).Matches[0].Groups[1].Value
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "src-tauri\target" }

if (-not $Ffmpeg) { $Ffmpeg = & "$PSScriptRoot\bundled-ffmpeg.ps1" -Target $target }
$Ffmpeg = (Resolve-Path -LiteralPath $Ffmpeg).Path
$env:PATH = "$(Split-Path -Parent $Ffmpeg);$env:PATH"
if (-not (Test-Path tools\hlae\HLAE.exe)) {
    throw "HLAE not found: extract hlae_<version>.zip (github.com/advancedfx/advancedfx/releases) to tools\hlae"
}
if (-not (Test-Path .env)) { Copy-Item .env.example .env }
if (-not (Test-Path node_modules)) { npm ci; if ($LASTEXITCODE) { throw "npm ci failed" } }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~" # or the program carries the name of who built it
npm run build
if ($LASTEXITCODE) { throw "The interface did not build" }
cargo test --release --manifest-path src-tauri\Cargo.toml
if ($LASTEXITCODE) { throw "Tests failed" }
npx tauri build --no-bundle
if ($LASTEXITCODE) { throw "The app did not build" }

# The skins of this PC stay out of Git: the first build starts from the clean file.
$cfg = "tools\demotools2\DemoTools2.cfg"
if (-not (Test-Path $cfg)) { Copy-Item tools\demotools2\DemoTools2.default.cfg $cfg }
# Skins edited inside the packaged app survive a rebuild.
$skins = "$out\tools\demotools2\DemoTools2.cfg"
if (Test-Path $skins) { Copy-Item $skins tools\demotools2\ -Force }
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory "$out\tools", "$out\ffmpeg" -Force | Out-Null
Copy-Item "$target\release\cs2-highlights.exe" "$out\CS2 Highlights.exe"
# Windows keeps showing the old icon of a file that was replaced, until told.
Add-Type -Name Shell -Namespace Win -MemberDefinition '[DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern void SHChangeNotify(int e, uint f, string a, IntPtr b);'
foreach ($p in (Resolve-Path "$out\CS2 Highlights.exe").Path, "$([Environment]::GetFolderPath('Desktop'))\CS2 Highlights.lnk") { [Win.Shell]::SHChangeNotify(0x2000, 0x1005, $p, [IntPtr]::Zero) } # this item changed
[Win.Shell]::SHChangeNotify(0x08000000, 0x1000, $null, [IntPtr]::Zero) # icons changed
Copy-Item tools\hlae, tools\demotools2 "$out\tools" -Recurse
Remove-Item "$out\tools\hlae\ffmpeg\ffmpeg.ini" -ErrorAction SilentlyContinue # a path of this PC; the app writes it again
Copy-Item $Ffmpeg "$out\ffmpeg\ffmpeg.exe"
Copy-Item CREDITS.txt $out

$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
    & $iscc /Qp "/DVersion=$version" scripts\installer.iss
    if ($LASTEXITCODE) { throw "The installer failed" }
    # What goes to a release on GitHub, whose tag must be v$version: the app looks for this file name to update itself.
    $release = "releases\v$version"
    New-Item -ItemType Directory $release -Force | Out-Null
    Copy-Item dist\CS2Highlights-Setup.exe $release -Force
    if (-not (Test-Path "$release\notes.txt")) { "## What's new`r`n`r`n- " | Out-File "$release\notes.txt" -Encoding utf8 }
    Write-Host "Installer: $release\CS2Highlights-Setup.exe"
}
Write-Host "Portable app: $out\CS2 Highlights.exe"
