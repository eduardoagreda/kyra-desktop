# Tries the installer of Windows as a person would meet it, with no window: installs, installs again over a Kyra that
# runs, and removes it. Only on a runner of CI, for it ends and removes the Kyra of the account that runs it.
#   pwsh scripts/try-installer.ps1 -Installer <Kyra_x.y.z_x64-setup.exe> -Question <the built test windows_app.exe>
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Question
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'only on a runner of CI' }

# Where Kyra keeps what is the person's: never the folder of the program.
$keeps = "$env:LOCALAPPDATA\Kyra"
$program = "$env:LOCALAPPDATA\Programs\Kyra"
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Kyra'
$startup = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$shortcuts = @(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Kyra.lnk'),
    (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Kyra.lnk')
)

function Check([bool]$ok, [string]$what) {
    if (-not $ok) { throw "FAILED: $what" }
    Write-Host "ok: $what"
}

# The processes whose program is in $folder.
function In-Folder([string]$folder) {
    Get-Process | Where-Object { $_.Path -and (Split-Path $_.Path) -eq $folder }
}

function Wait-Until([int]$seconds, [scriptblock]$done) {
    $until = (Get-Date).AddSeconds($seconds)
    while (-not (& $done)) {
        if ((Get-Date) -gt $until) { return $false }
        Start-Sleep -Milliseconds 500
    }
    return $true
}

function Install([string]$arguments) {
    $run = Start-Process $Installer -ArgumentList $arguments -PassThru
    $null = $run.Handle
    Check ($run.WaitForExit(180000)) "the installer ends ($arguments)"
    Check ($run.ExitCode -eq 0) "the installer ends well ($arguments), not with $($run.ExitCode)"
}

function Check-Installed([string]$folder) {
    foreach ($file in 'kyra-desktop.exe', 'kyra-sessiond.exe', 'uninstall.exe') {
        Check (Test-Path "$folder\$file") "$file is in $folder"
    }
    Check (-not (Test-Path "$keeps\kyra-desktop.exe")) 'the program is not in the folder of what Kyra keeps'
    $shell = New-Object -ComObject WScript.Shell
    foreach ($shortcut in $shortcuts) {
        Check (Test-Path $shortcut) "there is $shortcut"
        Check ($shell.CreateShortcut($shortcut).TargetPath -eq "$folder\kyra-desktop.exe") "$shortcut opens what was installed"
    }
    $listed = Get-ItemProperty $entry
    Check ($listed.DisplayVersion -eq $version) "the list of programs says $version"
    Check ($listed.InstallLocation -eq "`"$folder`"") "the list of programs says where: $($listed.InstallLocation)"
}

# Starts the installed Kyra with no KYRA_HOME unless one is given, as its shortcut does, and waits for its window and
# its service.
function Start-Kyra([string]$folder, [string]$kyraHome) {
    if ($kyraHome) { $env:KYRA_HOME = $kyraHome } else { Remove-Item Env:KYRA_HOME -ErrorAction SilentlyContinue }
    $app = Start-Process "$folder\kyra-desktop.exe" -PassThru
    $null = $app.Handle
    $seen = Wait-Until 30 { $app.Refresh(); $app.HasExited -or $app.MainWindowTitle -eq 'Kyra' }
    Check ($seen -and -not $app.HasExited) 'Kyra starts and has its window'
    $env:KYRA_HOME = if ($kyraHome) { $kyraHome } else { $keeps }
    $env:KYRA_TEST_LEFT_MS = '20000'
    $said = & $Question --ignored 2>&1 | Out-String
    Check ($LASTEXITCODE -eq 0 -and $said -match 'test result: ok\. 1 passed') "its service answers: $said"
    $services = @(In-Folder $folder | Where-Object Name -eq 'kyra-sessiond')
    Check ($services.Count -eq 1) "one service runs from $folder"
    $null = $services[0].Handle
    return @{ App = $app; Service = $services[0] }
}

# A terminal in the service, as another program opens one; answers its id and the processes it runs.
function Open-Lane($kyra, [string]$folder) {
    $said = & "$folder\kyra-sessiond.exe" open --cwd $env:SystemRoot --title try -- cmd.exe /k | Out-String
    Check ($LASTEXITCODE -eq 0) "a terminal is opened: $said"
    $shells = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($kyra.Service.Id)" |
        Where-Object Name -eq 'cmd.exe' | ForEach-Object { $_.ProcessId })
    Check ($shells.Count -eq 1) 'the service runs the terminal'
    return @{ Id = ($said | ConvertFrom-Json).id; Shell = $shells[0] }
}

# Both ended when they were asked: one ended by force says 1.
function Check-Ended($kyra, $lane, [string]$folder) {
    Check ($kyra.App.WaitForExit(1000)) 'the app is gone'
    Check ($kyra.App.ExitCode -eq 0) "the app closed as by its button, not $($kyra.App.ExitCode)"
    Check ($kyra.Service.WaitForExit(1000)) 'the service is gone'
    Check ($kyra.Service.ExitCode -eq 0) "the service ended when asked, not $($kyra.Service.ExitCode)"
    Check (Wait-Until 10 { -not (Get-Process -Id $lane.Shell -ErrorAction SilentlyContinue) }) 'its terminal is closed'
}

function Try-Cycle([string]$folder, [string]$arguments, [string]$kyraHome) {
    Write-Host "===== $folder"
    $kept = if ($kyraHome) { $kyraHome } else { $keeps }

    Install $arguments
    Check-Installed $folder

    $kyra = Start-Kyra $folder $kyraHome
    $lane = Open-Lane $kyra $folder

    # Again over it, with no folder given: it goes where it was.
    $old = Get-Date '2000-01-01'
    $programs = "$folder\kyra-desktop.exe", "$folder\kyra-sessiond.exe"
    foreach ($file in $programs) {
        (Get-Item $file).LastWriteTime = $old
        Check ((Get-Item $file).LastWriteTime -eq $old) "$file is dated, to tell it from the new one"
    }
    Remove-Item "$kept\sessions.json"
    Check (-not $kyra.App.HasExited -and -not $kyra.Service.HasExited) 'Kyra runs as it is installed over'
    Install '/S'
    Check-Ended $kyra $lane $folder
    Check-Installed $folder
    foreach ($file in $programs) { Check ((Get-Item $file).LastWriteTime -ne $old) "$file is the new one" }
    Check ((Get-Content "$kept\sessions.json" -Raw).Contains($lane.Id)) 'the service saved its terminals before it ended'

    $kyra = Start-Kyra $folder $kyraHome
    $lane = Open-Lane $kyra $folder

    Set-Content "$kept\marker.txt" 'kept'
    Set-ItemProperty $startup -Name Kyra -Value "$folder\kyra-desktop.exe"
    Check (@(In-Folder $folder).Count -ge 2) 'Kyra runs as it is removed'
    $null = Start-Process "$folder\uninstall.exe" -ArgumentList '/S' -PassThru
    # It works from a copy of itself, so its end is told by what it leaves.
    Check (Wait-Until 120 { -not (Test-Path $folder) -and -not (Test-Path $entry) }) "$folder and its entry are gone"
    Start-Sleep -Seconds 3
    Check-Ended $kyra $lane $folder
    Check (@(Get-Process kyra-desktop, kyra-sessiond -ErrorAction SilentlyContinue).Count -eq 0) 'nothing of Kyra runs'
    foreach ($shortcut in $shortcuts) { Check (-not (Test-Path $shortcut)) "there is no $shortcut" }
    Check ($null -eq (Get-ItemProperty $startup -Name Kyra -ErrorAction SilentlyContinue)) 'nothing of Kyra starts with Windows'
    Check ((Get-Content "$kept\marker.txt") -eq 'kept') "what Kyra kept is in $kept"
    Check (Test-Path "$kept\sessions.json") 'and so is the list of its terminals'
    Remove-Item "$kept\marker.txt"
}

$version = [regex]::Match((Split-Path $Installer -Leaf), '^Kyra_(.+)_x64-setup\.exe$').Groups[1].Value
Check ($version -ne '') "the installer is named after its version: $Installer"
Check (-not (Test-Path $keeps) -and -not (Test-Path $program)) 'the runner starts with nothing of Kyra'
Check (@(Get-Process kyra-desktop, kyra-sessiond -ErrorAction SilentlyContinue).Count -eq 0) 'and with no Kyra running'
# makensis reads the texts of the installer as UTF-8 only with this mark.
$mark = [IO.File]::ReadAllBytes("$PSScriptRoot\..\apps\desktop\src-tauri\windows\hooks.nsh")[0..2] -join ' '
Check ($mark -eq '239 187 191') 'the hooks of the installer begin with the mark of UTF-8'

# DIAG, to be taken out: how the app takes a close of its window.
Install '/S'
foreach ($lane in $false, $true) {
    $k = Start-Kyra $program ''
    if ($lane) { $null = Open-Lane $k $program; Start-Sleep 5 }
    $t = [Diagnostics.Stopwatch]::StartNew()
    $posted = $k.App.CloseMainWindow()
    $gone = $k.App.WaitForExit(30000)
    Write-Host "DIAG lane=$lane posted=$posted gone=$gone code=$(if ($gone) { $k.App.ExitCode }) ms=$($t.ElapsedMilliseconds)"
    $k = Start-Kyra $program ''
    $t = [Diagnostics.Stopwatch]::StartNew()
    $o = & "$program\kyra-sessiond.exe" installer end $program 2>&1 | Out-String
    $code = $LASTEXITCODE
    $null = $k.App.WaitForExit(1000)
    Write-Host "DIAG end=$code ms=$($t.ElapsedMilliseconds) app=$($k.App.HasExited)/$(if ($k.App.HasExited) { $k.App.ExitCode }) service=$($k.Service.HasExited)/$(if ($k.Service.HasExited) { $k.Service.ExitCode }) $o"
}
$null = Start-Process "$program\uninstall.exe" -ArgumentList '/S' -PassThru
$null = Wait-Until 120 { -not (Test-Path $program) -and -not (Test-Path $entry) }
Start-Sleep -Seconds 3

try {
    Try-Cycle $program '/S' ''
    # A computer may not have the runtime of C: neither program asks for it.
    Install '/S'
    foreach ($file in 'kyra-desktop.exe', 'kyra-sessiond.exe') {
        $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes("$program\$file"))
        Check ($text -match 'KERNEL32' -and $text -notmatch 'VCRUNTIME140') "$file carries the runtime of C"
    }
    $null = Start-Process "$program\uninstall.exe" -ArgumentList '/S' -PassThru
    Check (Wait-Until 120 { -not (Test-Path $program) -and -not (Test-Path $entry) }) 'and it is removed again'
    Start-Sleep -Seconds 3

    # A folder with a space and accents, for the program and for what it keeps.
    $root = "$env:RUNNER_TEMP\Prueba de Kyra ñ"
    Try-Cycle "$root\Kyra á" "/S /D=$root\Kyra á" "$root\casa á"

    # Given the folder of what Kyra keeps, the program goes to its own.
    Set-Content "$keeps\marker.txt" 'kept'
    Install "/S /D=$keeps"
    Check-Installed $program
    $null = Start-Process "$program\uninstall.exe" -ArgumentList '/S' -PassThru
    Check (Wait-Until 120 { -not (Test-Path $program) -and -not (Test-Path $entry) }) 'and is removed from there'
    Check ((Get-Content "$keeps\marker.txt") -eq 'kept') "leaving $keeps whole"
} catch {
    foreach ($log in @(Get-ChildItem "$keeps\sessiond.log", "$env:RUNNER_TEMP\*\casa*\sessiond.log" -ErrorAction SilentlyContinue)) {
        Write-Host "===== $log"
        Get-Content $log
    }
    throw
} finally {
    Get-Process kyra-desktop, kyra-sessiond -ErrorAction SilentlyContinue | Stop-Process -Force
}
