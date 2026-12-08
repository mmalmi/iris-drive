import { chmodSync, copyFileSync, existsSync, mkdirSync, readdirSync, rmSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { assertNoPrivateBuildMetadata } from './release-build-hygiene.mjs'

function installExecutable(source, destination) {
  mkdirSync(dirname(destination), { recursive: true })
  copyFileSync(source, destination)
  chmodSync(destination, 0o755)
}

function regularFiles(root) {
  return readdirSync(root, { withFileTypes: true }).flatMap((entry) => {
    const path = join(root, entry.name)
    return entry.isDirectory() ? regularFiles(path) : entry.isFile() ? [path] : []
  })
}

export function prepareMacosReleaseBinaries({
  appPath,
  dylibPath = null,
  dryRun,
  env,
  repoRoot,
  run,
}) {
  const appexPath = join(appPath, 'Contents', 'PlugIns', 'IrisDriveFileProvider.appex')
  const updaterXpcPath = join(
    appPath,
    'Contents',
    'XPCServices',
    'to.iris.drive.macos.Updater.xpc',
  )
  const appExecutable = join(appPath, 'Contents', 'MacOS', 'Iris Drive')
  const appexExecutable = join(appexPath, 'Contents', 'MacOS', 'IrisDriveFileProvider')
  const updaterXpcExecutable = join(
    updaterXpcPath,
    'Contents',
    'MacOS',
    'to.iris.drive.macos.Updater',
  )
  const appCliPath = join(appPath, 'Contents', 'MacOS', 'idrive')
  const staleAppexCliPath = join(appexPath, 'Contents', 'MacOS', 'idrive')
  const frameworkDylibPath = join(
    appPath,
    'Contents',
    'Frameworks',
    'libiris_drive_macos_core.dylib',
  )

  if (!dryRun) {
    const required = [
      appPath,
      appexPath,
      updaterXpcPath,
      appExecutable,
      appexExecutable,
      updaterXpcExecutable,
      appCliPath,
    ]
    required.push(dylibPath ?? frameworkDylibPath)
    for (const path of required) {
      if (!existsSync(path)) throw new Error(`Missing built macOS release component: ${path}`)
    }
    if (dylibPath) {
      installExecutable(dylibPath, frameworkDylibPath)
    }
    rmSync(staleAppexCliPath, { force: true })
  }
  run('strip', ['-x', appExecutable], { dryRun, env })
  run('strip', ['-x', appexExecutable], { dryRun, env })
  run('strip', ['-x', updaterXpcExecutable], { dryRun, env })
  run('strip', [appCliPath], { dryRun, env })
  run('strip', ['-x', frameworkDylibPath], { dryRun, env })
  if (!dryRun) {
    assertNoPrivateBuildMetadata(regularFiles(appPath), env, { repoRoot })
  }
  return { appCliPath, appexPath, frameworkDylibPath, updaterXpcPath }
}
