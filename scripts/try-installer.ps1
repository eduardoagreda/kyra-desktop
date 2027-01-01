# Tries the installer of Windows as a person would meet it, with no window: installs, installs again over a Kyra that
# runs, and removes it. Then what the installer does when something is in its way, and, through its windows, an
# upgrade. Only on a runner of CI, for it ends and removes the Kyra of the account that runs it.
#   pwsh scripts/try-installer.ps1 -Installer <Kyra_x.y.z_x64-setup.exe> -Higher <one of a higher version>
#     -Question <the built test windows_app.exe>
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Higher,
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
# Where the installer notes the folder it used, to go there again. Removing Kyra leaves it.
$remembered = 'HKCU:\Software\kyra\Kyra'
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

# The exit code of the installer, which ran with no window.
function Run-Installer([string]$arguments) {
    $run = Start-Process $Installer -ArgumentList $arguments -PassThru
    $null = $run.Handle
    Check ($run.WaitForExit(180000)) "the installer ends ($arguments)"
    return $run.ExitCode
}

function Remove-Installed([string]$folder) {
    $null = Start-Process "$folder\uninstall.exe" -ArgumentList '/S' -PassThru
    $removed = Wait-Until 120 { -not (Test-Path $folder) -and -not (Test-Path $entry) }
    if (-not $removed) {
        # What stayed, which the failure alone does not tell.
        Write-Host "entry: $(Test-Path $entry)"
        Get-ChildItem $folder -Force -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "left: $($_.Name)" }
        Get-Process Kyra*, uninstall, Un*, Au_, Bu_ -ErrorAction SilentlyContinue |
            ForEach-Object { Write-Host "process: $($_.Id) $($_.Name) '$($_.MainWindowTitle)' $($_.Path)" }
    }
    Check $removed "$folder is removed"
    Start-Sleep -Seconds 3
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
    Check (Test-Path $remembered) "the installer remembers where, in $remembered"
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

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class Ui {
    delegate bool Each(IntPtr window, IntPtr unused);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr unused);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr window, Each each, IntPtr unused);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageTimeoutW")]
    static extern IntPtr GetText(IntPtr window, uint message, IntPtr size, StringBuilder text, uint flags, uint ms, out IntPtr result);
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW")]
    static extern IntPtr SendTimeout(IntPtr window, uint message, IntPtr first, IntPtr second, uint flags, uint ms, out IntPtr result);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr first, IntPtr second);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr window, int id);

    public static IntPtr[] Top() {
        var found = new List<IntPtr>();
        EnumWindows((window, unused) => { found.Add(window); return true; }, IntPtr.Zero);
        return found.ToArray();
    }
    public static IntPtr[] Inside(IntPtr parent) {
        var found = new List<IntPtr>();
        EnumChildWindows(parent, (window, unused) => { found.Add(window); return true; }, IntPtr.Zero);
        return found.ToArray();
    }
    public static string Class(IntPtr window) {
        var name = new StringBuilder(256);
        GetClassName(window, name, name.Capacity);
        return name.ToString();
    }
    public static string Text(IntPtr window) {
        var text = new StringBuilder(2048);
        IntPtr result;
        GetText(window, 0x000D, (IntPtr)text.Capacity, text, 2, 2000, out result);
        return text.ToString();
    }
    public static long Send(IntPtr window, uint message, int first) {
        IntPtr result;
        SendTimeout(window, message, (IntPtr)first, IntPtr.Zero, 2, 2000, out result);
        return result.ToInt64();
    }
}
'@

# What is on the screen and of the uninstaller, for a failure to tell.
function Show-Screen {
    foreach ($window in [Ui]::Top() | Where-Object { [Ui]::IsWindowVisible($_) }) {
        Write-Host "window: $([Ui]::Class($window)) '$([Ui]::Text($window))'"
        [Ui]::Inside($window) | Select-Object -First 20 | ForEach-Object { Write-Host "  $([Ui]::Class($_)) '$([Ui]::Text($_))'" }
    }
    Get-Process | Where-Object { $_.Name -match 'Kyra|^(Un|uninstall)$' } |
        ForEach-Object { Write-Host "process: $($_.Id) $($_.Name) '$($_.MainWindowTitle)' $($_.Path)" }
}

