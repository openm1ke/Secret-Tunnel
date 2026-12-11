param([string]$WorkDirectory = (Join-Path $env:TEMP 'secret-tunnel-release-tools'))
$ErrorActionPreference='Stop'
$repo=(Resolve-Path (Join-Path $PSScriptRoot '..')).Path
New-Item -ItemType Directory -Force -Path $WorkDirectory | Out-Null
$source=Join-Path $WorkDirectory 'ProxyBridge'
if(-not(Test-Path -LiteralPath (Join-Path $source '.git'))){
    & git clone --no-checkout https://github.com/InterceptSuite/ProxyBridge.git $source
    if($LASTEXITCODE -ne 0){throw 'ProxyBridge clone failed'}
    & git -C $source checkout --detach cb897b017a88a142ec803c3af138b0ad75c2ae12
    if($LASTEXITCODE -ne 0){throw 'ProxyBridge revision checkout failed'}
}
$driver=Join-Path $WorkDirectory 'WinDivert-2.2.2-A'
if(-not(Test-Path -LiteralPath (Join-Path $driver 'x64/WinDivert64.sys'))){
    $archive=Join-Path $WorkDirectory 'WinDivert-2.2.2-A.zip'
    $downloaded=$false
    $downloadError=$null
    for($attempt=1;$attempt -le 3;$attempt++){
        try {
            Invoke-WebRequest https://github.com/basil00/WinDivert/releases/download/v2.2.2/WinDivert-2.2.2-A.zip -OutFile $archive -TimeoutSec 180
            $downloaded=$true
            break
        } catch {
            $downloadError=$_
            if($attempt -eq 3){break}
            Write-Warning "WinDivert download failed (attempt $attempt/3); retrying in 5 seconds."
            Start-Sleep -Seconds 5
        }
    }
    if(-not $downloaded){
        if(-not(Get-Command gh -ErrorAction SilentlyContinue)){throw $downloadError}
        Write-Warning 'Using the official GitHub release asset API for WinDivert.'
        & gh release download v2.2.2 --repo basil00/WinDivert --pattern WinDivert-2.2.2-A.zip --dir $WorkDirectory --clobber
        if($LASTEXITCODE -ne 0){throw 'WinDivert release asset API download failed'}
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $WorkDirectory -Force
}
$pins=@{
    'x64/WinDivert64.sys'='8DA085332782708D8767BCACE5327A6EC7283C17CFB85E40B03CD2323A90DDC2'
    'x64/WinDivert.dll'='C1E060EE19444A259B2162F8AF0F3FE8C4428A1C6F694DCE20DE194AC8D7D9A2'
    'x64/WinDivert.lib'='C5678D544EB0121A189D1139F54E0C67854DC64D1C897111A27EF2E52CB38EB3'
    'include/windivert.h'='5017A1768C1592FD664C0C2D3D2D30F81FAD4AB98D322B1914C6F0A33FCACDF9'
}
foreach($file in $pins.Keys){
    if((Get-FileHash -LiteralPath (Join-Path $driver $file) -Algorithm SHA256).Hash -ne $pins[$file]){throw "Upstream integrity check failed: $file"}
}
$output=Join-Path $WorkDirectory 'component-build'
& "$PSScriptRoot/build-redirect-core.ps1" -SourceDirectory $source -WinDivertDirectory $driver -OutputDirectory $output
$destination=Join-Path $repo 'src-tauri/resources/proxybridge'
New-Item -ItemType Directory -Force -Path $destination | Out-Null
foreach($file in @('ProxyBridge_CLI.exe','ProxyBridgeCore.dll','WinDivert.dll','WinDivert64.sys','LICENSE.ProxyBridge.txt','LICENSE.WinDivert.txt','source-revision.txt')){
    Copy-Item -LiteralPath (Join-Path $output $file) -Destination (Join-Path $destination $file)
}
$wintunArchive = Join-Path $WorkDirectory 'wintun-0.14.1.zip'
$wintunPin = '07C256185D6EE3652E09FA55C0B673E2624B565E02C4B9091C79CA7D2F24EF51'
if (-not (Test-Path -LiteralPath $wintunArchive)) {
    $download = "$wintunArchive.download"
    Invoke-WebRequest https://www.wintun.net/builds/wintun-0.14.1.zip -OutFile $download -TimeoutSec 90
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $wintunPin) {
        throw 'Wintun download integrity check failed'
    }
    Move-Item -LiteralPath $download -Destination $wintunArchive
}
if ((Get-FileHash -LiteralPath $wintunArchive -Algorithm SHA256).Hash -ne $wintunPin) {
    throw 'Wintun archive integrity check failed'
}
Expand-Archive -LiteralPath $wintunArchive -DestinationPath $WorkDirectory -Force
$wintunDestination = Join-Path $repo 'src-tauri/resources/tun'
New-Item -ItemType Directory -Force -Path $wintunDestination | Out-Null
Copy-Item -LiteralPath (Join-Path $WorkDirectory 'wintun/bin/amd64/wintun.dll') -Destination $wintunDestination -Force
Copy-Item -LiteralPath (Join-Path $WorkDirectory 'wintun/LICENSE.txt') -Destination (Join-Path $wintunDestination 'LICENSE.Wintun.txt') -Force
# The NSIS hooks embed this fresh control-only helper, including in their
# uninstaller. It is not a service payload and accepts no paths or PIDs.
$guardFlagsBefore=$env:RUSTFLAGS
try {
    $env:RUSTFLAGS='-C target-feature=+crt-static'
    & cargo build --manifest-path (Join-Path $repo 'windows-guard/Cargo.toml') --release --bin guard-installer-control --locked
    if($LASTEXITCODE -ne 0){throw 'Guard installer helper build failed'}
    # This is a GUI-subsystem executable: explicitly wait for its own exit code,
    # rather than reading the last console command's $LASTEXITCODE.
    $scopeCheck=Start-Process -FilePath (Join-Path $repo 'windows-guard/target/release/guard-installer-control.exe') -ArgumentList 'check-qa-scope' -Wait -PassThru
    if($scopeCheck.ExitCode -ne 2){throw "Production guard helper scope check returned $($scopeCheck.ExitCode), expected 2"}
    Copy-Item -LiteralPath (Join-Path $repo 'windows-guard/target/release/guard-installer-control.exe') -Destination $destination
} finally {
    $env:RUSTFLAGS=$guardFlagsBefore
}
