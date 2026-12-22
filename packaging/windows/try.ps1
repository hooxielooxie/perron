# Installs a built Perron on a clean Windows, uses it, brings it up to date and takes it off again.
# Stops at the first thing that is wrong. Pictures, answers and logs are left in the folder Out.
#
#   packaging/windows/try.ps1 -Version VERSION -Packages FOLDER [-Out FOLDER]
#
# Only for a machine that is thrown away afterwards: it ends with `uninstall --data`, which deletes
# the profiles and sign-ins of whoever runs it. It refuses to start where Perron is already in use.
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Packages,
    [string] $Out = 'tried'
)
$ErrorActionPreference = 'Stop'

$dir = Join-Path $env:USERPROFILE '.perron'
$exe = Join-Path $dir 'bin\perron.exe'
$journal = Join-Path $dir 'links.log'
$apps = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Perron'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$Packages = (Resolve-Path $Packages).Path
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$setup = Join-Path $Packages "Perron-Setup-$Version-x64.exe"
$portable = Join-Path $Packages "Perron-$Version-x64-portable.zip"
$work = Join-Path $env:TEMP "perron-try-$PID"
$script:asked = 0

function Write-Step([string] $Text) { Write-Host "-- $Text" }

function Assert-That([bool] $Is, [string] $Otherwise) { if (-not $Is) { throw $Otherwise } }

function Wait-Until([scriptblock] $Is, [int] $Seconds, [string] $Otherwise) {
    $end = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Is)) {
        if ((Get-Date) -gt $end) { throw $Otherwise }
        Start-Sleep -Milliseconds 200
    }
}

# Runs Perron to its end and returns what it said. PowerShell doesn't wait for a program that has no
# console. The answer goes to a file, as the Perron that an update starts would keep a pipe open.
function Get-Answer([string] $Program, [string] $Arguments) {
    $script:asked++
    $file = Join-Path $Out ('{0:d2} {1}.txt' -f $script:asked, ($Arguments -replace '[^\w]+', ' ').Trim())
    $run = Start-Process $Program $Arguments -PassThru -RedirectStandardOutput $file
    # Without this the exit code is lost when the process ends.
    $null = $run.Handle
    if (-not $run.WaitForExit(120000)) {
        $run.Kill()
        throw "perron $Arguments did not end in two minutes"
    }
    $said = [string] (Get-Content -Raw -Encoding UTF8 $file)
    Assert-That ($run.ExitCode -eq 0) "perron $Arguments ended with the code $($run.ExitCode) and said: $said"
    $said
}