# Presses "next" through the windows of $file until none is left, as a person does. On the page about the version that
# is there it notes what was chosen beforehand, and chooses to uninstall first when $uninstallFirst; so it does on
# the page over the same version, where the choice is "Uninstall Kyra". Answers what it met: how often it was said
# that Kyra was removed, what was said of a removal that left something, any other box, whether the uninstaller showed
# its window and the exit code. Each box is closed as by its cross, which is Cancel where there is one; the page that
# stays after that is cancelled too.
# An uninstaller whose own copy something else has open cannot start, says so in a box of NSIS and changes nothing; a
# person opens it again. So it does here, once, only for that box, and says it in $met.Again.
function Drive([string]$file, [bool]$uninstallFirst) {
    $met = @{ Removed = 0; Left = @(); Again = $false; Boxes = @(); Uninstaller = $false; Chosen = $null; Same = $false }
    $run = Start-Process $file -PassThru
    $null = $run.Handle
    $until = (Get-Date).AddMinutes(3)
    $quiet = $null
    $was = ''
    $seen = $false

    while ($true) {
        Start-Sleep -Milliseconds 1500
        $ours = @([Ui]::Top() | Where-Object {
            [Ui]::IsWindowVisible($_) -and [Ui]::Class($_) -eq '#32770' -and
            # The last is the box of an installer or uninstaller of NSIS that cannot start.
            [Ui]::Text($_) -match '^(Kyra (Setup|Uninstall)|Desinstalación de Kyra|Installer Language|NSIS Error)'
        })
        # What is on the screen, each time it changes: without it a failure says nothing.
        $now = "exited $($run.HasExited): " + (@($ours | ForEach-Object {
            $shown = @([Ui]::Inside($_) | Where-Object { [Ui]::IsWindowVisible($_) -and [Ui]::Class($_) -eq 'Button' })
            "$([Ui]::Text($_)) [$(@($shown | ForEach-Object { [Ui]::Text($_) }) -join ', ')]"
        }) -join '; ')
        if ($now -ne $was) { Write-Host "screen: $now"; $was = $now }
        if ((Get-Date) -gt $until) {
            Show-Screen
            Stop-Process -Id $run.Id -Force -ErrorAction SilentlyContinue
            throw "FAILED: the windows of $file end"
        }
        if ($ours.Count -eq 0) {
            # The installer hides while it waits for the uninstaller, which takes a moment to show. The uninstaller
            # works from a copy of itself, which goes on once the first one ended.
            if (-not $run.HasExited -or (Get-Process Un, uninstall -ErrorAction SilentlyContinue)) {
                $quiet = $null
                continue
            }
            if (-not $quiet) { $quiet = Get-Date }
            if ((Get-Date) -gt $quiet.AddSeconds(6)) {
                if (-not $seen) { Show-Screen }
                $met.Code = $run.ExitCode
                return $met
            }
            continue
        }
        $quiet = $null
        $seen = $true
        # The uninstaller of a Kyra that was installed with no window has no language noted and asks for one.
        $asks = @($ours | Where-Object { [Ui]::Text($_) -eq 'Installer Language' })
        if ($asks.Count -gt 0) {
            foreach ($ask in $asks) {
                $null = [Ui]::PostMessage($ask, 0x0111, [IntPtr]1, [Ui]::GetDlgItem($ask, 1))
            }
            $met.Uninstaller = $true
            continue
        }
        # A box has no page inside.
        $boxes = @($ours | Where-Object {
            @([Ui]::Inside($_) | Where-Object { [Ui]::Class($_) -eq '#32770' }).Count -eq 0
        })
        if ($boxes.Count -gt 0) {
            foreach ($box in $boxes) {
                $said = (@([Ui]::Inside($box) | ForEach-Object { [Ui]::Text($_) }) -join ' ')
                Write-Host "box: $said"
                if ([Ui]::Text($box) -eq 'NSIS Error' -and $said -match 'Error launching installer' -and
                    (Split-Path $file -Leaf) -eq 'uninstall.exe' -and -not $met.Again) {
                    $met.Again = $true
                    Write-Host 'again: the uninstaller could not open its own copy, so it is opened once more'
                    Show-Screen
                    $null = [Ui]::PostMessage($box, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
                    Check (Wait-Until 10 { -not (Get-Process Un, uninstall -ErrorAction SilentlyContinue) }) 'it ends'
                    $run = Start-Process $file -PassThru
                    $null = $run.Handle
                    $seen = $false
                    continue
                }
                if ($said -match 'Kyra (was removed, but|se quitó, pero)') {
                    $met.Left += $said
                } elseif ($said -match 'Kyra was removed') {
                    $met.Removed++
                } else {
                    $met.Boxes += "$([Ui]::Text($box)): $said"
                }
                $null = [Ui]::PostMessage($box, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
            }
            continue
        }
        foreach ($window in $ours) {
            if ([Ui]::Text($window) -match '^(Kyra Uninstall|Desinstalación de Kyra)') { $met.Uninstaller = $true }
            $buttons = @{}
            foreach ($child in [Ui]::Inside($window)) {
                if ([Ui]::IsWindowVisible($child) -and [Ui]::Class($child) -eq 'Button') {
                    $buttons[([Ui]::Text($child) -replace '&', '')] = $child
                }
            }
            if ($buttons.ContainsKey('Do not uninstall') -and $null -eq $met.Chosen) {
                $keep = [Ui]::Send($buttons['Do not uninstall'], 0x00F0, 0) -eq 1
                $met.Chosen = if ($keep) { 'keep' } else { 'uninstall' }
                if ($uninstallFirst) {
                    $first = $buttons['Uninstall before installing']
                    $null = [Ui]::Send($first, 0x00F5, 0)
                    Check ([Ui]::Send($first, 0x00F0, 0) -eq 1) 'to uninstall first is chosen'
                }
            }
            if ($buttons.ContainsKey('Add/Reinstall components') -and -not $met.Same) {
                $met.Same = $true
                if ($uninstallFirst) {
                    $remove = $buttons['Uninstall Kyra']
                    $null = [Ui]::Send($remove, 0x00F5, 0)
                    Check ([Ui]::Send($remove, 0x00F0, 0) -eq 1) 'to uninstall Kyra is chosen'
                }
            }
            if ($buttons.ContainsKey('Run Kyra')) { $null = [Ui]::Send($buttons['Run Kyra'], 0x00F1, 0) }
            $next = [Ui]::GetDlgItem($window, 1)
            $cancel = [Ui]::GetDlgItem($window, 2)
            if ([Ui]::IsWindowVisible($next) -and [Ui]::IsWindowEnabled($next)) {
                $null = [Ui]::PostMessage($window, 0x0111, [IntPtr]1, $next)
            } elseif ($met.Boxes.Count -gt 0 -and [Ui]::IsWindowVisible($cancel) -and [Ui]::IsWindowEnabled($cancel)) {
                $null = [Ui]::PostMessage($window, 0x0111, [IntPtr]2, $cancel)
            }
        }
    }
}

# Each on its own, so that one that fails does not hide what the others say.
$failed = @()
function Scenario([string]$name, [scriptblock]$try) {
    Write-Host "===== $name"
    try {
        & $try
    } catch {
        Write-Host "$_"
        $script:failed += "$name`: $_"
    } finally {
        # Also an installer or uninstaller a failure left waiting.
        Get-Process kyra-desktop, kyra-sessiond, uninstall, Un*, Kyra_* -ErrorAction SilentlyContinue |
            Stop-Process -Force
        Remove-Item $blocked -Recurse -Force -ErrorAction SilentlyContinue
        # Wherever it went, and so that the next one does not go there again. What fails here is said and passed
        # over: the scenarios after it are still tried.
        if (Test-Path $entry) {
            try {
                $folder = (Get-ItemProperty $entry).InstallLocation.Trim('"')
                Get-ChildItem $folder -Force -File | Where-Object Extension -eq '.exe' |
                    ForEach-Object { $_.Attributes = 'Normal' }
                $null = Start-Process "$folder\uninstall.exe" -ArgumentList '/S' -PassThru
                Check (Wait-Until 120 { -not (Test-Path $entry) }) "what was left in $folder is removed"
                Start-Sleep -Seconds 3
            } catch {
                Write-Host "left behind: $_"
            }
        }
        Remove-Item $remembered -Recurse -Force -ErrorAction SilentlyContinue
    }
}

# With this key, the helper the installer runs from its own folder cannot be started.
$blocked = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\kyra-installer.exe'

$version = [regex]::Match((Split-Path $Installer -Leaf), '^Kyra_(.+)_x64-setup\.exe$').Groups[1].Value
Check ($version -ne '') "the installer is named after its version: $Installer"
Check (-not (Test-Path $keeps) -and -not (Test-Path $program)) 'the runner starts with nothing of Kyra'
Check (@(Get-Process kyra-desktop, kyra-sessiond -ErrorAction SilentlyContinue).Count -eq 0) 'and with no Kyra running'
# makensis reads the texts of the installer as UTF-8 only with this mark.
$mark = [IO.File]::ReadAllBytes("$PSScriptRoot\..\apps\desktop\src-tauri\windows\hooks.nsh")[0..2] -join ' '
Check ($mark -eq '239 187 191') 'the hooks of the installer begin with the mark of UTF-8'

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

} catch {
    foreach ($log in @(Get-ChildItem "$keeps\sessiond.log", "$env:RUNNER_TEMP\*\casa*\sessiond.log" -ErrorAction SilentlyContinue)) {
        Write-Host "===== $log"
        Get-Content $log
    }
    throw
} finally {
    Get-Process kyra-desktop, kyra-sessiond -ErrorAction SilentlyContinue | Stop-Process -Force
}

# Given a folder of what Kyra keeps, or that folder written another way, the program goes to its own.
$short = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($keeps).ShortPath
$given = @{
    'the folder itself'     = $keeps
    'with a backslash'      = "$keeps\"
    'a folder inside it'    = "$keeps\inside"
    'through another folder' = "$env:LOCALAPPDATA\Programs\..\Kyra"
    'by its short name'     = $short
}
foreach ($way in @($given.Keys)) {
    Scenario "given $way" {
        if ($way -eq 'by its short name') { Check ($short -ne $keeps) "there is a short name: $short" }
        Set-Content "$keeps\marker.txt" 'kept'
        Install "/S /D=$($given[$way])"
        Check-Installed $program
        Check (@(Get-ChildItem $keeps -Recurse -Filter 'kyra-*.exe').Count -eq 0) "no program is inside $keeps"
        Remove-Installed $program
        Check ((Get-Content "$keeps\marker.txt") -eq 'kept') "leaving $keeps whole"
    }
}

Scenario 'a helper that cannot run' {
    $null = New-Item $blocked -Force
    Set-ItemProperty $blocked -Name Debugger -Value "$env:RUNNER_TEMP\there-is-no-such-program.exe"
    Check ((Run-Installer '/S') -eq 0) 'a first install goes on without it'
    Check-Installed $program
    # With Kyra's programs there and none running, the files themselves tell it.
    $programs = "$program\kyra-desktop.exe", "$program\kyra-sessiond.exe"
    $old = Get-Date '2000-01-01'
    foreach ($file in $programs) { (Get-Item $file).LastWriteTime = $old }
    Check ((Run-Installer '/S') -eq 0) 'and over a Kyra that does not run'
    foreach ($file in $programs) { Check ((Get-Item $file).LastWriteTime -ne $old) "$file is the new one" }
    $kyra = Start-Kyra $program ''
    $lane = Open-Lane $kyra $program
    foreach ($file in $programs) { (Get-Item $file).LastWriteTime = $old }
    $code = Run-Installer '/S'
    Check ($code -ne 0) "over a Kyra that runs it stops, not with $code"
    # With `_?=` the uninstaller works where it is, so its exit code is its own.
    $run = Start-Process "$program\uninstall.exe" -ArgumentList "/S _?=$program" -PassThru
    $null = $run.Handle
    Check ($run.WaitForExit(180000)) 'the uninstaller ends'
    Check ($run.ExitCode -ne 0) "and removing it stops too, not with $($run.ExitCode)"
    Check (-not $kyra.App.HasExited -and -not $kyra.Service.HasExited) 'Kyra still runs'
    Check ($null -ne (Get-Process -Id $lane.Shell -ErrorAction SilentlyContinue)) 'and so does its terminal'
    foreach ($file in $programs) { Check ((Get-Item $file).LastWriteTime -eq $old) "$file is the old one" }
    $kyra.App, $kyra.Service | Stop-Process -Force
    Check ($kyra.App.WaitForExit(10000) -and $kyra.Service.WaitForExit(10000)) 'Kyra is ended'
    # Removed through its windows: a person whose Kyra is closed is not told that it runs.
    $met = Drive "$program\uninstall.exe" $false
    Check ($met.Boxes.Count -eq 0) "no box but that Kyra was removed: $($met.Boxes)"
    Check ($met.Removed -eq 1) "which is said once, not $($met.Removed) times"
    Check (Wait-Until 60 { -not (Test-Path $program) -and -not (Test-Path $entry) }) 'and it is gone'
}

# Opens the copy the uninstaller makes of itself as soon as it is there, as an antivirus may, and keeps it open for a
# while, as what may delete it does: it lets others do anything, but NSIS opens it letting others only read it.
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32.SafeHandles;

public static class Held {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string file, uint access, uint share, IntPtr security, uint how, uint flags, IntPtr template);

    public static Thread Copy(string temp, int ms) {
        var thread = new Thread(() => {
            var until = DateTime.UtcNow.AddSeconds(30);
            while (DateTime.UtcNow < until) {
                foreach (var folder in Directory.GetDirectories(temp, "~nsu*.tmp")) {
                    using (var held = CreateFileW(Path.Combine(folder, "Un.exe"), 0x00010000, 7, IntPtr.Zero, 3, 0, IntPtr.Zero)) {
                        if (held.IsInvalid) continue;
                        Console.WriteLine("held: " + folder + "\\Un.exe");
                        Thread.Sleep(ms);
                        return;
                    }
                }
            }
        });
        thread.IsBackground = true;
        thread.Start();
        return thread;
    }
}
'@

