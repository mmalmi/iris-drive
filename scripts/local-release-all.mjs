#!/usr/bin/env node
// Build all shipping Iris Drive release artifacts locally across macOS, Linux
// (over SSH), and Windows (over SSH), plus the local Linux native catalog gate
// receipt — without depending on GitHub Actions.
import { spawn, spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import process from 'node:process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { normalizeTag, parseEnvFile, readWorkspaceVersionTag, splitCsv } from './local-release-lib.mjs'
import { readNativeCatalogReceipt, verifyNativeCatalogArchive } from './native-catalog-release.mjs'
import { devLabEnvPath, releaseGateEnv, sshDestinationForRemote } from './release-gate-env.mjs'

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const allSteps = ['macos', 'android', 'ios', 'linux', 'windows']

export function parseArgs(argv) {
  const options = {
    tag: '',
    only: null,
    skip: new Set(),
    linuxHost: '',
    windowsHost: '',
    skipCatalogGate: false,
    allowDirty: false,
    dryRun: false,
  }
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]
    switch (arg) {
      case '--help':
      case '-h':
        console.log(`Usage: node scripts/local-release-all.mjs [options]

Build all five Iris Drive release platforms locally in parallel across macOS,
Linux (SSH), and Windows (SSH), and optionally produce the local Linux native
catalog receipt — with zero GitHub Actions dependency.

Options:
  --tag <vX.Y.Z>         Release tag (default: Cargo.toml workspace version)
  --only <csv>           Subset of: macos,android,ios,linux,windows
  --skip <csv>           Skip named platform(s)
  --linux-host <host>    SSH host for Linux build + native catalog gate
  --windows-host <host>  SSH host for Windows build
  --skip-catalog-gate    Skip running the Linux native catalog gate after Linux build
  --allow-dirty          Skip clean-checkout check (development only)
  --dry-run              Print planned commands without executing builds
  --help                 Show this help`)
        process.exit(0)
      case '--tag':
        options.tag = normalizeTag(argv[++i] ?? '')
        break
      case '--only':
        options.only = new Set(splitCsv(argv[++i] ?? ''))
        break
      case '--skip':
        for (const step of splitCsv(argv[++i] ?? '')) options.skip.add(step)
        break
      case '--linux-host':
        options.linuxHost = String(argv[++i] ?? '').trim()
        break
      case '--windows-host':
        options.windowsHost = String(argv[++i] ?? '').trim()
        break
      case '--skip-catalog-gate':
        options.skipCatalogGate = true
        break
      case '--allow-dirty':
        options.allowDirty = true
        break
      case '--dry-run':
        options.dryRun = true
        break
      default:
        throw new Error(`Unknown argument: ${arg}`)
    }
  }
  return options
}

export function selectedSteps(options) {
  const chosen = options.only ? allSteps.filter(step => options.only.has(step)) : [...allSteps]
  if (options.only) {
    const unknown = [...options.only].filter(step => !allSteps.includes(step))
    if (unknown.length > 0) throw new Error(`Unknown platform step(s): ${unknown.join(', ')}`)
  }
  return chosen.filter(step => !options.skip.has(step))
}

function resolveRemoteHost(explicit, envValue, remoteCandidates) {
  if (explicit) return explicit
  if (envValue) return envValue
  for (const remote of remoteCandidates) {
    const host = sshDestinationForRemote(repoRoot, remote)
    if (host) return host
  }
  return ''
}

function runSync(command, args, { cwd = repoRoot, env = process.env, capture = false, dryRun = false } = {}) {
  console.log(`$ ${[command, ...args].join(' ')}`)
  if (dryRun) return ''
  const result = spawnSync(command, args, {
    cwd,
    env,
    encoding: 'utf8',
    stdio: capture ? 'pipe' : 'inherit',
  })
  if (result.status !== 0) {
    throw new Error(result.stderr?.trim() || `${command} exited with status ${result.status ?? 'unknown'}`)
  }
  return capture ? result.stdout.trim() : ''
}

