#!/usr/bin/env node
import { spawnSync, execFileSync } from 'node:child_process'
import { cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { homedir } from 'node:os'
import { pathToFileURL, fileURLToPath } from 'node:url'
import { archiveDigest } from './hosted-product-receipt.mjs'

const root = resolve(process.env.SOURCE_ROOT)
const platform = process.env.PRODUCT_PLATFORM
const commit = process.env.SOURCE_COMMIT
const allowed = ['macos-release', 'macos-debug', 'ios-release', 'ios-device-debug', 'ios-sim-debug',
  'ios-sim-release', 'android', 'linux', 'windows']
if (!allowed.includes(platform) || !/^[0-9a-f]{40}$/.test(commit)) throw new Error('Invalid build input')
const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim()
if (git('rev-parse', 'HEAD') !== commit || git('status', '--porcelain', '--untracked-files=all')) {
  throw new Error('Build requires the exact clean source checkout')
}
const tree = git('rev-parse', 'HEAD^{tree}')
const helper = await import(pathToFileURL(join(root, 'scripts/release-build-hygiene.mjs')))
const release = await import(pathToFileURL(join(root, 'scripts/local-release-lib.mjs')))
const version = release.readWorkspaceVersionTag(readFileSync(join(root, 'Cargo.toml'), 'utf8')).slice(1)
const output = resolve(process.env.PRODUCT_OUTPUT)
const payload = join(output, 'payload')
const iosSdkCheck = fileURLToPath(new URL('./check-ios-release-sdk.py', import.meta.url))
mkdirSync(payload, { recursive: true })
const buildJobs = /^\d+$/.test(String(process.env.CARGO_BUILD_JOBS ?? ''))
  ? String(process.env.CARGO_BUILD_JOBS) : '2'
let env = helper.releaseRustBuildEnvironment({ ...process.env,
  CARGO_BUILD_JOBS: buildJobs, CARGO_INCREMENTAL: '0', CARGO_PROFILE_DEV_DEBUG: '0',
  CARGO_PROFILE_TEST_DEBUG: '0', CARGO_PROFILE_RELEASE_DEBUG: '0',
  MACOSX_DEPLOYMENT_TARGET: '14.0', IPHONEOS_DEPLOYMENT_TARGET: '17.0',
}, { repoRoot: root })
function run(command, args, options = {}) {
  console.log(`Running ${command} ${args.join(' ')}`)
  const result = spawnSync(command, args, { cwd: root, stdio: 'inherit', env, ...options })
  if (result.status !== 0) throw new Error(`${command} failed: ${result.status ?? result.error}`)
}
function files(path) {
  return readdirSync(path, { withFileTypes: true }).flatMap(entry => {
    const item = join(path, entry.name)
    return entry.isDirectory() ? files(item) : entry.isFile() ? [item] : []
  })
}
if (platform.startsWith('macos') || platform.startsWith('ios')) {
  const mac = platform.startsWith('macos')
  const simulator = platform.startsWith('ios-sim')
  const debug = platform.endsWith('debug')
  const store = platform === 'ios-release'
  const configuration = debug ? 'Debug' : 'Release'
  const target = mac ? 'aarch64-apple-darwin' : simulator ? 'aarch64-apple-ios-sim' : 'aarch64-apple-ios'
  env = { ...env, CARGO_TARGET_DIR: join(root, 'target') }
  if (store) run('python3', [iosSdkCheck, 'selected'])
  const args = ['build', '--locked', '--target', target, '-p', mac ? 'iris-drive-macos-core' : 'iris-drive-app-core']
  if (mac) args.push('-p', 'idrive')
  if (!debug) args.push('--release')
  run('cargo', args)
  const rust = join(env.CARGO_TARGET_DIR, target, debug ? 'debug' : 'release')
  const library = join(rust, mac ? 'libiris_drive_macos_core.dylib' : 'libiris_drive_app_core.a')
  helper.assertNoPrivateBuildMetadata(mac ? [library, join(rust, 'idrive')] : [library], env, { repoRoot: root })
  const project = mac ? 'macos' : 'ios'
  const name = mac ? 'IrisDriveMac' : 'IrisDriveIOS'
  run('xcodegen', ['generate'], { cwd: join(root, project) })
  // dsymutil records its input binary path independently of compiler prefix maps.
  // Match the established iOS archive build's anonymous temporary directory.
  const derived = !mac && !simulator
    ? mkdtempSync('/tmp/iris-drive-ios-build-') : join(output, 'DerivedData')
  // Swift assertion filenames are runtime strings, separate from DWARF paths.
  const swift = `$(inherited) -file-prefix-map "${root}=/usr/src/iris-drive" -file-prefix-map "${homedir()}=/usr/src/home" -debug-prefix-map "${root}=/usr/src/iris-drive" -debug-prefix-map "${homedir()}=/usr/src/home"`
  const clang = `$(inherited) "-ffile-prefix-map=${root}=/usr/src/iris-drive" "-fdebug-prefix-map=${root}=/usr/src/iris-drive" "-ffile-prefix-map=${homedir()}=/usr/src/home" "-fdebug-prefix-map=${homedir()}=/usr/src/home"`
  const xcode = ['-project', join(root, project, `${name}.xcodeproj`), '-scheme', name,
    '-configuration', configuration, '-derivedDataPath', derived, '-jobs', buildJobs,
    '-destination', mac ? 'generic/platform=macOS' : simulator ? 'generic/platform=iOS Simulator' : 'generic/platform=iOS',
    'ARCHS=arm64', 'ONLY_ACTIVE_ARCH=YES',
    `CODE_SIGNING_ALLOWED=${simulator ? 'YES' : 'NO'}`,
    `CODE_SIGNING_REQUIRED=${simulator ? 'YES' : 'NO'}`,
    `CODE_SIGN_IDENTITY=${simulator ? '-' : ''}`, 'PROVISIONING_PROFILE_SPECIFIER=',
    `LIBRARY_SEARCH_PATHS=${rust}`, ...(mac ? [] : [`OTHER_LDFLAGS=${library}`]),
    `MARKETING_VERSION=${version}`, `CURRENT_PROJECT_VERSION=${release.buildNumberFromVersion(version)}`,
    `OTHER_SWIFT_FLAGS=${swift}`, `OTHER_CFLAGS=${clang}`, `OTHER_CPLUSPLUSFLAGS=${clang}`,
    'SWIFT_SERIALIZE_DEBUGGING_OPTIONS=NO']
  if (!mac && !simulator) {
    const archive = join(payload, 'IrisDriveIOS.xcarchive')
    run('xcodebuild', [...xcode, '-archivePath', archive, 'archive'])
    if (store) run('python3', [iosSdkCheck, 'archive', archive])
    if (debug) {
      // As with macOS packaging, remove linker debug-map entries containing
      // static-library input paths. This preserves DEBUG hooks and executable code.
      const app = join(archive, 'Products/Applications/Iris Drive.app')
      for (const executable of ['Iris Drive',
        'PlugIns/IrisDriveFileProvider.appex/IrisDriveFileProvider',
        'PlugIns/IrisDriveShareExtension.appex/IrisDriveShareExtension']) {
        run('strip', ['-S', join(app, executable)])
      }
    }
    run('python3', [fileURLToPath(new URL('./check-ios-lmdb-locking.py', import.meta.url)),
      join(archive, 'Products/Applications/Iris Drive.app')])
    helper.assertNoPrivateBuildMetadata(files(archive), env, { repoRoot: root })
    rmSync(derived, { recursive: true })
  } else {
    run('xcodebuild', [...xcode, simulator && debug ? 'build-for-testing' : 'build'])
    const products = join(derived, 'Build/Products')
    if (mac) {
      const appPath = join(products, configuration, 'Iris Drive.app')
      const cliPath = join(rust, 'idrive')
      if (!debug) {
        const { prepareMacosReleaseBinaries } = await import(pathToFileURL(join(root, 'scripts/macos-release-binaries.mjs')))
        prepareMacosReleaseBinaries({ appPath, dylibPath: library, dryRun: false, env, repoRoot: root, run })
      } else {
        mkdirSync(join(appPath, 'Contents/Frameworks'), { recursive: true })
        cpSync(library, join(appPath, 'Contents/Frameworks/libiris_drive_macos_core.dylib'))
      }
      if (debug) {
        run('cargo', ['test', '--locked', '--target', target, '-p', 'iris-drive-app-core', 'app_data::'])
        run('bash', ['scripts/check-macos-profile-isolation.sh', join(appPath, 'Contents/MacOS/idrive')])
      }
      cpSync(appPath, join(payload, 'Iris Drive.app'), { recursive: true })
      cpSync(cliPath, join(payload, 'idrive'))
    } else {
      run('bash', ['-c',
        'source "$1"; iris_drive_ios_assert_simulator_entitlements "$2" "$3"',
        'bash', join(root, 'scripts/ios-simulator-signing.sh'), derived, configuration])
      run('python3', [fileURLToPath(new URL('./check-ios-lmdb-locking.py', import.meta.url)),
        join(products, `${configuration}-iphonesimulator`, 'Iris Drive.app')])
      cpSync(products, join(payload, 'Products'), { recursive: true })
      // Simulator app groups need ad-hoc entitlements. Retain only the small
      // entitlement records used by the existing native smoke assertions.
      const intermediates = join(derived, 'Build/Intermediates.noindex')
      for (const path of files(intermediates).filter(path => path.endsWith('-Simulated.xcent'))) {
        const destination = join(payload, 'Intermediates.noindex', relative(intermediates, path))
        mkdirSync(join(destination, '..'), { recursive: true })
        cpSync(path, destination)
      }
    }
  }
} else if (platform === 'windows') {
  // The hosted MSVC setup exports Platform=x64; MSBuild then changes its
  // publish directory. Keep the ordinary .NET project default used locally.
  for (const name of Object.keys(env)) {
    if (name.toLowerCase() === 'platform') delete env[name]
  }
  const publish = execFileSync('dotnet', ['msbuild', join(root, 'windows/IrisDrive.Windows.csproj'),
    '-nologo', '-getProperty:PublishDir', '-property:Configuration=Release',
    '-property:RuntimeIdentifier=win-x64'], { cwd: root, env, encoding: 'utf8' }).trim()
  const expectedPublish = join(root, 'windows/bin/Release/net8.0-windows/win-x64/publish')
  if (resolve(root, 'windows', publish).toLowerCase() !== expectedPublish.toLowerCase()) {
    throw new Error('The Windows publish directory differs from the canonical package location')
  }
  run('node', [join(root, 'scripts/local-release.mjs'), '--build', '--only', 'windows', '--tag', `v${version}`])
  for (const name of release.plannedReleaseAssetNames(`v${version}`, ['windows'])) {
    cpSync(join(root, 'dist', name), join(payload, name))
  }
  cpSync(join(root, 'windows/bin/Release/net8.0-windows/win-x64/publish'),
    join(payload, 'publish'), { recursive: true })
} else if (platform === 'linux') {
  delete env.CARGO_TARGET_DIR
  run('node', [join(root, 'scripts/local-release.mjs'), '--build', '--only', 'linux', '--tag', `v${version}`])
  for (const name of release.plannedReleaseAssetNames(`v${version}`, ['linux'])) {
    cpSync(join(root, 'dist', name), join(payload, name))
  }
} else {
  env = { ...env, CARGO_TARGET_DIR: join(root, 'target') }
  run('gradle', ['-p', join(root, 'android'), '--no-daemon', `--max-workers=${buildJobs}`,
    `-PirisDriveVersionName=${version}`, `-PirisDriveVersionCode=${release.buildNumberFromVersion(version)}`,
    ':app:assembleRelease', ':app:bundleRelease', ':app:assembleUiTest'])
  helper.assertNoPrivateBuildMetadata([join(root, 'android/app/src/main/jniLibs/arm64-v8a/libiris_drive_app_core.so')], env, { repoRoot: root })
  cpSync(join(root, 'android/app/build/outputs/apk'), join(payload, 'apk'), { recursive: true })
  cpSync(join(root, 'android/app/build/outputs/bundle'), join(payload, 'bundle'), { recursive: true })
}
run('git', ['diff', '--exit-code', '--', 'Cargo.lock', 'linux/Cargo.lock'])
const archive = join(output, `${platform}-products.tar.gz`)
// Windows ships BSD tar; select it explicitly instead of a Git/MSYS tar on PATH.
const tar = platform === 'windows' ? join(env.SystemRoot, 'System32/tar.exe') : 'tar'
const tarOwnerArgs = helper.normalizedTarOwnerArgs(platform === 'windows' ? 'darwin' : process.platform)
run(tar, [...tarOwnerArgs, '-czf', archive, '-C', payload, '.'])
const receipt = { schema: 1, commit, tree, platform, version,
  sourceCleanBeforeBuild: true, signed: false, testsExecuted: false,
  archive: `${platform}-products.tar.gz`, ...await archiveDigest(archive) }
writeFileSync(join(output, 'build-receipt.json'), `${JSON.stringify(receipt, null, 2)}\n`)
