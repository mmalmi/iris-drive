#!/usr/bin/env node

import { spawnSync } from 'node:child_process'
import {
  chmodSync, copyFileSync, existsSync, linkSync, lstatSync,
  mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync,
} from 'node:fs'
import os from 'node:os'
import { verifyPublishedMeshUpdate } from './published-mesh-update.mjs'
import { basename, dirname, join, resolve } from 'node:path'
import process from 'node:process'
import { fileURLToPath } from 'node:url'

import {
  buildNumberFromVersion,
  bumpCargoPackageVersion,
  bumpHapsManifestVersions,
  bumpPackageJsonVersion,
  bumpUmbrelManifestVersion,
  bumpWorkspaceVersion,
  bumpPbxprojReleaseVersions,
  bumpXcodegenProjectVersions,
  buildReleaseManifest,
  buildReleaseManifestFiles,
  buildZapstorePublishPlan,
  canonicalReleaseAssetNames,
  normalizeTag,
  parseNotarytoolSubmitOutput,
  plannedReleaseAssetNames,
  readWorkspaceVersionTag,
  renderReleaseNotes,
  semverFromTag,
  splitCsv,
  validateCanonicalReleaseAssetSet,
  validateReleaseAssetSet,
} from './local-release-lib.mjs'
import {
  macosRestrictedProfileEntitlementKeys,
  prepareMacosEntitlementsData,
} from './macos-entitlements.mjs'
import { prepareMacosReleaseBinaries } from './macos-release-binaries.mjs'
import { createMacosDmg } from './macos-release-dmg.mjs'
import { assertZipEntriesEqualFiles } from './release-zip.mjs'
import { requireMeshRelease } from './mesh-release-gate.mjs'
import { readNativeCatalogReceipt, verifyNativeCatalogArchive } from './native-catalog-release.mjs'
import { macosReleaseSmokeCommand } from './macos-release-smoke-host.mjs'
import { assertSignedTeam, selectMacosSigningIdentity } from './macos-signing-identity.mjs'
import { releaseToolsEnv } from './release-tools.mjs'
import { providerPublishEnv, requireProviderReady, verifyProviderHead, withIsolatedPublishStore } from './release-head-provider.mjs'
import { stageHostedProduct } from './stage-hosted-product.mjs'
import { loadReleaseEnv, runCommandAsync } from './release-env.mjs'
import { ascAuth } from './asc-auth.mjs'
import { preflightUmbrelPublication, publishUmbrelFromReleaseEnv } from './umbrel-release.mjs'
import {
  assertNoPrivateBuildMetadata,
  normalizedTarOwnerArgs,
  packageUnixCliTarball,
  releaseRustBuildEnvironment,
} from './release-build-hygiene.mjs'

const __dirname = dirname(fileURLToPath(import.meta.url))
const repoRoot = process.env.IRIS_DRIVE_RELEASE_SOURCE_ROOT
  ? resolve(process.env.IRIS_DRIVE_RELEASE_SOURCE_ROOT) : resolve(__dirname, '..')
const rootCargoToml = join(repoRoot, 'Cargo.toml')
const releasePolicyPath = join(repoRoot, 'release-policy.json')
const distDir = join(repoRoot, 'dist')
const defaultBuildSteps = ['platform-versions', 'macos', 'linux', 'windows', 'android', 'ios']
class SkipStepError extends Error {}

function usage() {
  console.log(`Usage: node scripts/local-release.mjs [options]

Build or stage dist artifacts as a hashtree updater release, and optionally
publish the staged release tree.

Options:
  --build                Build selected platform artifacts into dist
  --publish              Publish the staged tree with htree release publish
  --final                Publish as final/latest instead of draft
  --draft                Publish as draft (default when --publish is set)
  --tag <tag>            Release tag (default: workspace version)
  --release-tree <name>  htree release tree name (default: releases/iris-drive)
  --asset-dir <path>     Artifact directory (default: dist)
  --stage-dir <path>     Staging directory
  --env-file <path>      Extra dotenv file to load
  --only <csv>           With --build, limit steps to platform-versions,macos,linux,windows,android,ios
  --skip <csv>           With --build, skip named steps
  --allow-partial        With --build, continue after unavailable platform builders
  --skip-zapstore        With --final, skip publishing the Android APK to Zapstore
  --skip-umbrel          With --final, skip publishing the multi-arch Umbrel image and bundle
  --skip-app-store       With --final, skip submitting the iOS build for App Store Review
  --dry-run              Print actions without copying or publishing
  --help                 Show this help

Final publication requires IRIS_STACK_GATE_RECEIPT and
IRIS_DRIVE_CATALOG_GATE_RECEIPT for the exact annotated release commit.
Publishing runs the haps and htree pinned in scripts/release-tools.lock.json;
fetch and verify them once with: node scripts/release-tools.mjs install
Set IRIS_DRIVE_MACOS_PREBUILT_DIR to a verified hosted product directory to
sign and package its app without compiling. IRIS_DRIVE_RELEASE_SOURCE_ROOT
selects the clean source checkout whose commit must match the product receipt.`)
}