function runAsync(command, args, { cwd = repoRoot, env = process.env, dryRun = false, label = '' } = {}) {
  console.log(`${label ? `[${label}] ` : ''}$ ${[command, ...args].join(' ')}`)
  if (dryRun) return Promise.resolve()
  return new Promise((resolvePromise, reject) => {
    const child = spawn(command, args, { cwd, env, stdio: 'inherit' })
    child.on('error', reject)
    child.on('close', code => {
      if (code === 0) resolvePromise()
      else reject(new Error(`${label || command} failed with exit code ${code ?? 'unknown'}`))
    })
  })
}

async function runMacLane({ steps, tag, env, dryRun }) {
  for (const step of steps) {
    await runAsync(
      process.execPath,
      [join(repoRoot, 'scripts', 'local-release.mjs'), '--tag', tag, '--build', '--only', step],
      { env, dryRun, label: `mac:${step}` },
    )
  }
}

async function runLinuxLane({ host, tag, commit, distDir, evidenceDir, skipCatalogGate, env, dryRun }) {
  if (!host) throw new Error('Missing Linux SSH host; pass --linux-host or configure a Linux git remote/dev-lab env.')
  const remoteBare = '~/git/iris-drive.git'
  const remoteWork = `/tmp/iris-drive-local-release-${tag}`
  const remoteCatalogOut = `/tmp/iris-drive-catalog-${tag}-${commit.slice(0, 12)}`
  const cliName = `idrive-${tag}-x86_64-unknown-linux-gnu.tar.gz`
  const debName = `iris-drive-${tag}-linux-x64.deb`

  await runAsync('ssh', [host, `mkdir -p ~/git && (test -d ${remoteBare} || git init --bare ${remoteBare})`],
    { env, dryRun, label: 'linux:init' })
  await runAsync('git', ['push', '--force', `${host}:${remoteBare}`, `${commit}:refs/heads/local-release-${tag}`],
    { env, dryRun, label: 'linux:push' })

  const catalogBlock = skipCatalogGate ? '' : [
    'node scripts/release-tools.mjs install',
    `rm -rf ${remoteCatalogOut}`,
    `SOURCE_ROOT=${remoteWork} SOURCE_COMMIT=${commit} LOCAL_LINUX_CLI_ARCHIVE=${remoteWork}/dist/${cliName} CHECK_OUTPUT=${remoteCatalogOut} node scripts/check-hosted-catalog.mjs`,
  ].join(' && ')

  const buildCmd = [
    'set -euo pipefail',
    'export PATH="$HOME/.cargo/bin:$HOME/.local/share/pnpm:$HOME/.local/bin:$PATH"',
    `rm -rf ${remoteWork}`,
    `git clone ${remoteBare} ${remoteWork}`,
    `cd ${remoteWork}`,
    `git checkout --detach ${commit}`,
    `CARGO_TARGET_DIR="$HOME/.cache/iris-drive-release-target" node scripts/local-release.mjs --tag ${tag} --build --only linux`,
    ...(catalogBlock ? [catalogBlock] : []),
  ].join('; ')

  await runAsync('ssh', [host, buildCmd], { env, dryRun, label: 'linux:build' })
  if (!dryRun) mkdirSync(distDir, { recursive: true })
  await runAsync('scp', [`${host}:${remoteWork}/dist/${cliName}`, join(distDir, cliName)],
    { env, dryRun, label: 'linux:fetch-cli' })
  await runAsync('scp', [`${host}:${remoteWork}/dist/${debName}`, join(distDir, debName)],
    { env, dryRun, label: 'linux:fetch-deb' })

  if (!skipCatalogGate) {
    const localReceipt = join(evidenceDir, 'catalog-receipt.json')
    if (!dryRun) mkdirSync(evidenceDir, { recursive: true })
    await runAsync('scp', [`${host}:${remoteCatalogOut}/receipt.json`, localReceipt],
      { env, dryRun, label: 'linux:fetch-catalog-receipt' })
    if (!dryRun) {
      const receipt = readNativeCatalogReceipt(localReceipt, commit)
      await verifyNativeCatalogArchive(receipt, join(distDir, cliName))
      console.log(`[linux:catalog] Verified local catalog receipt: ${localReceipt}`)
    }
  }
}