function Save-Picture([string] $Name) {
    try {
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $picture = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
        $canvas = [System.Drawing.Graphics]::FromImage($picture)
        $canvas.CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
        $picture.Save((Join-Path $Out "$Name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    } catch {
        Write-Host "::warning::No picture of ${Name}: $_"
    }
}

# The installer's window. A machine without a graphics card draws it all the same: DirectX 12 comes
# with a device of Windows that does it in software.
function Test-InstallerWindow {
    $run = Start-Process $setup -PassThru
    $null = $run.Handle
    try {
        $end = (Get-Date).AddSeconds(30)
        do {
            Assert-That (-not $run.WaitForExit(500)) "the installer's window did not open; $(Get-LastWords)"
            $run.Refresh()
            Assert-That ((Get-Date) -lt $end) "the installer's window did not open in 30 seconds"
        } while ($run.MainWindowHandle -eq 0)
        # Long enough for the first frames to be drawn in software.
        $hasEnded = $run.WaitForExit(4000)
        Save-Picture 'installer'
        Assert-That (-not $hasEnded) "the installer's window closed by itself; $(Get-LastWords)"
    } finally {
        if (-not $run.HasExited) { $run.Kill(); $run.WaitForExit() }
    }
}

# What Perron wrote down last, which is why it has no window if it has none.
function Get-LastWords {
    $said = if (Test-Path $journal) { [string] (Get-Content -Tail 1 -Encoding UTF8 $journal) } else { 'nothing' }
    "its log says: $said"
}

function Get-Running { @(Get-Process -Name perron -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }) }

function Get-Default([string] $Key) { (Get-Item -LiteralPath $Key).GetValue('') }

function Get-Shortcuts { 'Programs', 'Desktop' | ForEach-Object { Join-Path ([Environment]::GetFolderPath($_)) 'Perron.lnk' } }

function Test-Installation {
    $about = (Get-Item $exe).VersionInfo
    Assert-That ($about.ProductVersion -eq $Version) "the installed program says it is $($about.ProductVersion)"
    Assert-That ((Get-FileHash $exe).Hash -eq (Get-FileHash $setup).Hash) 'the installed program is not the one from the package'
    foreach ($name in '.claude-plugin\plugin.json', 'hooks\hooks.json', 'hooks\register.tsx') {
        $there = Join-Path "$dir\mod" $name
        Assert-That (Test-Path $there) "the mod's file $name is missing"
        $ours = Get-FileHash (Join-Path "$root\mod" $name)
        Assert-That ((Get-FileHash $there).Hash -eq $ours.Hash) "the mod's file $name is another one"
    }
    $command = Get-Default 'HKCU:\Software\Classes\Perron.ClaudeLink\shell\open\command'
    Assert-That ($command -eq "`"$exe`" --link `"%1`"") "links would be opened with: $command"
    $scheme = (Get-ItemProperty 'HKCU:\Software\Perron\Capabilities\URLAssociations').claude
    Assert-That ($scheme -eq 'Perron.ClaudeLink') "claude:// is registered for: $scheme"
    $place = (Get-ItemProperty 'HKCU:\Software\RegisteredApplications').Perron
    Assert-That ($place -eq 'Software\Perron\Capabilities') "Windows would look for Perron's abilities in: $place"
    $app = Get-ItemProperty $apps
    Assert-That ($app.DisplayVersion -eq $Version) "the list of apps shows the version $($app.DisplayVersion)"
    Assert-That ($app.UninstallString -eq "`"$exe`" uninstall") "the list of apps would remove it with: $($app.UninstallString)"
    $shell = New-Object -ComObject WScript.Shell
    foreach ($file in Get-Shortcuts) {
        Assert-That (Test-Path $file) "there is no shortcut $file"
        $target = $shell.CreateShortcut($file).TargetPath
        Assert-That ($target -eq $exe) "$file leads to $target"
    }
}

function Test-Portable {
    $folder = Join-Path $work 'portable'
    Expand-Archive $portable $folder
    foreach ($name in 'perron.exe', 'LICENSE', 'README.md', 'THIRD-PARTY.txt') {
        Assert-That (Test-Path (Join-Path $folder $name)) "the portable archive has no $name"
    }
    $said = Get-Answer (Join-Path $folder 'perron.exe') 'language' | ConvertFrom-Json
    Assert-That ($said.language -in 'en', 'ru') 'the portable program does not say its language'
}

# Starts Perron in the tray and returns its process.
function Start-Perron {
    $run = Start-Process $exe '--tray' -PassThru
    $null = $run.Handle
    Assert-That (-not $run.WaitForExit(6000)) "perron --tray ended with the code $($run.ExitCode); $(Get-LastWords)"
    $run
}

function Test-Link {
    $null = Get-Answer $exe '--link claude://claude.ai/perron-try?word=made-up'
    Assert-That (Test-Path $journal) 'the link left no line in links.log'
    $lines = @(Get-Content -Encoding UTF8 $journal)
    Assert-That (@($lines -like '*claude://claude.ai/perron-try*').Count -eq 1) 'links.log has not one line about the link'
    Assert-That (@($lines -like '*made-up*').Count -eq 0) "links.log holds what follows the link's question mark"
}

function Test-NothingLeft {
    # The program goes a moment after the process that removes it.
    Wait-Until { -not (Test-Path $dir) } 45 "$dir is still there"
    $classes = 'HKCU:\Software\Classes'
    foreach ($key in "$classes\Perron.ClaudeLink", "$classes\AppUserModelId\Perron", 'HKCU:\Software\Perron', $apps) {
        Assert-That (-not (Test-Path $key)) "$key is left in the registry"
    }
    foreach ($key in 'HKCU:\Software\RegisteredApplications', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run') {
        $has = (Test-Path $key) -and (Get-Item $key).GetValueNames() -contains 'Perron'
        Assert-That (-not $has) "Perron is left in $key"
    }
    foreach ($file in Get-Shortcuts) { Assert-That (-not (Test-Path $file)) "$file is left" }
    Assert-That ((Get-Running).Count -eq 0) 'Perron still runs'
}

Assert-That (-not (Test-Path $dir)) "$dir exists: this is somebody's computer, not a clean machine"
Assert-That (Test-Path $setup) "there is no $setup"
Assert-That (Test-Path $portable) "there is no $portable"
New-Item -ItemType Directory -Force $work | Out-Null
# Without the folders of compilers and other tools a library that Perron lacks can't be found by chance.
$windows = $env:SystemRoot
$env:PATH = "$windows\System32;$windows;$windows\System32\Wbem;$windows\System32\WindowsPowerShell\v1.0"

try {
    Write-Step "The installer's window"
    Test-InstallerWindow

    Write-Step 'Installing'
    $said = Get-Answer $setup 'setup' | ConvertFrom-Json
    Assert-That ($said.ok -eq $true) 'setup does not say that it is done'
    Test-Installation

    Write-Step 'Asking for the profiles'
    $said = Get-Answer $exe 'profiles' | ConvertFrom-Json
    Assert-That ($said.profiles[0].id -eq 'main') 'a new Perron has one profile called main'
    Assert-That ($said.handlesLinks -is [bool]) 'the answer does not say whether links come through Perron'

    Write-Step 'The portable program'
    Test-Portable

    Write-Step 'Running in the tray'
    # A few bytes at the end change nothing for Windows, but tell this program from the one that replaces it.
    [System.IO.File]::AppendAllText($exe, 'older')
    $older = Start-Perron

    Write-Step 'Updating'
    $said = Get-Answer $setup 'setup --update' | ConvertFrom-Json
    Assert-That ($said.ok -eq $true -and $said.olderStillRuns -eq $false) 'the update did not close the running Perron'
    Test-Installation
    Assert-That $older.HasExited 'the older Perron still runs'
    Wait-Until { (Get-Running).Count -eq 1 } 20 'the updated Perron was not started'
    Start-Sleep -Seconds 6
    Save-Picture 'perron'
    Assert-That ((Get-Running).Count -eq 1) 'the updated Perron did not live for 6 seconds'
    $hasCrashed = (Test-Path $journal) -and (Select-String -Quiet -Path $journal -Pattern 'unexpectedly')
    Assert-That (-not $hasCrashed) "Perron had to start again; $(Get-LastWords)"

    Write-Step 'A link'
    Test-Link

    Write-Step 'Uninstalling'
    Copy-Item $journal (Join-Path $Out 'links.log')
    $said = Get-Answer $exe 'uninstall --quiet --data' | ConvertFrom-Json
    Assert-That ($said.ok -eq $true) 'uninstall does not say that it is done'
    Test-NothingLeft
    Write-Step "Perron $Version is fine"
} catch {
    Write-Host "::error::$_"
    Save-Picture 'failed'
    foreach ($name in 'links.log', 'config.json') {
        if (Test-Path (Join-Path $dir $name)) { Copy-Item (Join-Path $dir $name) $Out }
    }
    throw
}
# Not the code of some helper that was allowed to fail.
exit 0
