$ErrorActionPreference = 'Stop'
$pin = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'vpxtool-pin.json') -Raw | ConvertFrom-Json
$tag = "v$($pin.version)"
$name = "vpxtool-windows-x86_64-$tag.zip"
$archive = Join-Path $env:RUNNER_TEMP $name
Invoke-WebRequest -Uri "https://github.com/francisdb/vpxtool/releases/download/$tag/$name" -OutFile $archive
$expectedSha256 = $pin.windows_x64_archive_sha256
$actualSha256 = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualSha256 -ne $expectedSha256) {
  throw "VPXTool release checksum mismatch: $actualSha256"
}
$installDirectory = Join-Path $env:RUNNER_TEMP "vpxtool-$tag"
Expand-Archive -LiteralPath $archive -DestinationPath $installDirectory -Force
$vpxtool = Join-Path $installDirectory 'vpxtool.exe'
if (-not (Test-Path -LiteralPath $vpxtool -PathType Leaf)) {
  throw 'The pinned VPXTool release executable was not found in the archive.'
}
if ((Get-FileHash -LiteralPath $vpxtool -Algorithm SHA256).Hash -ne $pin.windows_x64_executable_sha256) {
  throw 'VPXTool executable checksum mismatch.'
}
$version = (& $vpxtool --version | Out-String).Trim()
if ($LASTEXITCODE -ne 0) {
  throw 'The pinned VPXTool version probe failed.'
}
if (($version -split "\s+") -cnotcontains "git:$tag") {
  throw "Unexpected VPXTool version output: $version"
}
"VPXTOOL_PATH=$vpxtool" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8
Write-Output $version