async function runWindowsLane({ host, tag, commit, distDir, env, dryRun }) {
  if (!host) throw new Error('Missing Windows SSH host; pass --windows-host or configure a Windows git remote/dev-lab env.')
  const cliZip = `idrive-${tag}-x86_64-pc-windows-msvc.zip`
  const appZip = `iris-drive-${tag}-windows-x64.zip`
  const setupExe = `iris-drive-${tag}-windows-x64-setup.exe`
  const remoteWorkRel = `src/iris-drive-local-release-${tag}`

  await runAsync('ssh', [host,
    'powershell -NoProfile -Command "New-Item -ItemType Directory -Force -Path $HOME\\git | Out-Null; if (!(Test-Path $HOME\\git\\iris-drive.git)) { git init --bare $HOME\\git\\iris-drive.git }"'],
  { env, dryRun, label: 'windows:init' })
  await runAsync('git', ['push', '--force', `${host}:git/iris-drive.git`, `${commit}:refs/heads/local-release-${tag}`],
    { env, dryRun, label: 'windows:push' })

  const ps = [
    "$ErrorActionPreference = 'Stop'",
    `$work = Join-Path $HOME 'src\\iris-drive-local-release-${tag}'`,
    'if (Test-Path $work) { Remove-Item -Recurse -Force $work }',
    "git clone (Join-Path $HOME 'git\\iris-drive.git') $work",
    'Set-Location $work',
    `git checkout --detach ${commit}`,
    `node scripts/local-release.mjs --tag ${tag} --build --only windows`,
  ].join('; ')
  const encodedPs = Buffer.from(ps, 'utf16le').toString('base64')
  await runAsync('ssh', [host, `powershell -NoProfile -ExecutionPolicy Bypass -EncodedCommand ${encodedPs}`],
    { env, dryRun, label: 'windows:build' })

  if (!dryRun) mkdirSync(distDir, { recursive: true })
  for (const name of [cliZip, appZip, setupExe]) {
    await runAsync('scp', [`${host}:${remoteWorkRel}/dist/${name}`, join(distDir, name)],
      { env, dryRun, label: `windows:fetch-${name}` })
  }
}

async function main() {
  const options = parseArgs(process.argv.slice(2))
  const steps = selectedSteps(options)
  if (steps.length === 0) throw new Error('No release build steps selected.')
  const tag = options.tag || readWorkspaceVersionTag(readFileSync(join(repoRoot, 'Cargo.toml'), 'utf8'))
  if (!options.allowDirty && !options.dryRun) {
    const dirty = runSync('git', ['status', '--porcelain', '--untracked-files=all'], { capture: true })
    if (dirty) throw new Error('Working tree is dirty; commit changes before running local-release-all.')
  }
  const commit = runSync('git', ['rev-parse', 'HEAD'], { capture: true, dryRun: false })
  const labFile = devLabEnvPath()
  const devLab = existsSync(labFile) ? parseEnvFile(readFileSync(labFile, 'utf8')) : {}
  const { env } = releaseGateEnv({ repoRoot, devLab })
  const linuxHost = resolveRemoteHost(options.linuxHost, env.IRIS_DRIVE_E2E_UBUNTU_HOST, ['ubuntu-dev', 'ubuntu'])
  const windowsHost = resolveRemoteHost(options.windowsHost, env.IRIS_DRIVE_E2E_WINDOWS_HOST, ['win11-dev', 'windows'])

  const distDir = join(repoRoot, 'dist')
  const evidenceDir = join(repoRoot, 'artifacts', `release-${tag.replace(/^v/, '')}`, 'local', commit)

  console.log(`Local multi-host release build: tag=${tag} commit=${commit} steps=${steps.join(',')}`)
  const macSteps = steps.filter(step => ['macos', 'android', 'ios'].includes(step))
  const lanes = []
  if (macSteps.length > 0) lanes.push(runMacLane({ steps: macSteps, tag, env, dryRun: options.dryRun }))
  if (steps.includes('linux')) {
    lanes.push(runLinuxLane({
      host: linuxHost, tag, commit, distDir, evidenceDir,
      skipCatalogGate: options.skipCatalogGate, env, dryRun: options.dryRun,
    }))
  }
  if (steps.includes('windows')) {
    lanes.push(runWindowsLane({ host: windowsHost, tag, commit, distDir, env, dryRun: options.dryRun }))
  }
  await Promise.all(lanes)
  console.log(`Local multi-host release build finished for ${tag} (${commit}).`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(error => {
    console.error(`error: ${error instanceof Error ? error.message : String(error)}`)
    process.exitCode = 1
  })
}