function parseArgs(argv) {
  const options = {
    build: false,
    publish: false,
    draft: true,
    tag: null,
    releaseTree: null,
    assetDir: null,
    stageDir: null,
    envFiles: [],
    only: null,
    skip: new Set(),
    allowPartial: false,
    skipZapstore: false,
    skipUmbrel: false,
    skipAppStore: false,
    dryRun: false,
  }
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index]
    switch (arg) {
      case '--help':
      case '-h':
        usage()
        process.exit(0)
      case '--build':
        options.build = true
        break
      case '--publish':
        options.publish = true
        break
      case '--final':
        options.publish = true
        options.draft = false
        break
      case '--draft':
        options.publish = true
        options.draft = true
        break
      case '--tag':
        options.tag = normalizeTag(argv[++index] ?? '')
        break
      case '--release-tree':
        options.releaseTree = argv[++index] ?? ''
        break
      case '--asset-dir':
        options.assetDir = resolve(repoRoot, argv[++index] ?? '')
        break
      case '--stage-dir':
        options.stageDir = resolve(repoRoot, argv[++index] ?? '')
        break
      case '--env-file':
        options.envFiles.push(resolve(repoRoot, argv[++index] ?? ''))
        break
      case '--only':
        options.only = new Set(splitCsv(argv[++index] ?? ''))
        break
      case '--skip':
        for (const step of splitCsv(argv[++index] ?? '')) {
          options.skip.add(step)
        }
        break
      case '--allow-partial':
        options.allowPartial = true
        break
      case '--skip-zapstore':
        options.skipZapstore = true
        break
      case '--skip-umbrel':
        options.skipUmbrel = true
        break
      case '--skip-app-store':
        options.skipAppStore = true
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

function envFlag(env, name) {
  return ['1', 'true', 'yes', 'on'].includes(String(env[name] ?? '').trim().toLowerCase())
}

function quote(arg) {
  const value = String(arg)
  return /[^\w./:-]/.test(value) ? JSON.stringify(value) : value
}

function run(command, args, {
  capture = false,
  cwd = repoRoot,
  displayArgs = args,
  dryRun = false,
  env = process.env,
  input = undefined,
} = {}) {
  const rendered = [command, ...displayArgs].map(quote).join(' ')
  console.log(`$ ${rendered}`)
  if (dryRun) {
    return ''
  }
  const result = spawnSync(command, args, {
    cwd,
    env,
    encoding: 'utf8',
    input,
    stdio:
      input !== undefined
        ? ['pipe', capture ? 'pipe' : 'inherit', capture ? 'pipe' : 'inherit']
        : capture
          ? 'pipe'
          : 'inherit',
  })
  if (result.status !== 0) {
    const stderr = capture ? result.stderr.trim() : ''
    throw new Error(stderr || `${command} exited with status ${result.status ?? 'unknown'}`)
  }
  return capture ? result.stdout.trim() : ''
}

function runCodesign(args, { dryRun = false, env = process.env } = {}) {
  if (dryRun) {
    run('codesign', args, { dryRun, env })
    return
  }
  const attempts = Number.parseInt(String(env.IRIS_DRIVE_MACOS_CODESIGN_ATTEMPTS ?? '5'), 10)
  const maxAttempts = Number.isFinite(attempts) && attempts > 0 ? attempts : 5
  const delaySeconds = Number.parseInt(
    String(env.IRIS_DRIVE_MACOS_CODESIGN_RETRY_DELAY_SECONDS ?? '30'),
    10,
  )
  const retryDelaySeconds = Number.isFinite(delaySeconds) && delaySeconds >= 0 ? delaySeconds : 30
  for (let attempt = 1; attempt <= maxAttempts; attempt += 1) {
    try {
      run('codesign', args, { env })
      return
    } catch (error) {
      if (attempt === maxAttempts) {
        throw error
      }
      console.error(
        `codesign failed; retrying in ${retryDelaySeconds}s (attempt ${attempt}/${maxAttempts})...`,
      )
      spawnSync('sleep', [String(retryDelaySeconds)], { stdio: 'inherit' })
    }
  }
}

function commandExists(command) {
  const result =
    process.platform === 'win32'
      ? spawnSync('where', [command], { stdio: 'ignore' })
      : spawnSync('sh', ['-lc', `command -v "${command}"`], { stdio: 'ignore' })
  return result.status === 0
}

function cargoTargetDir(env = process.env) {
  const configured = String(env.CARGO_TARGET_DIR ?? '').trim()
  return configured ? resolve(repoRoot, configured) : join(repoRoot, 'target')
}

function findFirstFile(root, matcher) {
  if (!existsSync(root)) {
    return null
  }
  const entry = readdirSync(root).sort().find((candidate) => matcher(candidate))
  return entry ? join(root, entry) : null
}

function releaseVersionInfo(tag) {
  const version = semverFromTag(tag)
  return {
    version,
    build: buildNumberFromVersion(version),
  }
}

function selectedBuildSteps(options) {
  const steps = options.only ? [...options.only] : defaultBuildSteps
  return steps.filter((step) => !options.skip.has(step))
}

function linkOrCopyFile(sourcePath, destPath) {
  rmSync(destPath, { force: true })
  try { linkSync(sourcePath, destPath) } catch (error) {
    if (error?.code !== 'EXDEV') throw error
    copyFileSync(sourcePath, destPath)
  }
}

function stageLinuxDebLauncher({ env, dryRun }) {
  const releaseDir = join(repoRoot, 'linux', 'target', 'release')
  const destPath = join(releaseDir, 'idrive')
  const args = [
    '-O2', '-s',
    `-ffile-prefix-map=${repoRoot}=/usr/src/iris-drive`,
    `-fdebug-prefix-map=${repoRoot}=/usr/src/iris-drive`,
    `-ffile-prefix-map=${os.homedir()}=/usr/src/home`,
    `-fdebug-prefix-map=${os.homedir()}=/usr/src/home`,
    join(repoRoot, 'linux', 'launcher', 'idrive.c'), '-o', destPath,
  ]
  if (!dryRun) mkdirSync(releaseDir, { recursive: true })
  run('cc', args, { dryRun, env })
  if (!dryRun) {
    chmodSync(destPath, 0o755)
    assertNoPrivateBuildMetadata([destPath], env, { repoRoot })
  }
}

function stageLinuxDebBinary({ sourcePath, name, dryRun }) {
  const releaseDir = join(repoRoot, 'linux', 'target', 'release')
  const destPath = join(releaseDir, name)
  if (dryRun) {
    console.log(`$ mkdir -p ${quote(releaseDir)}`)
    console.log(`$ cp ${quote(sourcePath)} ${quote(destPath)}`)
    return
  }
  mkdirSync(releaseDir, { recursive: true })
  linkOrCopyFile(sourcePath, destPath)
  chmodSync(destPath, 0o755)
}

function macosCodesignTimestampArgs(env) {
  const url = String(env.IRIS_DRIVE_MACOS_TIMESTAMP_URL ?? '').trim()
  return [url ? `--timestamp=${url}` : '--timestamp']
}

function macosHardenedRuntimeArgs() {
  return ['--options', 'runtime']
}

function resolveMacosNotaryAuth(env) {
  const profile = String(
    env.IRIS_DRIVE_MACOS_NOTARY_KEYCHAIN_PROFILE ?? env.IRIS_DRIVE_MACOS_NOTARY_PROFILE ?? '',
  ).trim()
  if (profile) {
    return { mode: 'keychain-profile', profile }
  }
  const asc = resolveIosAscAuth(env)
  const notary = name => String(env[`IRIS_DRIVE_MACOS_NOTARY_${name}`] ?? '').trim()
  const keyPath = notary('KEY_PATH') || asc.keyPath
  const keyId = notary('KEY_ID') || asc.keyId
  const issuerId = notary('ISSUER_ID') || asc.issuerId
  return {
    mode: 'api-key',
    keyPath: keyPath ? resolve(repoRoot, keyPath) : '',
    keyId,
    issuerId,
  }
}

function macosNotaryAuthArgs(env, dryRun) {
  const auth = resolveMacosNotaryAuth(env)
  if (auth.mode === 'keychain-profile') {
    return {
      args: ['--keychain-profile', auth.profile],
      displayArgs: ['--keychain-profile', auth.profile],
    }
  }
  if (auth.keyPath && auth.keyId && auth.issuerId) {
    return {
      args: ['--key', auth.keyPath, '--key-id', auth.keyId, '--issuer', auth.issuerId],
      displayArgs: ['--key', '<path>', '--key-id', '<key-id>', '--issuer', '<issuer-id>'],
    }
  }
  if (dryRun) {
    return {
      args: ['--keychain-profile', 'iris-drive-notary'],
      displayArgs: ['--keychain-profile', 'iris-drive-notary'],
    }
  }
  throw new Error(
    'Missing macOS notarization inputs. Set IRIS_DRIVE_MACOS_NOTARY_KEYCHAIN_PROFILE, or set IRIS_DRIVE_MACOS_NOTARY_KEY_PATH, IRIS_DRIVE_MACOS_NOTARY_KEY_ID, and IRIS_DRIVE_MACOS_NOTARY_ISSUER_ID.',
  )
}

function validateMacosNotaryInputs(env) {
  const auth = resolveMacosNotaryAuth(env)
  if (auth.mode === 'keychain-profile') {
    return []
  }
  const missing = []
  if (!auth.keyPath) {
    missing.push('macOS notarization API key path')
  } else if (!existsSync(auth.keyPath)) {
    missing.push(`macOS notarization API key file not found: ${auth.keyPath}`)
  }
  if (!auth.keyId) {
    missing.push('macOS notarization API key ID')
  }
  if (!auth.issuerId) {
    missing.push('macOS notarization issuer ID')
  }
  return missing
}

function submitMacosNotarization({ artifactPath, env, dryRun }) {
  const auth = macosNotaryAuthArgs(env, dryRun)
  const output = run('xcrun', ['notarytool', 'submit', artifactPath, '--wait', ...auth.args], {
    capture: !dryRun,
    dryRun,
    env,
    displayArgs: ['notarytool', 'submit', artifactPath, '--wait', ...auth.displayArgs],
  })
  if (output) {
    console.log(output)
  }
  if (!dryRun) {
    const result = parseNotarytoolSubmitOutput(output)
    if (result.status !== 'accepted') {
      const suffix = result.id ? ` (submission ${result.id})` : ''
      const status = result.status || 'unknown'
      throw new Error(`Apple notarization failed for ${basename(artifactPath)}: ${status}${suffix}`)
    }
  }
}

function stapleMacosArtifact({ artifactPath, dryRun }) {
  run('xcrun', ['stapler', 'staple', artifactPath], { dryRun })
  run('xcrun', ['stapler', 'validate', artifactPath], { dryRun })
}

function notarizeMacosApp({ appPath, signingDir, env, dryRun }) {
  const appZipPath = join(signingDir, 'IrisDriveMac.notary.zip')
  if (!dryRun) {
    rmSync(appZipPath, { force: true })
  }
  run('ditto', ['-c', '-k', '--keepParent', appPath, appZipPath], { dryRun, env })
  submitMacosNotarization({ artifactPath: appZipPath, env, dryRun })
  stapleMacosArtifact({ artifactPath: appPath, dryRun })
}

function macosProvisionedEntitlementsEnabled(env) {
  return envFlag(env, 'IRIS_DRIVE_MACOS_KEEP_PROVISIONED_ENTITLEMENTS')
}

function macosProvisioningProfilePath(env, name) {
  const value = String(env[name] ?? '').trim()
  return value ? resolve(repoRoot, value) : ''
}

function copyMacosProvisioningProfile({ profilePath, bundlePath, dryRun }) {
  const destination = join(bundlePath, 'Contents', 'embedded.provisionprofile')
  if (dryRun) {
    console.log(`Would embed provisioning profile ${profilePath || '<missing>'} -> ${destination}`)
    return
  }
  if (!profilePath) {
    throw new Error(
      `Missing provisioning profile for ${bundlePath}. Set IRIS_DRIVE_MACOS_APP_PROVISIONING_PROFILE and IRIS_DRIVE_MACOS_FILEPROVIDER_PROVISIONING_PROFILE, or unset IRIS_DRIVE_MACOS_KEEP_PROVISIONED_ENTITLEMENTS.`,
    )
  }
  if (!existsSync(profilePath)) {
    throw new Error(`macOS provisioning profile not found: ${profilePath}`)
  }
  copyFileSync(profilePath, destination)
}

function readPlistFile(path) {
  const script = String.raw`
import json
import plistlib
import sys

with open(sys.argv[1], "rb") as handle:
    print(json.dumps(plistlib.load(handle)))
`
  return JSON.parse(run('python3', ['-c', script, path], { capture: true }))
}

function writePlistFile(path, data) {
  const script = String.raw`
import json
import plistlib
import sys

with open(sys.argv[1], "wb") as handle:
    plistlib.dump(json.loads(sys.stdin.read()), handle, sort_keys=False)
`
  run('python3', ['-c', script, path], { input: JSON.stringify(data) })
}

function readMacosProvisioningProfileEntitlements(profilePath) {
  if (!profilePath) {
    throw new Error(
      'Missing macOS provisioning profile path while profile-filtering release entitlements.',
    )
  }
  if (!existsSync(profilePath)) {
    throw new Error(`macOS provisioning profile not found: ${profilePath}`)
  }
  const profilePlist = run('security', ['cms', '-D', '-i', profilePath], { capture: true })
  const script = String.raw`
import json
import plistlib
import sys

profile = plistlib.loads(sys.stdin.buffer.read())
print(json.dumps(profile.get("Entitlements", {})))
`
  return JSON.parse(run('python3', ['-c', script], { capture: true, input: profilePlist }))
}

function prepareMacosEntitlements(sourcePath, outputPath, teamId, {
  dryRun,
  env,
  profileEntitlements = {},
}) {
  const keepProvisionedEntitlements = macosProvisionedEntitlementsEnabled(env)
  const action = keepProvisionedEntitlements
    ? 'keep provisioned entitlements authorized by embedded profile'
    : `strip ${macosRestrictedProfileEntitlementKeys.join(', ')}`
  if (dryRun) {
    console.log(`Would prepare entitlements ${sourcePath} for team ${teamId} (${action})`)
    return
  }
  rmSync(outputPath, { force: true })
  const { entitlements, dropped } = prepareMacosEntitlementsData({
    sourceEntitlements: readPlistFile(sourcePath),
    teamId,
    keepProvisionedEntitlements,
    profileEntitlements,
  })
  writePlistFile(outputPath, entitlements)
  if (dropped.length > 0) {
    console.warn(
      `Dropped macOS entitlement(s) not launch-authorized by release profile: ${dropped.join(', ')}`,
    )
  }
  if (!existsSync(outputPath)) {
    throw new Error(`Prepared entitlements were not written: ${outputPath}`)
  }
  if (!keepProvisionedEntitlements || dropped.length > 0) {
    const prepared = readFileSync(outputPath, 'utf8')
    const leaked = dropped.filter((key) => prepared.includes(key))
    if (leaked.length > 0) {
      throw new Error(`Prepared entitlements still contain provisioned key(s): ${leaked.join(', ')}`)
    }
  }
}

function buildMacosArtifacts({ env, tag, dryRun }) {
  if (!dryRun && (process.platform !== 'darwin' || process.arch !== 'arm64')) {
    throw new SkipStepError('macOS release artifacts must be built on Apple Silicon macOS.')
  }
  const deploymentTarget = String(env.MACOSX_DEPLOYMENT_TARGET ?? '14.0').trim()
  if (!/^\d+(?:\.\d+){1,2}$/.test(deploymentTarget)) {
    throw new Error(`Invalid MACOSX_DEPLOYMENT_TARGET: ${deploymentTarget}`)
  }
  env = { ...env, MACOSX_DEPLOYMENT_TARGET: deploymentTarget }
  const rustLibDir = join(cargoTargetDir(env), 'aarch64-apple-darwin', 'release')
  let idrivePath = join(rustLibDir, 'idrive')
  const dylibPath = join(rustLibDir, 'libiris_drive_macos_core.dylib')
  let appPath
  const prebuilt = env.IRIS_DRIVE_MACOS_PREBUILT_DIR
  if (prebuilt) {
    const payload = dryRun ? join(prebuilt, 'prepared') : stageHostedProduct({
      repoRoot, productDirectory: prebuilt, platform: 'macos-release', run, env,
    })
    idrivePath = join(payload, 'idrive')
    appPath = join(payload, 'Iris Drive.app')
  }
  console.log(`macOS deployment target: ${deploymentTarget}`)
  if (!prebuilt) {
    run(
      'cargo',
      ['build', '--release', '-p', 'idrive', '-p', 'iris-drive-macos-core', '--target', 'aarch64-apple-darwin'],
      { env, dryRun },
    )
    if (!dryRun) {
      assertNoPrivateBuildMetadata([idrivePath, dylibPath], env, { repoRoot })
    }
  }
  packageUnixCliTarball({
    binaryPath: idrivePath,
    distDir,
    env,
    run,
    targetTriple: 'aarch64-apple-darwin',
    tag,
    dryRun,
  })

  if (!prebuilt) {
    if (commandExists('xcodegen')) {
      run('xcodegen', ['generate'], { cwd: join(repoRoot, 'macos'), dryRun, env })
    }
    const derivedData = join(repoRoot, 'macos', '.build', 'ReleaseDerivedData')
    const releaseVersion = releaseVersionInfo(tag)
    run(
      'xcodebuild',
      [
        '-project',
        join(repoRoot, 'macos', 'IrisDriveMac.xcodeproj'),
        '-scheme',
        'IrisDriveMac',
        '-configuration',
        'Release',
        '-derivedDataPath',
        derivedData,
        'CODE_SIGNING_ALLOWED=NO',
        `LIBRARY_SEARCH_PATHS=${rustLibDir}`,
        `MARKETING_VERSION=${releaseVersion.version}`,
        `CURRENT_PROJECT_VERSION=${releaseVersion.build}`,
        'build',
      ],
      { dryRun, env },
    )
    appPath = join(derivedData, 'Build', 'Products', 'Release', 'Iris Drive.app')
  }
  const { appCliPath, appexPath, frameworkDylibPath, updaterXpcPath } = prepareMacosReleaseBinaries({
    appPath,
    dylibPath: prebuilt ? null : dylibPath,
    dryRun,
    env,
    repoRoot,
    run,
  })
  const signing = selectMacosSigningIdentity({
    requested: env.IRIS_DRIVE_MACOS_SIGN_IDENTITY,
    policyTeam: readProjectReleasePolicy().macos?.signingTeam,
    identities: dryRun ? '' : run('security', ['find-identity', '-v', '-p', 'codesigning'], { capture: true }),
    dryRun,
  })
  const identity = signing.hash || signing.name
  const teamId = signing.team
  console.log(`macOS signing identity: ${signing.name}`)
  const keepProvisionedEntitlements = macosProvisionedEntitlementsEnabled(env)
  const appProvisioningProfile = macosProvisioningProfilePath(
    env,
    'IRIS_DRIVE_MACOS_APP_PROVISIONING_PROFILE',
  )
  const appexProvisioningProfile = macosProvisioningProfilePath(
    env,
    'IRIS_DRIVE_MACOS_FILEPROVIDER_PROVISIONING_PROFILE',
  )
  const signingDir = join(repoRoot, 'macos', '.build', 'ReleaseSigning')
  const appEntitlements = join(signingDir, 'IrisDriveMac.entitlements')
  const appexEntitlements = join(signingDir, 'IrisDriveFileProvider.entitlements')
  const updaterEntitlements = join(repoRoot, 'macos', 'Updater', 'Updater.entitlements')
  const appProfileEntitlements =
    keepProvisionedEntitlements && !dryRun
      ? readMacosProvisioningProfileEntitlements(appProvisioningProfile)
      : {}
  const appexProfileEntitlements =
    keepProvisionedEntitlements && !dryRun && existsSync(appexPath)
      ? readMacosProvisioningProfileEntitlements(appexProvisioningProfile)
      : {}
  if (!dryRun) {
    mkdirSync(signingDir, { recursive: true })
  }
  prepareMacosEntitlements(join(repoRoot, 'macos', 'Release.entitlements'), appEntitlements, teamId, {
    dryRun,
    env,
    profileEntitlements: appProfileEntitlements,
  })
  prepareMacosEntitlements(
    join(repoRoot, 'macos', 'FileProvider', 'Release.entitlements'),
    appexEntitlements,
    teamId,
    { dryRun, env, profileEntitlements: appexProfileEntitlements },
  )
  if (keepProvisionedEntitlements) {
    copyMacosProvisioningProfile({ profilePath: appProvisioningProfile, bundlePath: appPath, dryRun })
    copyMacosProvisioningProfile({
      profilePath: appexProvisioningProfile,
      bundlePath: appexPath,
      dryRun,
    })
  }
  const timestampArgs = macosCodesignTimestampArgs(env)
  const runtimeArgs = macosHardenedRuntimeArgs()
  runCodesign(
    ['--force', ...timestampArgs, '--sign', identity, frameworkDylibPath],
    { dryRun, env },
  )
  runCodesign(
    ['--force', ...timestampArgs, ...runtimeArgs, '--sign', identity, appCliPath],
    { dryRun, env },
  )
  runCodesign(
    [
      '--force',
      ...timestampArgs,
      ...runtimeArgs,
      '--sign',
      identity,
      '--entitlements',
      appexEntitlements,
      appexPath,
    ],
    { dryRun, env },
  )
  runCodesign(
    [
      '--force',
      ...timestampArgs,
      ...runtimeArgs,
      '--sign',
      identity,
      '--entitlements',
      updaterEntitlements,
      updaterXpcPath,
    ],
    { dryRun, env },
  )
  runCodesign(
    [
      '--force',
      ...timestampArgs,
      ...runtimeArgs,
      '--sign',
      identity,
      '--entitlements',
      appEntitlements,
      appPath,
    ],
    { dryRun, env },
  )
  run('codesign', ['--verify', '--deep', '--strict', appPath], { dryRun })
  if (!dryRun) {
    for (const [label, path] of [
      ['Iris Drive.app', appPath],
      ['File Provider', appexPath],
      ['Updater XPC service', updaterXpcPath],
      ['app idrive', appCliPath],
      ['macOS core dylib', frameworkDylibPath],
    ]) {
      if (path === appexPath && !existsSync(appexPath)) continue
      assertSignedTeam(spawnSync('codesign', ['-dv', '--verbose=4', path], { encoding: 'utf8' }).stderr, teamId, label)
    }
  }
  notarizeMacosApp({ appPath, signingDir, env, dryRun })

  const dmgPath = join(distDir, `iris-drive-${tag}-macos-arm64.dmg`)
  if (!dryRun) {
    mkdirSync(distDir, { recursive: true })
    rmSync(dmgPath, { force: true })
  }
  createMacosDmg({ appPath, dmgPath, dryRun, env, repoRoot, run })
  runCodesign(['--force', ...timestampArgs, '--sign', identity, dmgPath], { dryRun, env })
  run('codesign', ['--verify', '--strict', dmgPath], { dryRun })
  submitMacosNotarization({ artifactPath: dmgPath, env, dryRun })
  stapleMacosArtifact({ artifactPath: dmgPath, dryRun })
  const updaterArchivePath = join(distDir, `iris-drive-${tag}-macos-arm64.app.tar.gz`)
  if (!dryRun) {
    rmSync(updaterArchivePath, { force: true })
  }
  run(
    'tar',
    [
      ...normalizedTarOwnerArgs(),
      '-czf',
      updaterArchivePath,
      '-C',
      dirname(appPath),
      basename(appPath),
    ],
    { dryRun },
  )
  run(
    macosReleaseSmokeCommand({ env, repoRoot }),
    ['--app', appPath, '--archive', updaterArchivePath, '--dmg', dmgPath],
    { dryRun, env },
  )
}

function buildLinuxArtifacts({ env, tag, dryRun }) {
  if (!dryRun && process.platform !== 'linux') {
    throw new SkipStepError('Linux release artifacts must be built on Linux.')
  }
  if (!dryRun && !commandExists('cargo-deb')) {
    throw new Error('Missing cargo-deb; install it before building Linux release artifacts.')
  }
  const targetTriple = 'x86_64-unknown-linux-gnu'
  const sharedTargetDir = cargoTargetDir(env)
  const sharedCargoEnv = { ...env, CARGO_TARGET_DIR: sharedTargetDir }
  const cliPath = join(sharedTargetDir, targetTriple, 'release', 'idrive')
  run('cargo', ['build', '--locked', '--release', '--target', targetTriple, '-p', 'idrive'], { dryRun, env: sharedCargoEnv })
  if (!dryRun) assertNoPrivateBuildMetadata([cliPath], env, { repoRoot })
  packageUnixCliTarball({ binaryPath: cliPath, distDir, env, run, targetTriple, tag, dryRun })
  run(
    'cargo',
    ['build', '--locked', '--release', '--target', targetTriple, '--manifest-path', join(repoRoot, 'linux', 'Cargo.toml')],
    { dryRun, env: sharedCargoEnv },
  )
  const linuxAppPath = join(sharedTargetDir, targetTriple, 'release', 'iris-drive')
  if (!dryRun) assertNoPrivateBuildMetadata([linuxAppPath], env, { repoRoot })
  stageLinuxDebLauncher({ env, dryRun })
  stageLinuxDebBinary({ sourcePath: linuxAppPath, name: 'iris-drive', dryRun })
  const debPath = join(repoRoot, 'linux', 'target', 'debian', `iris-drive-${tag}-linux-x64.deb`)
  const debEnv = { ...env }
  delete debEnv.CARGO_TARGET_DIR
  if (!dryRun) mkdirSync(dirname(debPath), { recursive: true })
  run('cargo', ['deb', '--no-build', '--output', debPath], { cwd: join(repoRoot, 'linux'), dryRun, env: debEnv })
  if (!dryRun) {
    if (!existsSync(debPath)) throw new Error('Expected Linux .deb output was not produced.')
    run('node', [join(repoRoot, 'scripts', 'verify-linux-deb-license.mjs'), debPath, join(repoRoot, 'LICENSE')], { env })
    mkdirSync(distDir, { recursive: true })
    copyFileSync(debPath, join(distDir, basename(debPath)))
  }
}

function androidSigningIsComplete(env) {
  return Boolean(
    env.ANDROID_KEYSTORE_PATH &&
      env.ANDROID_KEYSTORE_PASSWORD &&
      env.ANDROID_KEY_ALIAS &&
      env.ANDROID_KEY_PASSWORD,
  )
}

function androidKeystorePath(env) {
  const value = String(env.ANDROID_KEYSTORE_PATH ?? '').trim()
  return value ? resolve(repoRoot, value) : ''
}

function resolveIosAscAuth(env) {
  const auth = ascAuth(env)
  return { ...auth, keyPath: auth.keyPath ? resolve(repoRoot, auth.keyPath) : '' }
}

function validateFinalReleaseBuildInputs({ env, steps }) {
  const missing = []
  if (steps.includes('macos')) {
    missing.push(...validateMacosNotaryInputs(env))
  }
  if (steps.includes('android') && !androidSigningIsComplete(env)) {
    missing.push(
      'Android signing inputs: ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS, ANDROID_KEY_PASSWORD',
    )
  }
  if (steps.includes('android') && androidSigningIsComplete(env)) {
    const keystorePath = androidKeystorePath(env)
    if (!existsSync(keystorePath)) {
      missing.push(`Android keystore file not found: ${keystorePath}`)
    }
  }
  if (steps.includes('ios')) {
    const asc = resolveIosAscAuth(env)
    missing.push(...asc.problems.map(problem => `App Store Connect for iOS TestFlight: ${problem}`))
    if (asc.keyPath && !existsSync(asc.keyPath)) {
      missing.push(`App Store Connect API key file not found: ${asc.keyPath}`)
    }
  }
  if (missing.length > 0) {
    throw new Error(`Missing final release input(s): ${missing.join('; ')}`)
  }
}

function readProjectReleasePolicy() {
  const policy = JSON.parse(readFileSync(releasePolicyPath, 'utf8'))
  if (policy?.windows?.signing !== 'unsigned') {
    throw new Error('release-policy.json must set windows.signing to "unsigned"')
  }
  return policy
}

function resolveAppStoreNotesPath(env, tag) {
  const explicit = String(env.IRIS_DRIVE_APP_STORE_NOTES_PATH ?? '').trim()
  if (explicit) return resolve(repoRoot, explicit)
  const { version } = releaseVersionInfo(tag)
  return join(repoRoot, 'artifacts', `release-${version}`, 'notes', 'store-notes.json')
}

function validateFinalPublishInputs({ env, tag, skipZapstore, skipUmbrel, skipAppStore, dryRun }) {
  const missing = []
  if (!skipZapstore) {
    if (!resolveZapstoreSignWith(env)) missing.push('Missing Zapstore signing key; set SIGN_WITH or NOSTR_KEY_PATH in .env.zapstore.local')
    if (!existsSync(join(repoRoot, 'zapstore.yaml'))) missing.push('Missing zapstore.yaml; cannot publish Zapstore release')
    if (!commandExists('zsp')) missing.push('Missing zsp; cannot publish Zapstore release')
  }
  if (!skipUmbrel) {
    try {
      preflightUmbrelPublication({ dryRun, imageRepo: env.IRIS_DRIVE_UMBREL_IMAGE_REPO || 'ghcr.io/mmalmi/iris-drive-umbrel' })
    } catch (error) {
      missing.push(error instanceof Error ? error.message : String(error))
    }
  }
  if (!skipAppStore) {
    const asc = resolveIosAscAuth(env)
    missing.push(...asc.problems.map(problem => `App Store Connect for App Store submission: ${problem}`))
    if (asc.keyPath && !existsSync(asc.keyPath)) {
      missing.push(`App Store Connect API key file not found: ${asc.keyPath}`)
    }
    const notesPath = resolveAppStoreNotesPath(env, tag)
    if (!existsSync(notesPath)) {
      missing.push(`Missing App Store release notes: ${notesPath} (set IRIS_DRIVE_APP_STORE_NOTES_PATH or pass --skip-app-store)`)
    }
  }
  if (missing.length > 0) throw new Error(`Missing final publish input(s): ${missing.join('; ')}`)
}

function buildAndroidArtifacts({ env, tag, dryRun }) {
  if (!dryRun && !commandExists('cargo-ndk')) {
    throw new Error('Missing cargo-ndk; install it before building Android release artifacts.')
  }
  const signed = androidSigningIsComplete(env)
  if (!dryRun && !signed && String(env.IRIS_DRIVE_ALLOW_UNSIGNED_ANDROID ?? '').trim() !== '1') {
    throw new Error(
      'Android release signing is not configured. Set ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS, and ANDROID_KEY_PASSWORD.',
    )
  }
  const releaseVersion = releaseVersionInfo(tag)
  run(
    'bash',
    [
      join(repoRoot, 'tools', 'run-android'),
      `-PirisDriveVersionName=${releaseVersion.version}`,
      `-PirisDriveVersionCode=${releaseVersion.build}`,
      'clean',
      ':app:assembleRelease',
      ':app:bundleRelease',
    ],
    {
      env,
      dryRun,
    },
  )
  if (!dryRun) {
    assertNoPrivateBuildMetadata(
      [join(repoRoot, 'android/app/src/main/jniLibs/arm64-v8a/libiris_drive_app_core.so')],
      env,
      { repoRoot },
    )
  }
  const apkPath = findFirstFile(
    join(repoRoot, 'android', 'app', 'build', 'outputs', 'apk', 'release'),
    (entry) => entry.endsWith('.apk'),
  )
  const aabPath = findFirstFile(
    join(repoRoot, 'android', 'app', 'build', 'outputs', 'bundle', 'release'),
    (entry) => entry.endsWith('.aab'),
  )
  if (!dryRun) {
    if (!apkPath || !aabPath) {
      throw new Error('Expected Android APK/AAB outputs were not produced.')
    }
    assertZipEntriesEqualFiles(
      [
        [join(repoRoot, 'LICENSE'), apkPath, 'assets/LICENSE'],
        [join(repoRoot, 'LICENSE'), aabPath, 'base/assets/LICENSE'],
      ],
      'Android release license validation failed.',
    )
    const suffix = signed ? '' : '-unsigned'
    mkdirSync(distDir, { recursive: true })
    copyFileSync(apkPath, join(distDir, `iris-drive-${tag}-android-arm64${suffix}.apk`))
    copyFileSync(aabPath, join(distDir, `iris-drive-${tag}-android-arm64${suffix}.aab`))
  }
}

function buildWindowsArtifacts({ env, tag, dryRun }) {
  if (!dryRun && process.platform !== 'win32') {
    throw new SkipStepError('Windows release artifacts must be built on Windows.')
  }
  const args = [
    '-NoProfile',
    '-ExecutionPolicy',
    'Bypass',
    '-File',
    join(repoRoot, 'scripts', 'windows-publish.ps1'),
    '-Configuration',
    'Release',
    '-Installer',
    '-Tag',
    tag,
    '-OutputDir',
    distDir,
  ]
  run('powershell.exe', args, { dryRun, env })
  const cliPath = join(repoRoot, 'target', 'release', 'idrive.exe')
  const windowsLicensePath = join(repoRoot, 'LICENSE')
  const cliZipPath = join(distDir, `idrive-${tag}-x86_64-pc-windows-msvc.zip`)
  const expectedInstallerPath = join(distDir, `iris-drive-${tag}-windows-x64-setup.exe`)
  if (!dryRun) {
    if (!existsSync(windowsLicensePath)) {
      throw new Error('Missing Windows CLI license: LICENSE')
    }
    assertNoPrivateBuildMetadata(
      [cliPath, join(repoRoot, 'target', 'release', 'iris_drive_app_core.dll'), windowsLicensePath],
      env,
      { repoRoot },
    )
    assertZipEntriesEqualFiles(
      [[cliPath, cliZipPath, 'idrive.exe'], [windowsLicensePath, cliZipPath, 'LICENSE']],
      'Windows CLI archive validation failed.',
    )
    const publishDir = join(repoRoot, 'windows', 'bin', 'Release', 'net8.0-windows', 'win-x64', 'publish')
    const appArchive = join(distDir, `iris-drive-${tag}-windows-x64.zip`)
    const archiveEntries = []
    function collectPayload(directory, prefix = '') {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const name = prefix + entry.name
        const path = join(directory, entry.name)
        if (entry.isDirectory()) collectPayload(path, `${name}/`)
        else if (entry.isFile()) archiveEntries.push([path, appArchive, name])
        else throw new Error('Unsupported Windows payload entry')
      }
    }
    collectPayload(publishDir)
    assertZipEntriesEqualFiles(archiveEntries, 'Windows app archive validation failed.')
    if (!existsSync(expectedInstallerPath)) {
      throw new Error(`Missing Windows installer: ${expectedInstallerPath}`)
    }
  }
}

