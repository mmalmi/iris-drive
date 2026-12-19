# shellcheck shell=bash

write_file() {
  local label="$1"
  local rel
  rel="$(vpath "$2")"
  local content="$3"
  local kind
  local idrive
  local config
  local base
  local b64 script
  kind="$(host_value "$label" kind)"
  idrive="$(host_value "$label" idrive)"
  config="$(host_value "$label" config)"
  base="$(host_value "$label" base)"
  b64="$(printf "%s" "$content" | base64 | tr -d '\n')"
  if projection_enabled "$label"; then
    if [[ "$kind" == "windows" ]]; then
      script="
\$ErrorActionPreference = 'Stop'
\$root = Join-Path \$HOME 'Iris Drive'
\$path = Join-Path \$root ($(ps_quote "$rel") -replace '/', [IO.Path]::DirectorySeparatorChar)
\$parent = Split-Path -Parent \$path
New-Item -ItemType Directory -Force -Path \$parent | Out-Null
\$bytes = [Convert]::FromBase64String($(ps_quote "$b64"))
[IO.File]::WriteAllBytes(\$path, \$bytes)
"
    else
      script="
set -Eeuo pipefail
root=$(sh_quote "$(host_value "$label" work)")
path=\"\$root/$(printf "%s" "$rel" | sed "s/'/'\\\\''/g")\"
mkdir -p \"\$(dirname \"\$path\")\"
printf '%s' $(sh_quote "$b64") | base64 -d >\"\$path\"
"
    fi
  elif [[ "$kind" == "windows" ]]; then
    script="
\$ErrorActionPreference = 'Stop'
\$idrive = $(ps_quote "$idrive")
\$config = $(ps_quote "$config")
\$source = Join-Path $(ps_quote "$base") 'provider-source.bin'
\$bytes = [Convert]::FromBase64String($(ps_quote "$b64"))
[IO.File]::WriteAllBytes(\$source, \$bytes)
& \$idrive --config-dir \$config provider write $(ps_quote "$rel") \$source | Out-Null
exit \$LASTEXITCODE
"
  else
    script="
set -Eeuo pipefail
idrive=$(sh_quote "$idrive")
config=$(sh_quote "$config")
source=$(sh_quote "$base/provider-source.bin")
printf '%s' $(sh_quote "$b64") | base64 -d >\"\$source\"
\"\$idrive\" --config-dir \"\$config\" provider write $(sh_quote "$rel") \"\$source\" >/dev/null
"
  fi
  remote_exec "$label" "$script"
}

write_zero_file() {
  local label="$1"
  local rel
  rel="$(vpath "$2")"
  local bytes="$3"
  local kind
  local idrive
  local config
  local base
  local script
  kind="$(host_value "$label" kind)"
  idrive="$(host_value "$label" idrive)"
  config="$(host_value "$label" config)"
  base="$(host_value "$label" base)"
  if projection_enabled "$label"; then
    if [[ "$kind" == "windows" ]]; then
      script="
\$ErrorActionPreference = 'Stop'
\$bytes = [int]$(ps_quote "$bytes")
\$root = Join-Path \$HOME 'Iris Drive'
\$path = Join-Path \$root ($(ps_quote "$rel") -replace '/', [IO.Path]::DirectorySeparatorChar)
\$parent = Split-Path -Parent \$path
New-Item -ItemType Directory -Force -Path \$parent | Out-Null
[IO.File]::WriteAllBytes(\$path, [byte[]]::new(\$bytes))
"
    else
      script="
set -Eeuo pipefail
bytes=$(sh_quote "$bytes")
root=$(sh_quote "$(host_value "$label" work)")
path=\"\$root/$rel\"
mkdir -p \"\$(dirname \"\$path\")\"
head -c \"\$bytes\" /dev/zero >\"\$path\"
"
    fi
  elif [[ "$kind" == "windows" ]]; then
    script="
\$bytes = [int]$(ps_quote "$bytes")
\$idrive = $(ps_quote "$idrive")
\$config = $(ps_quote "$config")
\$source = Join-Path $(ps_quote "$base") 'provider-source-zero.bin'
[IO.File]::WriteAllBytes(\$source, [byte[]]::new(\$bytes))
& \$idrive --config-dir \$config provider write $(ps_quote "$rel") \$source | Out-Null
exit \$LASTEXITCODE
"
  else
    script="
set -Eeuo pipefail
bytes=$(sh_quote "$bytes")
idrive=$(sh_quote "$idrive")
config=$(sh_quote "$config")
source=$(sh_quote "$base/provider-source-zero.bin")
head -c \"\$bytes\" /dev/zero >\"\$source\"
\"\$idrive\" --config-dir \"\$config\" provider write $(sh_quote "$rel") \"\$source\" >/dev/null
"
  fi
  remote_exec "$label" "$script"
}

