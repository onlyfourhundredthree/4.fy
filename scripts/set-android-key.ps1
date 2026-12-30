<#
.SYNOPSIS
Puts the key of the APK into the secrets of the repository that the release reads, and builds
the APK of the last release that could not again.

.DESCRIPTION
Asks for the password of -Keystore without showing it, and checks with the keytool of a JDK
that it opens the keystore and that the key in it is named fourify. Only then it sets the two
secrets of the android job of release.yml with the GitHub CLI: ANDROID_KEYSTORE, the keystore
in base64, and ANDROID_KEYSTORE_PASSWORD. Neither is shown, written to a file or put on a
command line: keytool reads the password from the environment, gh both from its input.

Then the failed jobs of the last Release run that failed go again, which adds the APK to its
release; not with -NoRerun.

When the GitHub CLI is not there it is installed with winget, after asking, and it signs in
once through the browser.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts\set-android-key.ps1 -Keystore C:\keys\fourify-release.jks
#>
param(
    [Parameter(Mandatory = $true)] [string] $Keystore,
    [string] $Repo = 'onlyfourhundredthree/4.fy',
    [switch] $NoRerun
)
$ErrorActionPreference = 'Stop'

function Stop-With([string] $Message) {
    Write-Host $Message -ForegroundColor Red
    exit 1
}

# The exit code of a program whose output goes nowhere. With 'Stop', Windows PowerShell would stop
# at what it writes to stderr.
function Get-ExitCode([string] $Exe, [string[]] $Arguments) {
    $ErrorActionPreference = 'Continue'
    & $Exe @Arguments *> $null
    $LASTEXITCODE
}

function Find-Keytool {
    $found = Get-Command keytool -ErrorAction SilentlyContinue
    if ($found) { return $found.Source }
    $places = @()
    if ($env:JAVA_HOME) { $places += Join-Path $env:JAVA_HOME 'bin\keytool.exe' }
    $jdks = Get-ChildItem "$env:ProgramFiles\Eclipse Adoptium", "$env:ProgramFiles\Java", "$env:ProgramFiles\Microsoft" -Directory -ErrorAction SilentlyContinue
    $places += $jdks | ForEach-Object { Join-Path $_.FullName 'bin\keytool.exe' }
    $places += "$env:ProgramFiles\Android\Android Studio\jbr\bin\keytool.exe"
    $places | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
}

function Find-Gh {
    $found = Get-Command gh -ErrorAction SilentlyContinue
    if ($found) { return $found.Source }
    "$env:ProgramFiles\GitHub CLI\gh.exe", "$env:LOCALAPPDATA\Programs\GitHub CLI\gh.exe" | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
}

# A secret of the repository, which gh reads from its input as it is: UTF-8, with no line end.
function Set-Secret([string] $Gh, [string] $Name, [string] $Value) {
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $Gh
    $start.Arguments = "secret set $Name --repo $Repo"
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    # Windows PowerShell begins the input with the BOM of the console's UTF-8, which would be in the
    # secret too: none while gh starts.
    $was = [Console]::InputEncoding
    try {
        [Console]::InputEncoding = New-Object System.Text.UTF8Encoding $false
        $p = [System.Diagnostics.Process]::Start($start)
    } finally {
        [Console]::InputEncoding = $was
    }
    $out = $p.StandardOutput.ReadToEndAsync()
    $err = $p.StandardError.ReadToEndAsync()
    $bytes = (New-Object System.Text.UTF8Encoding $false).GetBytes($Value)
    $p.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
    $p.StandardInput.Close()
    $p.WaitForExit()
    [void]$out.Result
    if ($p.ExitCode -ne 0) { Stop-With "$Name ayarlanamadı: $($err.Result.Trim())" }
}

if (-not (Test-Path -LiteralPath $Keystore -PathType Leaf)) { Stop-With "Anahtar dosyası bulunamadı: $Keystore" }
$Keystore = (Resolve-Path -LiteralPath $Keystore).Path