function buildIosTestFlight({ env, tag, dryRun }) {
  if (!dryRun && process.platform !== 'darwin') {
    throw new SkipStepError('iOS TestFlight builds must be created on macOS.')
  }
  const channels = resolveIosTestFlightChannels(env)
  const releaseVersion = releaseVersionInfo(tag)
  const publicTestFlight = channels.includes('public')
  const command = publicTestFlight ? 'ios-testflight-public' : 'ios-testflight'
  const betaNotesPath = join(repoRoot, 'artifacts', `release-${releaseVersion.version}`, 'notes', 'beta-notes.txt')
  const whatsNew = String(env.IRIS_DRIVE_TESTFLIGHT_WHATS_NEW ?? '').trim()
    || (existsSync(betaNotesPath) ? readFileSync(betaNotesPath, 'utf8').trim() : '')
  console.log(`iOS TestFlight version: ${releaseVersion.version} (${releaseVersion.build})`)
  run('bash', [join(repoRoot, 'scripts', 'ios-build'), command], {
    dryRun,
    env: {
      ...env,
      IRIS_DRIVE_IOS_INTERNAL_ONLY: env.IRIS_DRIVE_IOS_INTERNAL_ONLY ?? 'false',
      IRIS_DRIVE_IOS_TESTFLIGHT_CHANNELS: channels.join(','),
      IRIS_DRIVE_IOS_MARKETING_VERSION: releaseVersion.version,
      IRIS_DRIVE_IOS_BUILD_NUMBER: releaseVersion.build,
      ...(whatsNew ? { IRIS_DRIVE_TESTFLIGHT_WHATS_NEW: whatsNew } : {}),
      IRIS_DRIVE_RELEASE_TAG: tag,
    },
  })
}

