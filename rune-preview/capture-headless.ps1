param([string]$Exe='W:\Dewpoint-Offline\rune-preview-target\debug\dewpoint-rune-preview.exe')
$ErrorActionPreference='Stop'
$expected = 'W:\Dewpoint-Offline\rune-preview-target\debug\dewpoint-rune-preview.exe'
if ((Resolve-Path -LiteralPath $Exe).Path -ne (Resolve-Path -LiteralPath $expected).Path) { throw 'Unexpected executable path' }
$shots=Join-Path $PSScriptRoot 'shots'
New-Item -ItemType Directory -Force $shots | Out-Null
$env:RUNE_CPU_FIRST='only'
$scenes=[ordered]@{ '01_aurora'=''; '02_nord'='nord'; '03_dashboard'='dashboard'; '04_curves'='curves'; '05_profiles'='profiles'; '06_lantern'='lantern'; '07_history'='history'; '08_achievements'='achievements'; '09_settings'='settings'; '10_rose'='rose'; '11_tokyo-night'='tokyo-night'}
foreach($n in $scenes.Keys){
    $out=Join-Path $shots "$n.png"
    $tree=Join-Path $shots "$n.json"
    $args=@('--snap', ('"'+$out+'"'),'--tree',('"'+$tree+'"'),'--size','1440x900','--scale','1.25')
    if($scenes[$n]){$args+=@('--scene',$scenes[$n])}
    $p=Start-Process -FilePath $Exe -ArgumentList $args -WorkingDirectory $PSScriptRoot -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $shots "$n.stdout.txt") -RedirectStandardError (Join-Path $shots "$n.stderr.txt")
    if(-not $p.WaitForExit(60000)) { if(-not $p.HasExited -and $p.Path -eq $expected) { Stop-Process -Id $p.Id -Force }; throw "Timed out exact preview capture $n PID $($p.Id)" }
    if($p.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $out -PathType Leaf)){throw "Capture $n failed ($($p.ExitCode))"}
    Write-Output "$n : $((Get-Item -LiteralPath $out).Length) bytes"
}

