# Run from a native Windows PowerShell session under the regular user account.
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') {
    throw 'Windows workspace qualification requires native Windows PowerShell.'
}

$cargo = (Get-Command cargo.exe -CommandType Application).Source
$rustc = (Get-Command rustc.exe -CommandType Application).Source
$hostInfo = & $rustc -vV
if ($LASTEXITCODE -ne 0 -or -not ($hostInfo -match '^host: .+-pc-windows-msvc$')) {
    throw 'Install or select the Windows MSVC Rust toolchain.'
}
$hostInfo | Write-Host
[System.Environment]::OSVersion.VersionString | Write-Host

function Invoke-QualificationCargo {
    param([string[]] $CargoArguments)
    # Windows PowerShell can wrap native stderr in ErrorRecord objects.
    $ErrorActionPreference = 'Continue'
    $lines = @(& $cargo @CargoArguments 2>&1 | ForEach-Object { $_.ToString() })
    $exitCode = $LASTEXITCODE
    $lines | Write-Host
    [pscustomobject] @{ ExitCode = $exitCode; Lines = $lines }
}

$root = Resolve-Path (Join-Path $PSScriptRoot '../../../../..')
$originalFlags = $env:RUSTFLAGS
$results = @()
Push-Location $root
try {
    $env:RUSTFLAGS = '-Dwarnings'
    $build = @('test', '--locked', '--no-default-features', '--lib')
    $prefix = 'agent::workspace::windows_qualify::windows_workspace_'
    $list = Invoke-QualificationCargo ($build + @($prefix, '--', '--list'))
    if ($list.ExitCode -ne 0) {
        throw "The Windows qualification test target failed to build (Cargo exit $($list.ExitCode))."
    }

    $route = 'default_route_stays_mediated'
    $cases = @(
        @{ Name = $route; Label = 'Ordinary route' }
        @{ Name = $route; Label = 'Candidate route'; Candidate = $true }
        @{ Name = 'launch_and_access_policy'; Label = 'Shared access' }
        @{ Name = 'scope_rejects_links_and_streams'; Label = 'Projection scope' }
        @{ Name = 'scope_second_volume'; Label = 'Second volume'; Volume = $true }
        @{ Name = 'cancellation_drains_the_job'; Label = 'Shared Job drain' }
        @{ Name = 'codex_launch'; Label = 'Codex version and projection' }
        @{ Name = 'codex_app_server_initializes'; Label = 'Codex sign-in preflight' }
        @{ Name = 'codex_offline_ask_edit'; Label = 'Codex offline Ask/Edit' }
        @{ Name = 'codex_cancellation'; Label = 'Codex cancellation' }
        @{ Name = 'cursor_startup'; Label = 'Cursor offline startup' }
    )
    foreach ($case in $cases) {
        $name = $prefix + $case.Name
        $exitCode = $null
        if ($list.Lines -notcontains "${name}: test") {
            $status = 'Test missing'
        } elseif ($case.Volume -and !$env:OFFISH_WINDOWS_SECOND_VOLUME) {
            $status = 'Pending: no second volume supplied'
        } else {
            $cargoArguments = $build
            if ($case.Candidate) {
                $cargoArguments += @('--features', 'windows-native-workspace-candidate')
            }
            $cargoArguments += @($name, '--', '--exact', '--nocapture', '--test-threads=1')
            if ($case.Name -ne $route) {
                $cargoArguments += '--ignored'
            }
            Write-Host "`n[$($case.Label)]"
            $result = Invoke-QualificationCargo $cargoArguments
            $exitCode = $result.ExitCode
            $status = if ($exitCode -eq 0 -and $result.Lines -contains 'running 1 test') {
                'Passed'
            } else {
                'Failed'
            }
        }
        $results += [pscustomobject] @{ Check = $case.Label; Result = $status; CargoExit = $exitCode }
    }
} finally {
    $env:RUSTFLAGS = $originalFlags
    Pop-Location
}
$results | Format-Table -AutoSize
if ($results | Where-Object { $_.Result -in @('Failed', 'Test missing') }) {
    exit 1
}