function resolveIosTestFlightChannels(env) {
  const rawChannels = String(env.IRIS_DRIVE_IOS_TESTFLIGHT_CHANNELS ?? '').trim()
  if (rawChannels) {
    const channels = [...new Set(splitCsv(rawChannels))]
    const unknown = channels.filter((channel) => !['internal', 'public'].includes(channel))
    if (unknown.length > 0) {
      throw new Error(`Unknown iOS TestFlight channel(s): ${unknown.join(', ')}`)
    }
    if (channels.length === 0) {
      throw new Error('IRIS_DRIVE_IOS_TESTFLIGHT_CHANNELS did not name any channels')
    }
    return channels
  }
  const internalOnly = ['0', 'false', 'no', 'off'].includes(String(env.IRIS_DRIVE_IOS_PUBLIC_TESTFLIGHT ?? '').trim().toLowerCase())
  return internalOnly ? ['internal'] : ['internal', 'public']
}

function buildReleaseArtifacts({ env, tag, options }) {
  env = releaseRustBuildEnvironment(env, { repoRoot })
  const steps = selectedBuildSteps(options)
  const signedAndroid = androidSigningIsComplete(env)
  console.log(`Release build steps: ${steps.join(', ') || '(none)'}`)
  console.log(
    `Planned dist artifacts: ${plannedReleaseAssetNames(tag, steps, { signedAndroid }).join(', ') || '(none)'}`,
  )
  const builders = new Map([
    ['platform-versions', () => syncPlatformVersions({ tag, dryRun: options.dryRun })],
    ['macos', () => buildMacosArtifacts({ env, tag, dryRun: options.dryRun })],
    ['linux', () => buildLinuxArtifacts({ env, tag, dryRun: options.dryRun })],
    ['windows', () => buildWindowsArtifacts({ env, tag, dryRun: options.dryRun })],
    ['android', () => buildAndroidArtifacts({ env, tag, dryRun: options.dryRun })],
    ['ios', () => buildIosTestFlight({ env, tag, dryRun: options.dryRun })],
  ])
  for (const step of steps) {
    const builder = builders.get(step)
    if (!builder) {
      throw new Error(`Unknown release build step: ${step}`)
    }
    try {
      builder()
    } catch (error) {
      if (error instanceof SkipStepError && options.allowPartial) {
        console.warn(`Skipping ${step}: ${error.message}`)
        continue
      }
      throw error
    }
  }
}