mkdir_remote() {
  local label="$1"
  local rel
  rel="$(vpath "$2")"
  local kind script
  kind="$(host_value "$label" kind)"
  if projection_enabled "$label"; then
    if [[ "$kind" == "windows" ]]; then
      script="
\$ErrorActionPreference = 'Stop'
\$root = Join-Path \$HOME 'Iris Drive'
\$path = Join-Path \$root ($(ps_quote "$rel") -replace '/', [IO.Path]::DirectorySeparatorChar)
New-Item -ItemType Directory -Force -Path \$path | Out-Null
"
    else
      script="
set -Eeuo pipefail
root=$(sh_quote "$(host_value "$label" work)")
mkdir -p \"\$root/$rel\"
"
    fi
    remote_exec "$label" "$script"
  else
    idrive_cmd "$label" provider mkdir "$rel" >/dev/null
  fi
}

rename_remote() {
  local label="$1"
  local from to kind script
  from="$(vpath "$2")"
  to="$(vpath "$3")"
  kind="$(host_value "$label" kind)"
  if projection_enabled "$label"; then
    if [[ "$kind" == "windows" ]]; then
      script="
\$ErrorActionPreference = 'Stop'
\$root = Join-Path \$HOME 'Iris Drive'
\$from = Join-Path \$root ($(ps_quote "$from") -replace '/', [IO.Path]::DirectorySeparatorChar)
\$to = Join-Path \$root ($(ps_quote "$to") -replace '/', [IO.Path]::DirectorySeparatorChar)
\$parent = Split-Path -Parent \$to
New-Item -ItemType Directory -Force -Path \$parent | Out-Null
Move-Item -LiteralPath \$from -Destination \$to -Force
"
    else
      script="
set -Eeuo pipefail
root=$(sh_quote "$(host_value "$label" work)")
mkdir -p \"\$(dirname \"\$root/$to\")\"
mv -f \"\$root/$from\" \"\$root/$to\"
"
    fi
    remote_exec "$label" "$script"
  else
    idrive_cmd "$label" provider rename "$from" "$to" >/dev/null
  fi
}

remove_remote() {
  local label="$1"
  local rel
  rel="$(vpath "$2")"
  local kind
  local idrive
  local config
  local script
  kind="$(host_value "$label" kind)"
  idrive="$(host_value "$label" idrive)"
  config="$(host_value "$label" config)"
  if projection_enabled "$label"; then
    if [[ "$kind" == "windows" ]]; then
      script="
\$ErrorActionPreference = 'Stop'
\$root = Join-Path \$HOME 'Iris Drive'
\$path = Join-Path \$root ($(ps_quote "$rel") -replace '/', [IO.Path]::DirectorySeparatorChar)
if (Test-Path -LiteralPath \$path) { Remove-Item -LiteralPath \$path -Recurse -Force }
"
    else
      script="
set -Eeuo pipefail
root=$(sh_quote "$(host_value "$label" work)")
rm -rf \"\$root/$rel\"
"
    fi
    remote_exec "$label" "$script"
  elif [[ "$kind" == "windows" ]]; then
    script="
\$idrive = $(ps_quote "$idrive")
\$config = $(ps_quote "$config")
Set-Variable -Name output -Value (& \$idrive --config-dir \$config provider delete $(ps_quote "$rel") 2>&1)
if (\$LASTEXITCODE -ne 0 -and (\$output -notmatch 'not found|NotFound')) {
  throw \$output
}
"
  else
    script="
set -Eeuo pipefail
idrive=$(sh_quote "$idrive")
config=$(sh_quote "$config")
if ! output=\"\$(\"\$idrive\" --config-dir \"\$config\" provider delete $(sh_quote "$rel") 2>&1 >/dev/null)\"; then
  [[ \"\$output\" == *\"not found\"* || \"\$output\" == *\"NotFound\"* ]] || {
    printf '%s\n' \"\$output\" >&2
    exit 1
  }
fi
"
  fi
  remote_exec "$label" "$script"
}