Scenario 'the copy the uninstaller makes of itself held by something else' {
    Install '/S'
    Remove-Item "$env:TEMP\~nsu*.tmp" -Recurse -Force -ErrorAction SilentlyContinue
    # NSIS tries to open it for 1.5 s.
    $null = [Held]::Copy($env:TEMP, 5000)
    $met = Drive "$program\uninstall.exe" $false
    Check $met.Again 'the uninstaller said it could not start'
    Check ($met.Boxes.Count -eq 0) "and nothing else: $($met.Boxes)"
    Check ($met.Removed -eq 1) "opened again it removes Kyra and says so once, not $($met.Removed) times"
    Check (Wait-Until 60 { -not (Test-Path $program) -and -not (Test-Path $entry) }) 'and it is gone'
}

# Something else may have a file of Kyra's or its folder open as it is removed, as Explorer was seen to have the app's:
# a file held so can be read and written, and not deleted. Not the app's own here, since Tauri's uninstaller ends
# whatever it finds using it, which would be this script.
foreach ($what in 'kyra-sessiond.exe', 'uninstall.exe', 'the folder') {
    Scenario "$what held for a moment as Kyra is removed" {
        Install '/S'
        if ($what -eq 'the folder') {
            $holder = Start-Process cmd.exe -ArgumentList '/c ping -n 60 127.0.0.1' -WorkingDirectory $program -PassThru
            Start-Sleep -Seconds 1
        } else {
            $holder = [IO.File]::Open("$program\$what", 'Open', 'Read', 'ReadWrite')
        }
        try {
            $null = Start-Process "$program\uninstall.exe" -ArgumentList '/S' -PassThru
            # Tauri's uninstaller takes the entry out after it tried, once, to delete each file and the folder.
            Check (Wait-Until 60 { -not (Test-Path $entry) }) 'the uninstaller went past the files'
            Start-Sleep -Seconds 2
            Check (Test-Path $program) 'the folder is still there'
        } finally {
            if ($what -eq 'the folder') { taskkill /T /F /PID $holder.Id | Out-Null } else { $holder.Dispose() }
        }
        Check (Wait-Until 20 { -not (Test-Path $program) }) 'and it goes once it is let go'
    }
}