function syncPlatformVersions({ tag, dryRun }) {
  const targets = [
    { path: rootCargoToml, bump: bumpWorkspaceVersion },
    { path: join(repoRoot, 'haps.toml'), bump: bumpHapsManifestVersions },
    { path: join(repoRoot, 'linux', 'Cargo.toml'), bump: bumpCargoPackageVersion },
    { path: join(repoRoot, 'macos', 'project.yml'), bump: bumpXcodegenProjectVersions },
    { path: join(repoRoot, 'ios', 'project.yml'), bump: bumpXcodegenProjectVersions },
    { path: join(repoRoot, 'macos', 'IrisDriveMac.xcodeproj', 'project.pbxproj'), bump: bumpPbxprojReleaseVersions },
    { path: join(repoRoot, 'ios', 'IrisDriveIOS.xcodeproj', 'project.pbxproj'), bump: bumpPbxprojReleaseVersions },
    { path: join(repoRoot, 'umbrel', 'umbrel-app.yml'), bump: bumpUmbrelManifestVersion },
    { path: join(repoRoot, 'web', 'control-panel', 'package.json'), bump: bumpPackageJsonVersion },
  ]
  const updated = []
  for (const { path, bump } of targets) {
    if (!existsSync(path)) {
      continue
    }
    const original = readFileSync(path, 'utf8')
    const next = bump(original, tag)
    if (next === original) {
      continue
    }
    if (!dryRun) {
      writeFileSync(path, next)
    }
    updated.push(path.replace(`${repoRoot}/`, ''))
  }
  if (updated.length > 0) {
    console.log(`Synced platform versions to ${tag}: ${updated.join(', ')}`)
  } else {
    console.log(`Platform versions already at ${tag}`)
  }
}

