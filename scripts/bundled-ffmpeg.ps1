# Only the build machine downloads this file. The installed app works offline.
param([Parameter(Mandatory)][string]$Target)
$ErrorActionPreference = "Stop"
$version = "8.1.2"
$name = "ffmpeg-$version-essentials_build"
$zipHash = "db580001caa24ac104c8cb856cd113a87b0a443f7bdf47d8c12b1d740584a2ec"
$exeHash = "1326dde4c84ff1f96fe6b8916c5bed29e163e9b5dccf995f6f3db069d143ec5e"
$dir = New-Item -ItemType Directory -Force -Path (Join-Path $Target $name)
$exe = Join-Path $dir.FullName "ffmpeg.exe"
if ((Test-Path -LiteralPath $exe) -and (Get-FileHash -LiteralPath $exe).Hash -eq $exeHash) {
    return $exe
}

$zip = Join-Path $dir.FullName "$PID.zip"
$temp = Join-Path $dir.FullName "$PID.tmp"
try {
    $url = "https://github.com/GyanD/codexffmpeg/releases/download/$version/$name.zip"
    curl.exe --fail --silent --show-error --location --proto "=https" --retry 2 --output $zip $url
    if ($LASTEXITCODE) { throw "FFmpeg download failed. For offline builds pass -Ffmpeg C:\path\ffmpeg.exe." }
    if ((Get-FileHash -LiteralPath $zip).Hash -ne $zipHash) { throw "Unexpected FFmpeg archive hash" }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $entry = $archive.GetEntry("$name/bin/ffmpeg.exe")
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $temp)
    } finally { $archive.Dispose() }
    if ((Get-FileHash -LiteralPath $temp).Hash -ne $exeHash) { throw "Unexpected FFmpeg executable hash" }
    Move-Item -LiteralPath $temp -Destination $exe -Force
    return $exe
} finally {
    Remove-Item -LiteralPath $zip, $temp -ErrorAction SilentlyContinue
}
