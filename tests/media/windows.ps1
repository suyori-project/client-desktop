# Local to the disposable test executable. No system driver installation.
param([switch]$SkipPlayer)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force 'target/debug' | Out-Null
$Destination = Join-Path (Resolve-Path 'target/debug') 'playback-runtime'
New-Item -ItemType Directory -Force $Destination | Out-Null

function Expand-TestRuntime {
    param([string]$Url, [string]$Sha256, [string[]]$Files)

    $Archive = Join-Path $Destination (Split-Path $Url -Leaf)
    Invoke-WebRequest -Uri $Url -OutFile $Archive
    if ((Get-FileHash -Path $Archive -Algorithm SHA256).Hash -ne $Sha256) {
        throw "Unexpected SHA-256 for $(Split-Path $Archive -Leaf)"
    }
    & 7z e -y "-o$Destination" $Archive @Files
    if ($LASTEXITCODE -ne 0) { throw 'Test runtime extraction failed' }
    foreach ($File in $Files) {
        $Name = Split-Path $File -Leaf
        Copy-Item (Join-Path $Destination $Name) -Destination 'target/debug'
    }
}

$Build = 'https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210'
if (-not $SkipPlayer) {
    Expand-TestRuntime "$Build/mpv-dev-x86_64-20261210-git-afd386480c.7z" `
        '9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5' @('libmpv-2.dll')
}
Expand-TestRuntime "$Build/ffmpeg-x86_64-git-a08586ab6.7z" `
    '88538a10a86184e29afbeae821af0939fef3bcbd4e704c018876a3c2d24a8cee' @('ffmpeg.exe')
Expand-TestRuntime 'https://github.com/pal1000/mesa-dist-win/releases/download/26.3.2/mesa3d-26.3.2-release-msvc.7z' `
    'c84f03ab5732298821e9d72c9d459f5301a1f1a98ce9a195f0e5fabfc8056d08' @('x64/opengl32.dll', 'x64/libgallium_wgl.dll')