$keytool = Find-Keytool
if (-not $keytool) { Stop-With 'keytool bulunamadı. Bir JDK kurun (ör. Temurin 17) ve yeniden deneyin.' }

$gh = Find-Gh
if (-not $gh) {
    $answer = Read-Host 'GitHub CLI (gh) kurulu değil. winget ile kurulsun mu? (e/h)'
    if ($answer -notmatch '^[eEyY]') { Stop-With 'gh olmadan sırlar ayarlanamaz. Hiçbir şey değişmedi.' }
    winget install --id GitHub.cli --exact --source winget
    $gh = Find-Gh
    if (-not $gh) { Stop-With 'gh kurulamadı. Kurulunca bu betiği yeniden çalıştırın.' }
}
if ((Get-ExitCode $gh @('auth', 'status', '--hostname', 'github.com')) -ne 0) {
    Write-Host "GitHub'a bir kez giriş yapılacak: tarayıcı açılınca ekrandaki kodu girin."
    & $gh auth login --hostname github.com --git-protocol https --web
    if ($LASTEXITCODE -ne 0) { Stop-With "GitHub'a giriş yapılamadı. Hiçbir şey değişmedi." }
}

$secure = Read-Host 'Anahtarın şifresi' -AsSecureString
$bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure)
try { $password = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr) } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr) }
if (-not $password) { Stop-With 'Şifre boş. Hiçbir şey değişmedi.' }

# Whether it opens the keystore, and the key the release signs with: before anything changes.
$env:FOURIFY_KEY_PASSWORD = $password
$opens = Get-ExitCode $keytool @('-list', '-keystore', $Keystore, '-storepass:env', 'FOURIFY_KEY_PASSWORD')
$named = Get-ExitCode $keytool @('-list', '-keystore', $Keystore, '-storepass:env', 'FOURIFY_KEY_PASSWORD', '-alias', 'fourify')
Remove-Item Env:FOURIFY_KEY_PASSWORD
if ($opens -ne 0) { Stop-With 'Bu şifre anahtar dosyasını açmıyor (ya da dosya bir anahtar deposu değil). Hiçbir şey değişmedi.' }
if ($named -ne 0) { Stop-With 'Dosyada fourify adlı anahtar yok. Hiçbir şey değişmedi.' }
Write-Host 'Şifre doğru, fourify anahtarı yerinde.' -ForegroundColor Green

Set-Secret $gh 'ANDROID_KEYSTORE' ([Convert]::ToBase64String([IO.File]::ReadAllBytes($Keystore)))
Set-Secret $gh 'ANDROID_KEYSTORE_PASSWORD' $password
$password = $null
Write-Host "Sırlar ayarlandı: ANDROID_KEYSTORE ve ANDROID_KEYSTORE_PASSWORD ($Repo)." -ForegroundColor Green

if ($NoRerun) { exit 0 }
$list = (& $gh run list --repo $Repo --workflow release.yml --limit 10 --json 'databaseId,status,conclusion') -join "`n"
if ($LASTEXITCODE -ne 0 -or -not $list.Trim()) { Stop-With 'Release çalışmaları okunamadı; APK''yı Actions sekmesinden "Re-run failed jobs" ile yeniden başlatın.' }
$failed = @($list | ConvertFrom-Json) | ForEach-Object { $_ } | Where-Object { $_.status -eq 'completed' -and $_.conclusion -eq 'failure' } | Select-Object -First 1
if (-not $failed) {
    Write-Host 'Son Release çalışmalarında başarısız olan yok: yeniden başlatılacak bir şey yok.'
    exit 0
}
& $gh run rerun $failed.databaseId --failed --repo $Repo
if ($LASTEXITCODE -ne 0) { Stop-With 'Yeniden başlatılamadı; Actions sekmesinden "Re-run failed jobs" deneyin.' }
Write-Host "APK yeniden derleniyor: https://github.com/$Repo/actions/runs/$($failed.databaseId)" -ForegroundColor Green
