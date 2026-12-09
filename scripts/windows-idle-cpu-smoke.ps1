param(
  [Parameter(Mandatory = $true)]
  [string]$IDriveExe,
  [string]$AppExe = '',
  [int]$SeedFiles = 48,
  [int]$WarmupSecs = 30,
  [int]$DurationSecs = 60,
  [int]$IntervalSecs = 5
)

$ErrorActionPreference = 'Stop'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$gateScript = Join-Path $scriptDir 'idle-cpu-gate-windows.ps1'
if (-not (Test-Path -LiteralPath $IDriveExe)) {
  throw "idrive executable not found: $IDriveExe"
}

$baseDir = Join-Path ([IO.Path]::GetTempPath()) ("iris-drive-win-idle-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
$configDir = Join-Path $baseDir 'Config'
$cloudRoot = Join-Path $baseDir 'CloudRoot'
$stdoutLog = Join-Path $baseDir 'daemon.stdout.log'
$stderrLog = Join-Path $baseDir 'daemon.stderr.log'
New-Item -ItemType Directory -Force -Path $configDir, $cloudRoot | Out-Null

$daemonProc = $null
$appProc = $null
try {
  & $IDriveExe --config-dir $configDir init --force --label 'Windows idle CPU gate' | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "idrive init failed with exit code $LASTEXITCODE" }

  # Populate a deterministic nested file tree directly inside the isolated Cloud
  # Files root so the real Windows Cloud Files watcher imports and tracks it.
  for ($idx = 0; $idx -lt $SeedFiles; $idx++) {
    $folder = Join-Path $cloudRoot ('folder-{0:D2}' -f [int][Math]::Floor($idx / 8))
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    $file = Join-Path $folder ('file-{0:D3}.txt' -f $idx)
    $payload = (("iris-drive-windows-idle-seed-$idx`n") * 160).Substring(0, 4096)
    [IO.File]::WriteAllText($file, $payload)
  }

  $prevCloudRoot = $env:IRIS_DRIVE_WINDOWS_CLOUD_ROOT
  $prevConfigDir = $env:IRIS_DRIVE_CONFIG_DIR
  $env:IRIS_DRIVE_WINDOWS_CLOUD_ROOT = $cloudRoot
  $env:IRIS_DRIVE_CONFIG_DIR = $configDir
  try {
    $daemonArgs = @('--config-dir', $configDir, 'daemon', '--watch-debounce-ms', '100', '--gateway-port', '0', '--no-gateway')
    $daemonProc = Start-Process -FilePath $IDriveExe -ArgumentList $daemonArgs -PassThru -WindowStyle Hidden `
      -RedirectStandardOutput $stdoutLog -RedirectStandardError $stderrLog

    $statePath = Join-Path $configDir 'windows-cloud-local-state.json'
    $statusPath = Join-Path $configDir 'daemon-status.json'
    $waitUntil = (Get-Date).AddSeconds(60)
    while ((Get-Date) -lt $waitUntil) {
      if ($daemonProc.HasExited) {
        throw "idrive daemon exited early with code $($daemonProc.ExitCode)"
      }
      if ((Test-Path -LiteralPath $statusPath) -and ($SeedFiles -le 0 -or (Test-Path -LiteralPath $statePath))) {
        if ($SeedFiles -le 0) { break }
        $rawState = Get-Content -LiteralPath $statePath -Raw -ErrorAction SilentlyContinue
        if ($rawState -and $rawState.Contains('file-000.txt')) { break }
      }
      Start-Sleep -Milliseconds 300
    }
    if (-not (Test-Path -LiteralPath $statusPath)) {
      throw 'daemon-status.json was not created within timeout'
    }
    if ($SeedFiles -gt 0 -and -not (Test-Path -LiteralPath $statePath)) {
      throw 'windows-cloud-local-state.json was not created within timeout'
    }

    $requiredRoles = 'daemon'
    $commandMatch = $configDir
    if (-not [string]::IsNullOrWhiteSpace($AppExe) -and (Test-Path -LiteralPath $AppExe)) {
      $appProc = Start-Process -FilePath $AppExe -ArgumentList @('--hidden') -PassThru
      $requiredRoles = 'app,daemon'
      $commandMatch = ''
    }

    $env:IRIS_DRIVE_IDLE_CPU_REQUIRED_ROLES = $requiredRoles
    $env:IRIS_DRIVE_IDLE_CPU_COMMAND_MATCH = $commandMatch
    $env:IRIS_DRIVE_IDLE_CPU_WATCH_FILES = ((@($statePath, (Join-Path $configDir 'config.toml'))) -join ';')
    $env:IRIS_DRIVE_IDLE_CPU_MAX_STATE_WRITES = '0'
    & $gateScript -WarmupSecs $WarmupSecs -DurationSecs $DurationSecs -IntervalSecs $IntervalSecs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Output 'WINDOWS_IDLE_CPU_SMOKE_OK'
  } finally {
    $env:IRIS_DRIVE_WINDOWS_CLOUD_ROOT = $prevCloudRoot
    $env:IRIS_DRIVE_CONFIG_DIR = $prevConfigDir
  }
} finally {
  if ($appProc -and -not $appProc.HasExited) {
    Stop-Process -Id $appProc.Id -Force -ErrorAction SilentlyContinue
  }
  if ($daemonProc -and -not $daemonProc.HasExited) {
    Stop-Process -Id $daemonProc.Id -Force -ErrorAction SilentlyContinue
  }
  Start-Sleep -Milliseconds 300
  Remove-Item -LiteralPath $baseDir -Recurse -Force -ErrorAction SilentlyContinue
}
