#requires -Version 7.0
<#
  Offline Windows x64 packaging. See signed-updates.md for examples.
  The self-test has no parameter for a release key or an installed executable.
#>
[CmdletBinding(DefaultParameterSetName = 'Patch')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Init')][switch] $InitKey,
    [Parameter(Mandatory, ParameterSetName = 'First')][switch] $First,
    [Parameter(Mandatory, ParameterSetName = 'Patch')][string] $Previous,
    [Parameter(Mandatory, ParameterSetName = 'Init')]
    [Parameter(Mandatory, ParameterSetName = 'First')]
    [Parameter(Mandatory, ParameterSetName = 'Patch')][string] $KeyPath,
    [Parameter(Mandatory, ParameterSetName = 'First')]
    [Parameter(Mandatory, ParameterSetName = 'Patch')]
    [ValidatePattern('^[1-9][0-9]{0,19}$')][string] $BuildNumber,
    [Parameter(Mandatory, ParameterSetName = 'Test')][switch] $SelfTest,
    [Parameter(Mandatory, ParameterSetName = 'First')]
    [Parameter(Mandatory, ParameterSetName = 'Patch')]
    [Parameter(Mandatory, ParameterSetName = 'Test')][string] $Destination,
    [string] $TargetDir
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Windows x64 is required.'
}
$mode = $PSCmdlet.ParameterSetName
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$owner = [Security.Principal.WindowsIdentity]::GetCurrent().User

function Get-FastClipperAbsolutePath([string] $Path) {
    if (-not [IO.Path]::IsPathFullyQualified($Path)) { throw 'Use an absolute path.' }
    return [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($Path))
}

function Assert-FastClipperPrivate([string] $Path) {
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link in the key path.' }
    $acl = Get-Acl -LiteralPath $Path
    $sid = [Security.Principal.SecurityIdentifier]
    if ($acl.GetOwner($sid) -ne $owner) { throw 'The signing key must belong to this user.' }
    $rules = $acl.GetAccessRules($true, $true, $sid)
    $ownerAllowed = $false
    foreach ($rule in $rules) {
        if ($rule.AccessControlType -ne 'Allow') { continue }
        if ($rule.IdentityReference -ne $owner) {
            throw 'The key directory and signing key must be private to the current user.'
        }
        $ownerAllowed = $true
    }
    if (-not $ownerAllowed) { throw 'Missing owner permissions.' }
}

function New-FastClipperPrivateDirectory([string] $Path) {
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetAccessRuleProtection($true, $false)
    $acl.SetOwner($owner)
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        $owner, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))
    [IO.FileSystemAclExtensions]::Create([IO.DirectoryInfo]::new($Path), $acl)
    Assert-FastClipperPrivate $Path
}

function Build-FastClipperBinary([string] $Bin) {
    $flags = @('build', '--locked', '--offline', '--target-dir', $TargetDir,
        '--message-format=json-render-diagnostics', '--bin', $Bin)
    if ($mode -ne 'Test') { $flags += '--release' }
    if ($Bin -eq 'fc-release') { $flags += @('--features', 'release-tool') }
    # Use this invocation's executable, including any Cargo target override.
    $outputs = @(& cargo @flags | ForEach-Object {
        $message = ConvertFrom-Json -InputObject $_ -AsHashtable
        if ($message.reason -eq 'compiler-artifact' -and
            $message.target.name -eq $Bin -and $message.executable) {
            $message.executable
        }
    })
    if ($LASTEXITCODE -ne 0 -or $outputs.Count -ne 1) { throw "Cargo did not produce $Bin." }
    return $outputs[0]
}

function Invoke-FastClipperRelease([string[]] $Arguments) {
    & $tool @Arguments
    if ($LASTEXITCODE -ne 0) { throw "fc-release $($Arguments[0]) failed." }
}

