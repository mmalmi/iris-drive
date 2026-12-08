import test from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { fileURLToPath } from 'node:url'

import { prepareMacosReleaseBinaries } from './macos-release-binaries.mjs'

test('macOS release smoke can run on a reserved host with all signed artifacts', () => {
  const result = spawnSync(process.execPath, [
    fileURLToPath(new URL('./local-release.mjs', import.meta.url)),
    '--build', '--dry-run', '--tag', 'v9.9.9', '--only', 'macos',
  ], { encoding: 'utf8', env: { ...process.env,
    IRIS_DRIVE_MACOS_RELEASE_SMOKE_COMMAND: '/test/reserved-macos-smoke',
  } })
  assert.equal(result.status, 0, result.stderr)
  assert.match(result.stdout, /\/test\/reserved-macos-smoke --app .* --archive .* --dmg /)
})

function fixture({
  extension = true,
  updaterXpc = true,
  leakedResource = false,
  staleAppexCli = false,
  prebuiltFramework = false,
} = {}) {
  const root = mkdtempSync(join(tmpdir(), 'iris-drive-macos-binaries-'))
  const appPath = join(root, 'Iris Drive.app')
  const appMacos = join(appPath, 'Contents', 'MacOS')
  const appexMacos = join(
    appPath,
    'Contents',
    'PlugIns',
    'IrisDriveFileProvider.appex',
    'Contents',
    'MacOS',
  )
  const updaterXpcMacos = join(
    appPath,
    'Contents',
    'XPCServices',
    'to.iris.drive.macos.Updater.xpc',
    'Contents',
    'MacOS',
  )
  mkdirSync(appMacos, { recursive: true })
  writeFileSync(join(appMacos, 'Iris Drive'), 'app')
  writeFileSync(join(appMacos, 'idrive'), 'launcher')
  if (extension) {
    mkdirSync(appexMacos, { recursive: true })
    writeFileSync(join(appexMacos, 'IrisDriveFileProvider'), 'extension')
    if (staleAppexCli) {
      writeFileSync(join(appexMacos, 'idrive'), 'stale-duplicate-cli')
    }
  }
  if (updaterXpc) {
    mkdirSync(updaterXpcMacos, { recursive: true })
    writeFileSync(join(updaterXpcMacos, 'to.iris.drive.macos.Updater'), 'updater-xpc')
  }
  if (leakedResource) {
    const resources = join(appPath, 'Contents', 'Resources')
    mkdirSync(resources, { recursive: true })
    writeFileSync(join(resources, 'helper.sh'), `#!/bin/sh\n# ${root}/source.swift\n`)
  }
  let dylibPath = null
  if (prebuiltFramework) {
    const frameworks = join(appPath, 'Contents', 'Frameworks')
    mkdirSync(frameworks, { recursive: true })
    writeFileSync(join(frameworks, 'libiris_drive_macos_core.dylib'), 'prebuilt-dylib')
  } else {
    dylibPath = join(root, 'libiris_drive_macos_core.dylib')
    writeFileSync(dylibPath, 'dylib')
  }
  return { appPath, dylibPath, root }
}

function prepare(paths, { dryRun = false } = {}) {
  const calls = []
  const result = prepareMacosReleaseBinaries({
    ...paths,
    dryRun,
    env: {},
    repoRoot: paths.root,
    run: (command, args) => calls.push([command, ...args]),
  })
  return { calls, result }
}

test('macOS release installs shared dylib, drops stale appex idrive, strips, and audits the bundle', () => {
  const paths = fixture({ staleAppexCli: true })
  const { calls, result } = prepare(paths)

  assert.deepEqual(calls, [
    ['strip', '-x', join(paths.appPath, 'Contents', 'MacOS', 'Iris Drive')],
    ['strip', '-x', join(result.appexPath, 'Contents', 'MacOS', 'IrisDriveFileProvider')],
    ['strip', '-x', join(result.updaterXpcPath, 'Contents', 'MacOS', 'to.iris.drive.macos.Updater')],
    ['strip', result.appCliPath],
    ['strip', '-x', result.frameworkDylibPath],
  ])
  assert.equal(readFileSync(result.appCliPath, 'utf8'), 'launcher')
  assert.equal(readFileSync(result.frameworkDylibPath, 'utf8'), 'dylib')
  assert.equal(existsSync(join(result.appexPath, 'Contents', 'MacOS', 'idrive')), false)
})

test('macOS release accepts a prebuilt app bundle that already embeds the shared dylib', () => {
  const paths = fixture({ prebuiltFramework: true })
  const { result } = prepare(paths)

  assert.equal(readFileSync(result.frameworkDylibPath, 'utf8'), 'prebuilt-dylib')
  assert.equal(readFileSync(result.appCliPath, 'utf8'), 'launcher')
})

test('macOS release rejects a private path in any bundled file', () => {
  const paths = fixture({ leakedResource: true })
  assert.throws(() => prepare(paths), /private build metadata/)
})

test('macOS release requires the File Provider before stripping', () => {
  const paths = fixture({ extension: false })
  const calls = []
  assert.throws(
    () =>
      prepareMacosReleaseBinaries({
        ...paths,
        dryRun: false,
        env: {},
        repoRoot: paths.root,
        run: (...args) => calls.push(args),
      }),
    /Missing built macOS release component/,
  )
  assert.deepEqual(calls, [])
})

test('macOS release requires the Updater XPC service before stripping', () => {
  const paths = fixture({ updaterXpc: false })
  const calls = []
  assert.throws(
    () =>
      prepareMacosReleaseBinaries({
        ...paths,
        dryRun: false,
        env: {},
        repoRoot: paths.root,
        run: (...args) => calls.push(args),
      }),
    /Missing built macOS release component/,
  )
  assert.deepEqual(calls, [])
})

test('macOS release dry-run plans all strips without touching disk', () => {
  const root = join(mkdtempSync(join(tmpdir(), 'iris-drive-macos-dry-run-')), 'missing')
  const appPath = join(root, 'Iris Drive.app')
  const { calls } = prepare({ appPath, dylibPath: null, root }, { dryRun: true })

  assert.equal(calls.length, 5)
  assert.equal(existsSync(appPath), false)
})