function collectReleaseAssetPaths(assetDir, tag) {
  if (!existsSync(assetDir)) {
    return []
  }
  const allowed = new Set(canonicalReleaseAssetNames(tag))
  return readdirSync(assetDir)
    .sort()
    .filter((entry) => allowed.has(entry))
    .map((entry) => join(assetDir, entry))
    .filter((path) => lstatSync(path).isFile())
}

function resolveReleaseCommit(tag, dryRun) {
  if (dryRun) {
    return tag
  }
  return run('git', ['rev-parse', 'HEAD'], { capture: true, dryRun }) || 'HEAD'
}

function stageRelease({
  tag,
  commit,
  assetDir,
  stageDir,
  draft,
  dryRun,
  plannedAssetNames = [],
  requireCompleteAppRelease = false,
}) {
  const assetDirNames = existsSync(assetDir) ? readdirSync(assetDir) : []
  const assetPaths = collectReleaseAssetPaths(assetDir, tag)
  const assetNames = assetPaths.map((assetPath) => basename(assetPath))
  const hasPlannedDryRunAssets = dryRun && plannedAssetNames.length > 0
  if (requireCompleteAppRelease && !hasPlannedDryRunAssets) {
    validateCanonicalReleaseAssetSet(tag, assetNames, assetDirNames)
  }
  const validationNames = hasPlannedDryRunAssets
    ? plannedAssetNames
    : assetNames.length > 0
      ? assetNames
      : plannedAssetNames
  validateReleaseAssetSet(validationNames, {
    requireCompleteAppRelease,
  })
  if (hasPlannedDryRunAssets) {
    console.log(`Would stage ${plannedAssetNames.length} planned asset(s) into ${stageDir}`)
    return
  }
  if (assetPaths.length === 0) {
    throw new Error(`No dist assets found for ${tag} in ${assetDir}`)
  }
  if (dryRun) {
    console.log(`Would stage ${assetPaths.length} asset(s) into ${stageDir}`)
    return
  }

  rmSync(stageDir, { recursive: true, force: true })
  mkdirSync(join(stageDir, 'assets'), { recursive: true })
  const stagedAssetPaths = []
  for (const assetPath of assetPaths) {
    const stagedPath = join(stageDir, 'assets', basename(assetPath))
    linkOrCopyFile(assetPath, stagedPath)
    stagedAssetPaths.push(stagedPath)
  }
  const createdAt = Math.floor(Date.now() / 1000)
  const manifest = buildReleaseManifest({
    tag,
    commit,
    createdAt,
    assetPaths: stagedAssetPaths,
    draft,
  })
  for (const [fileName, text] of buildReleaseManifestFiles(manifest)) {
    writeFileSync(join(stageDir, fileName), text)
  }
  writeFileSync(
    join(stageDir, 'notes.md'),
    renderReleaseNotes({
      tag,
      commit,
      assetNames: stagedAssetPaths.map((assetPath) => basename(assetPath)),
    }),
  )
}