function New-FastClipperPackage([string] $Folder, [string] $Number, [string] $Prior) {
    if (Test-Path -LiteralPath $Folder) { throw 'The output directory must be new.' }
    $previousExe = $null
    if ($Prior) {
        $previousExe = Join-Path $Prior 'FastClipper.exe'
        Invoke-FastClipperRelease @('verify', $pub, $previousExe)
        $old = Get-Content -LiteralPath (Join-Path $Prior 'FastClipper-update-v1.json') -Raw | ConvertFrom-Json
        if ([uint64]$Number -le [uint64]$old.release.build) { throw 'Increase the build number.' }
    }
    $env:FASTCLIPPER_BUILD_NUMBER = $Number
    $binary = Build-FastClipperBinary 'fastclipper'
    $partial = Join-Path ([IO.Path]::GetDirectoryName($Folder)) ('.fc-partial-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $partial | Out-Null
    $exe = Join-Path $partial 'FastClipper.exe'
    [IO.File]::Copy($binary, $exe, $false)
    if ($previousExe) {
        Invoke-FastClipperRelease @('patch', $KeyPath, $Number, $exe, $previousExe)
    } else {
        Invoke-FastClipperRelease @('sign', $KeyPath, $Number, $exe)
    }
    Invoke-FastClipperRelease @('verify', $pub, $exe)
    if ([IO.Directory]::GetFileSystemEntries($partial).Length -ne 2) { throw 'Unexpected release contents.' }
    [IO.Directory]::Move($partial, $Folder)
    Write-Host "Verified package $Folder"
}

if ($mode -ne 'Init') { $Destination = Get-FastClipperAbsolutePath $Destination }
if ($mode -eq 'Test') {
    if (-not $SelfTest) { throw 'Use -SelfTest to create disposable builds.' }
    if (-not $TargetDir) { $TargetDir = Join-Path $Destination 'target' }
    $run = Join-Path $Destination ('test-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $run | Out-Null
    New-FastClipperPrivateDirectory (Join-Path $run 'private')
} else {
    if ($mode -eq 'First' -and -not $First) { throw 'Use -First only for the initial build.' }
    if ($mode -eq 'Patch') { $Previous = Get-FastClipperAbsolutePath $Previous }
    if (-not $TargetDir) {
        $TargetDir = if ($env:CARGO_TARGET_DIR) {
            [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR, $root)
        } else { Join-Path $root 'target' }
    }
    $KeyPath = Get-FastClipperAbsolutePath $KeyPath
    if ([IO.Path]::GetExtension($KeyPath) -cne '.pk8') { throw 'Expected a .pk8 file.' }
    $keyFolder = [IO.Path]::GetDirectoryName($KeyPath)
    if ($mode -eq 'Init') {
        if (-not $InitKey) { throw 'Use -InitKey to create a new signing key.' }
        if (-not (Test-Path -LiteralPath $keyFolder)) { New-FastClipperPrivateDirectory $keyFolder }
    } else {
        if ([uint64]$BuildNumber -lt 1) { throw 'Invalid build number.' }
        Assert-FastClipperPrivate $KeyPath
    }
    Assert-FastClipperPrivate $keyFolder
}
$TargetDir = Get-FastClipperAbsolutePath $TargetDir
$disposable = $null
$saved = @{}
$names = @('FASTCLIPPER_BUILD_NUMBER', 'FASTCLIPPER_UPDATE_PUBLIC_KEY')
if ($mode -eq 'Test') {
    $names += @('TMP', 'TEMP', 'CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_TEST_DEBUG',
        'FC_PATCH_TEST_ROOT', 'FC_TEST', 'FC_TEST_START', 'FC_PROFILE_DIR')
    $names += @(Get-ChildItem Env: | Where-Object Name -Like 'FC_*' | Select-Object -ExpandProperty Name)
}
Push-Location -LiteralPath $root
try {
    foreach ($name in ($names | Sort-Object -Unique)) {
        $saved[$name] = [Environment]::GetEnvironmentVariable($name)
        Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
    }
    if ($mode -eq 'Test') {
        $env:TEMP = $env:TMP = Join-Path $run 'private'
        $env:CARGO_PROFILE_DEV_DEBUG = $env:CARGO_PROFILE_TEST_DEBUG = '0'
        $env:FC_PATCH_TEST_ROOT = $run
        $env:FC_TEST = Join-Path $run 'exercise\ui'
        $env:FC_TEST_START = '1'
        $env:FC_PROFILE_DIR = Join-Path $run 'exercise\profile'
    }
    $tool = Build-FastClipperBinary 'fc-release'
    if ($mode -eq 'Test') {
        $KeyPath = Join-Path $env:TEMP 'ephemeral.pk8'
        $disposable = $KeyPath
    }
    if ($mode -in 'Init', 'Test') {
        Invoke-FastClipperRelease @('init', $KeyPath)
        Assert-FastClipperPrivate $KeyPath
        if ($mode -eq 'Init') { return }
    }
    $pub = [IO.Path]::ChangeExtension($KeyPath, 'pub')
    $info = Get-Item -LiteralPath $pub
    if ($info.Length -gt 128 -or ($info.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Invalid public key file.'
    }
    $public = [IO.File]::ReadAllText($pub).Trim()
    if ($public -cnotmatch '^[A-Za-z0-9+/]{43}=$') { throw 'Invalid public key.' }
    $env:FASTCLIPPER_UPDATE_PUBLIC_KEY = $public
    if ($mode -eq 'Test') {
        $base = Join-Path $run 'first'
        New-FastClipperPackage $base '1' ''
        New-FastClipperPackage (Join-Path $run 'second') '2' $base
        [IO.File]::Delete($disposable)
        $disposable = $null
        $env:FASTCLIPPER_BUILD_NUMBER = '1'
        $test = @('test', '--locked', '--offline', '--target-dir', $TargetDir)
        & cargo @test --bin fc-release --features release-tool
        if ($LASTEXITCODE -ne 0) { throw 'Release tool tests failed.' }
        & cargo @test --bin fastclipper 'update::' -- --test-threads=1
        if ($LASTEXITCODE -ne 0) { throw 'Updater tests failed.' }
        & cargo @test --bin fastclipper 'update::signed::local_patch_test::replace_two_local_builds' -- --ignored --exact --nocapture
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath (Join-Path $run 'exercise\ui\log.txt'))) {
            throw 'Local installation test did not complete.'
        }
        Write-Host "Local test passed. Disposable builds only. $run"
    } else {
        New-FastClipperPackage $Destination $BuildNumber $Previous
    }
} finally {
    try {
        if ($disposable) { [IO.File]::Delete($disposable) }
    } finally {
        foreach ($name in $saved.Keys) {
            if ($null -eq $saved[$name]) {
                Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
            } else {
                [Environment]::SetEnvironmentVariable($name, $saved[$name])
            }
        }
        Pop-Location
    }
}