# Held for longer than the removal tries, in each language: the one noted here is the one the uninstaller speaks.
foreach ($language in '1033', '1034') {
    Scenario "a file held for longer than Kyra's removal tries, in $language" {
        Install '/S'
        Set-ItemProperty $remembered -Name 'Installer Language' -Value $language
        $file = "$program\kyra-sessiond.exe"
        $holder = [IO.File]::Open($file, 'Open', 'Read', 'ReadWrite')
        try {
            $met = Drive "$program\uninstall.exe" $false
            $says = if ($language -eq '1034') { 'Kyra se quitó, pero' } else { 'Kyra was removed, but' }
            Check ($met.Left.Count -eq 1 -and $met.Left[0] -match $says) "it says once that something stayed: $($met.Left)"
            Check ($met.Left[0].Contains($file)) 'and which file'
            Check (-not $met.Left[0].Contains("$program\kyra-desktop.exe")) 'and not one that went'
            Check ($met.Removed -eq 0 -and $met.Boxes.Count -eq 0) "and nothing else: $($met.Boxes)"
            Check (-not (Test-Path $entry)) 'Kyra is out of the list of programs'
            $left = @(Get-ChildItem $program -Force | ForEach-Object Name)
            Check ($left.Count -eq 1 -and $left[0] -eq 'kyra-sessiond.exe') "and only that file is there: $left"
        } finally {
            $holder.Dispose()
            Remove-Item $program -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

# As a script does that waits only for the entry to go before it installs again.
foreach ($what in 'uninstall.exe', 'the folder') {
    Scenario "Kyra installed again while its removal still tries, with $what held" {
        Install '/S'
        if ($what -eq 'the folder') {
            $holder = Start-Process cmd.exe -ArgumentList '/c ping -n 60 127.0.0.1' -WorkingDirectory $program -PassThru
            Start-Sleep -Seconds 1
        } else {
            $holder = [IO.File]::Open("$program\$what", 'Open', 'Read', 'ReadWrite')
        }
        try {
            $null = Start-Process "$program\uninstall.exe" -ArgumentList '/S' -PassThru
            Check (Wait-Until 60 { -not (Test-Path $entry) }) 'the entry is gone'
            Check ($null -ne (Get-Process Un -ErrorAction SilentlyContinue)) 'and the removal still tries'
            Install '/S'
        } finally {
            if ($what -eq 'the folder') { taskkill /T /F /PID $holder.Id | Out-Null } else { $holder.Dispose() }
        }
        Check (Wait-Until 30 { -not (Get-Process Un -ErrorAction SilentlyContinue) }) 'the removal ends'
        Check-Installed $program
    }
}

Scenario 'a file of the person in the folder of the program' {
    Install '/S'
    Set-Content "$program\mine.txt" 'mine'
    $null = Start-Process "$program\uninstall.exe" -ArgumentList '/S' -PassThru
    Check (Wait-Until 60 { -not (Test-Path $entry) }) 'Kyra is removed'
    # It waits only for what is Kyra's: for this one it would be 10 s.
    Check (Wait-Until 5 { -not (Get-Process Un*, uninstall -ErrorAction SilentlyContinue) }) 'and the uninstaller ends'
    $left = @(Get-ChildItem $program -Force | ForEach-Object Name)
    Check ($left.Count -eq 1 -and $left[0] -eq 'mine.txt') "with that file left alone: $left"
    Remove-Item $program -Recurse -Force
}

Scenario 'cancelling over a Kyra that runs' {
    Install '/S'
    $kyra = Start-Kyra $program ''
    $lane = Open-Lane $kyra $program
    $programs = "$program\kyra-desktop.exe", "$program\kyra-sessiond.exe"
    $old = Get-Date '2000-01-01'
    foreach ($file in $programs) { (Get-Item $file).LastWriteTime = $old }
    $met = Drive $Higher $false
    Check ($met.Boxes.Count -eq 1 -and $met.Boxes[0] -match 'Kyra is running') "it asks once: $($met.Boxes)"
    Check ($met.Code -eq 1) "the installer ends with 1, not $($met.Code)"
    Check (-not $kyra.App.HasExited -and -not $kyra.Service.HasExited) 'Kyra still runs'
    Check ($null -ne (Get-Process -Id $lane.Shell -ErrorAction SilentlyContinue)) 'and so does its terminal'
    foreach ($file in $programs) { Check ((Get-Item $file).LastWriteTime -eq $old) "$file is the old one" }
}

Scenario 'a program that cannot be written over' {
    Install '/S'
    $programs = "$program\kyra-desktop.exe", "$program\kyra-sessiond.exe"
    $old = Get-Date '2000-01-01'
    foreach ($file in $programs) { (Get-Item $file).LastWriteTime = $old }
    $held = [IO.File]::Open("$program\kyra-sessiond.exe", 'Open', 'Read', 'Read')
    try {
        $code = Run-Installer '/S'
    } finally {
        $held.Close()
    }
    Check ($code -ne 0) "the install fails, not with $code"
    foreach ($file in $programs) { Check ((Get-Item $file).LastWriteTime -eq $old) "$file is the old one" }
    # One that opens to be written and still cannot be written over: a file that something has mapped in memory is not
    # made empty. The service's, since Tauri's installer ends whatever it finds using the app's. The check above lets it
    # by, so what stops is NSIS itself, which ends a script it gives up on with 2; the hooks' own refusals say 1.
    $stream = [IO.File]::Open("$program\kyra-sessiond.exe", 'Open', 'Read', 'ReadWrite')
    $map = [IO.MemoryMappedFiles.MemoryMappedFile]::CreateFromFile($stream, [NullString]::Value, 0, 'Read', 'None', $false)
    $view = $map.CreateViewAccessor(0, 0, 'Read')
    try {
        $code = Run-Installer '/S'
    } finally {
        $view.Dispose()
        $map.Dispose()
        $stream.Dispose()
    }
    Check ($code -eq 2) "a file that cannot be written over fails the install: 2, not $code"
}

Scenario 'programs marked read only' {
    Install '/S'
    $programs = "$program\kyra-desktop.exe", "$program\kyra-sessiond.exe"
    $old = Get-Date '2000-01-01'
    foreach ($file in $programs) {
        (Get-Item $file).LastWriteTime = $old
        (Get-Item $file).IsReadOnly = $true
        Check ((Get-Item $file).IsReadOnly) "$file is marked read only"
    }
    Install '/S'
    foreach ($file in $programs) { Check ((Get-Item $file).LastWriteTime -ne $old) "$file is the new one" }
}

Scenario 'an uninstaller marked read only' {
    Install '/S'
    $file = "$program\uninstall.exe"
    $old = Get-Date '2000-01-01'
    (Get-Item $file).LastWriteTime = $old
    (Get-Item $file).IsReadOnly = $true
    Install '/S'
    Check ((Get-Item $file).LastWriteTime -ne $old) "$file is the new one"
}

# Not with /D: NSIS passes over one of a folder it cannot reach. The folder it remembers reaches the installer's own code.
Scenario 'a network folder that does not answer' {
    $folder = '\\kyra-no-such-server.invalid\share\Kyra'
    $null = New-Item $remembered, $entry -Force
    Set-Item $remembered $folder
    Set-ItemProperty $entry UninstallString "`"$folder\uninstall.exe`""
    try {
        $code = Run-Installer '/S'
        Check ($code -ne 0) "the install fails, not with $code"
        # With one backslash less it would be a folder of the disk the installer runs on.
        foreach ($drive in (Get-PSDrive -PSProvider FileSystem).Root) {
            Check (-not (Test-Path "${drive}kyra-no-such-server.invalid")) "and nothing was made in $drive"
        }
    } finally {
        # Written here, so there is nothing to uninstall.
        Remove-Item $entry -Recurse -Force
    }
}

$next = [regex]::Match((Split-Path $Higher -Leaf), '^Kyra_(.+)_x64-setup\.exe$').Groups[1].Value

Scenario 'an upgrade that uninstalls first, then a removal' {
    Check ($next -ne '' -and $next -ne $version) "there is a higher installer: $next"
    Install '/S'
    Set-Content "$keeps\marker.txt" 'kept'
    $met = Drive $Higher $true
    Check ($met.Uninstaller) 'the uninstaller of the one there showed its window'
    Check ($met.Removed -eq 0) 'and did not say that Kyra was removed'
    Check ($met.Chosen -eq 'keep') "not to uninstall is chosen beforehand, not '$($met.Chosen)'"
    Check ($met.Boxes.Count -eq 0) "no other box: $($met.Boxes)"
    Check ((Get-ItemProperty $entry).DisplayVersion -eq $next) "the higher version is installed"
    Check (Test-Path "$program\kyra-desktop.exe") 'with its program'

    # As the list of programs of Windows removes it.
    $met = Drive "$program\uninstall.exe" $false
    Check ($met.Uninstaller) 'the uninstaller showed its window'
    Check ($met.Removed -eq 1) "removing it says so once, not $($met.Removed) times"
    Check ($met.Boxes.Count -eq 0) "no other box: $($met.Boxes)"
    Check (Wait-Until 60 { -not (Test-Path $program) -and -not (Test-Path $entry) }) 'and it is gone'
    Check ((Get-Content "$keeps\marker.txt") -eq 'kept') "what Kyra kept is in $keeps"
}

Scenario 'an upgrade of a folder written oddly' {
    $folder = "$env:RUNNER_TEMP\odd\Kyra here"
    # With `.`, `..`, a doubled backslash and a forward one.
    Install "/S /D=$env:RUNNER_TEMP\odd\.\gone\..\\/Kyra here"
    # It says the folder written one way.
    Check-Installed $folder
    $met = Drive $Higher $true
    Check ($met.Uninstaller) 'the uninstaller of the one there showed its window'
    Check ($met.Removed -eq 0) 'and did not say that Kyra was removed'
    Check ((Get-ItemProperty $entry).DisplayVersion -eq $next) "the higher version is installed"
    Check (Test-Path "$folder\kyra-desktop.exe") "in $folder"
}

Scenario 'uninstalling from the page over the same version' {
    Install '/S'
    $met = Drive $Installer $true
    Check ($met.Same) 'the page over the same version was met'
    Check ($met.Uninstaller) 'the uninstaller showed its window'
    Check ($met.Removed -eq 1) "which the person chose, so it says so once, not $($met.Removed) times"
    Check ($met.Boxes.Count -eq 0) "no other box: $($met.Boxes)"
    # Tauri's installer then goes on to install it.
    Check-Installed $program
}

Scenario 'an upgrade as chosen beforehand' {
    Install '/S'
    $link = $shortcuts[1]
    $made = Get-Date '2000-01-01'
    (Get-Item $link).CreationTime = $made
    $met = Drive $Higher $false
    Check ($met.Chosen -eq 'keep') "not to uninstall is chosen beforehand, not '$($met.Chosen)'"
    Check (-not $met.Uninstaller) 'no uninstaller ran'
    Check ($met.Removed -eq 0 -and $met.Boxes.Count -eq 0) "no box: $($met.Boxes)"
    Check ((Get-ItemProperty $entry).DisplayVersion -eq $next) "the higher version is installed"
    Check ((Get-Item $link).CreationTime -eq $made) "$link is the one that was there"
}

if ($failed.Count -gt 0) {
    $failed | ForEach-Object { Write-Host "::error::$_" }
    throw "$($failed.Count) scenarios failed"
}