function publishRelease({ stageDir, releaseTree, tag, draft, dryRun, env = process.env, provider }) {
  return withIsolatedPublishStore(env, dryRun, (storeEnv) => {
    // Drive 0.1.39 needs 32-byte CHK keys for both the release assets and their parent tree.
    const addOutput = run('htree', ['add', '--legacy-keys', stageDir], { capture: true, dryRun, env: storeEnv })
    const match = addOutput.match(/^\s*url:\s*(\S+)/m)
    if (!dryRun && !match) throw new Error('Could not parse htree add output for release CID')
    const cid = dryRun ? 'dry-run' : match[1]
    const args = ['release', 'publish', releaseTree, tag, cid, '--legacy-keys', ...(draft ? ['--draft'] : [])]
    // The signed head goes to the always-on release-head provider (and its legacy relays).
    const publishEnv = dryRun ? storeEnv : providerPublishEnv(storeEnv, provider)
    const publishOutput = run('htree', args, { capture: !dryRun, dryRun, env: publishEnv })
    if (publishOutput) console.log(publishOutput)
    const npubMatch = publishOutput.match(/Published release:\s*htree:\/\/([^/\s]+)\//)
    return {
      cid,
      root: publishOutput.match(/^Release tree root:\s*(\S+)$/m)?.[1],
      npub: dryRun ? String(storeEnv.IRIS_DRIVE_RELEASE_NPUB ?? 'npub1example').trim() : (npubMatch?.[1] ?? ''),
    }
  })
}

function releaseResolverRefreshBaseUrls(env) {
  const configured = String(env.IRIS_DRIVE_RELEASE_RESOLVER_REFRESH_BASE_URLS ?? '').trim()
  if (/^(0|false|no|off|none)$/i.test(configured)) {
    return []
  }
  return splitCsv(configured || 'https://cdn.iris.to')
}

function publicReleaseManifestUrl(baseUrl, npub, releaseTree) {
  return `${baseUrl.replace(/\/+$/, '')}/${npub}/${encodeURIComponent(releaseTree)}/latest/release.json`
}

function refreshPublicReleaseResolvers({ env, npub, releaseTree, tag, dryRun }) {
  const baseUrls = releaseResolverRefreshBaseUrls(env)
  if (baseUrls.length === 0) {
    return
  }
  if (!npub) {
    throw new Error('Could not determine release npub for public resolver refresh.')
  }
  const encodedTree = encodeURIComponent(releaseTree)
  for (const rawBaseUrl of baseUrls) {
    const baseUrl = rawBaseUrl.replace(/\/+$/, '')
    const refreshUrl = `${baseUrl}/api/resolve/${npub}/${encodedTree}?refresh=1`
    const manifestUrl = publicReleaseManifestUrl(baseUrl, npub, releaseTree)
    const refreshBody = run(
      'curl',
      ['--fail', '--location', '--silent', '--show-error', '--max-time', '30', refreshUrl],
      { capture: !dryRun, dryRun },
    )
    if (dryRun) {
      console.log(`Would verify public release manifest ${manifestUrl}`)
      continue
    }
    const refreshed = JSON.parse(refreshBody)
    console.log(
      `Refreshed public release resolver ${baseUrl}: ${refreshed.hash ?? refreshed.cid ?? 'ok'}`,
    )
    const manifestBody = run(
      'curl',
      ['--fail', '--location', '--silent', '--show-error', '--max-time', '30', manifestUrl],
      { capture: true },
    )
    const manifest = JSON.parse(manifestBody)
    const manifestTag = normalizeTag(String(manifest.tag ?? manifest.version ?? ''))
    if (manifestTag !== normalizeTag(tag)) {
      throw new Error(
        `Public release manifest at ${manifestUrl} is stale: expected ${tag}, got ${manifestTag}`,
      )
    }
    console.log(`Verified public release manifest ${manifestUrl} -> ${manifestTag}`)
  }
}

function resolveZapstoreSignWith(env) {
  const direct = String(env.SIGN_WITH ?? '').trim()
  if (direct) {
    return direct
  }
  const keyPath = String(env.NOSTR_KEY_PATH ?? '').trim()
  if (!keyPath || !existsSync(keyPath)) {
    return ''
  }
  return readFileSync(keyPath, 'utf8').trim()
}

async function publishZapstore({ env, tag, assetDir, dryRun, plannedAssetNames = [] }) {
  const signWith = resolveZapstoreSignWith(env)
  const zapstoreYaml = join(repoRoot, 'zapstore.yaml')
  const normalizedTag = normalizeTag(tag)
  const apkName = `iris-drive-${normalizedTag}-android-arm64.apk`
  const plan = buildZapstorePublishPlan({
    tag: normalizedTag,
    assetDir,
    distDir,
    apkExists: existsSync(join(assetDir, apkName)) || (dryRun && plannedAssetNames.includes(apkName)),
    zspAvailable: commandExists('zsp'),
    signWith,
    zapstoreYamlExists: existsSync(zapstoreYaml),
  })
  if (dryRun) {
    console.log(`Would publish ${plan.apkName} to Zapstore`)
    return
  }
  mkdirSync(distDir, { recursive: true })
  linkOrCopyFile(plan.apkPath, plan.releaseSourcePath)
  await runCommandAsync(
    'zsp',
    ['publish', '--quiet', '--skip-preview', '--overwrite-release', zapstoreYaml],
    {
      cwd: repoRoot,
      dryRun,
      env: { ...env, SIGN_WITH: plan.signWith },
    },
  )
}

async function publishAppStore({ env, tag, dryRun }) {
  const { version, build } = releaseVersionInfo(tag)
  const buildNumber = String(env.IRIS_DRIVE_IOS_BUILD_NUMBER ?? '').trim() || build
  const notesPath = resolveAppStoreNotesPath(env, tag)
  if (dryRun) {
    console.log(`Would submit Iris Drive ${version} (${buildNumber}) to App Store Review (${notesPath})`)
    return
  }
  await runCommandAsync('bash', [join(repoRoot, 'scripts', 'app-store'), 'submit'], {
    cwd: repoRoot,
    dryRun,
    env: {
      ...env,
      IRIS_DRIVE_IOS_MARKETING_VERSION: version,
      IRIS_DRIVE_IOS_BUILD_NUMBER: buildNumber,
      IRIS_DRIVE_APP_STORE_NOTES_PATH: notesPath,
    },
  })
}

async function main() {
  const options = parseArgs(process.argv.slice(2))
  const env = loadReleaseEnv({
    repoRoot, provisioningFile: join(distDir, 'macos', 'provisioning.env'), envFiles: options.envFiles,
  })
  const releasePolicy = readProjectReleasePolicy()
  const tag = options.tag || readWorkspaceVersionTag(readFileSync(rootCargoToml, 'utf8'))
  const releaseTree = options.releaseTree || env.IRIS_DRIVE_RELEASE_TREE || 'releases/iris-drive'
  const assetDir = options.assetDir || join(repoRoot, 'dist')
  const stageDir =
    options.stageDir || join(os.tmpdir(), `iris-drive-release-${tag.replace(/[^\w.-]/g, '_')}`)
  const commit = resolveReleaseCommit(tag, options.dryRun)
  const meshGate = { repoRoot, tag, commit, receiptPath: env.IRIS_STACK_GATE_RECEIPT }
  let catalogReceipt
  const buildSteps = selectedBuildSteps(options)
  const signedAndroid = androidSigningIsComplete(env)
  const plannedAssetNames = options.build
    ? plannedReleaseAssetNames(tag, buildSteps, { signedAndroid })
    : []

  console.log(`Release tag: ${tag}`)
  console.log(`Release tree: ${releaseTree}`)
  console.log(`Asset dir: ${assetDir}`)
  console.log(`Stage dir: ${stageDir}`)
  console.log(`Windows release signing: ${releasePolicy.windows.signing}`)

  if (options.publish && !options.draft) {
    if (options.build) validateFinalReleaseBuildInputs({ env, steps: buildSteps })
    validateFinalPublishInputs({
      env,
      tag,
      skipZapstore: options.skipZapstore,
      skipUmbrel: options.skipUmbrel,
      skipAppStore: options.skipAppStore,
      dryRun: options.dryRun,
    })
    if (!options.dryRun) {
      requireMeshRelease(meshGate)
      catalogReceipt = readNativeCatalogReceipt(env.IRIS_DRIVE_CATALOG_GATE_RECEIPT, commit)
    }
  }
  const toolEnv = options.publish ? releaseToolsEnv({ env, dryRun: options.dryRun }) : env

  if (options.build) {
    buildReleaseArtifacts({ env, tag, options })
    if (!options.publish) {
      return
    }
  }

  stageRelease({
    tag,
    commit,
    assetDir,
    stageDir,
    draft: options.publish ? options.draft : true,
    dryRun: options.dryRun,
    plannedAssetNames,
    requireCompleteAppRelease: options.publish && !options.draft,
  })

  if (options.publish) {
    if (!options.draft && !options.dryRun) requireMeshRelease(meshGate)
    const provider = requireProviderReady({ env: toolEnv, dryRun: options.dryRun })
    if (catalogReceipt) {
      const linuxCli = `idrive-${tag}-x86_64-unknown-linux-gnu.tar.gz`
      await verifyNativeCatalogArchive(catalogReceipt, join(stageDir, 'assets', linuxCli))
    }
    const hapsArgs = ['import-release', stageDir, '--config', join(repoRoot, 'haps-release.json'), '--tag', tag]
    if (!options.draft) {
      run('haps', [...hapsArgs, '--check'], { env: toolEnv, dryRun: options.dryRun })
      run('haps', [...hapsArgs, '--publish-source'], { env: toolEnv, dryRun: options.dryRun })
    }
    const published = publishRelease({
      stageDir,
      releaseTree,
      tag,
      draft: options.draft,
      dryRun: options.dryRun,
      env: toolEnv,
      provider,
    })
    console.log(
      `Published ${options.draft ? 'draft ' : ''}${tag} to ${releaseTree} via ${published.cid}`,
    )
    verifyProviderHead({ provider, npub: published.npub, releaseTree, root: published.root, dryRun: options.dryRun })
    if (!options.draft) {
      verifyPublishedMeshUpdate({ env, npub: published.npub, releaseTree, tag, root: published.root, dryRun: options.dryRun })
      refreshPublicReleaseResolvers({
        env,
        npub: published.npub,
        releaseTree,
        tag,
        dryRun: options.dryRun,
      })
    }
    if (!options.draft) {
      const publishers = [
        () => runCommandAsync('haps', [...hapsArgs, '--publish'], { cwd: repoRoot, env: toolEnv, dryRun: options.dryRun }),
        ...(!options.skipZapstore ? [() => publishZapstore({ env, tag, assetDir, dryRun: options.dryRun, plannedAssetNames })] : []),
        ...(!options.skipUmbrel ? [() => publishUmbrelFromReleaseEnv({ env, tag, assetDir, dryRun: options.dryRun })] : []),
        ...(!options.skipAppStore ? [() => publishAppStore({ env, tag, dryRun: options.dryRun })] : []),
      ]
      if (options.dryRun) { for (const publish of publishers) await publish() }
      else await Promise.all(publishers.map((publish) => publish()))
    }
  } else if (!options.dryRun) {
    console.log(`Staged ${tag} at ${stageDir}`)
  }
}

try {
  await main()
} catch (error) {
  console.error(`error: ${error.message}`)
  process.exit(1)
}
