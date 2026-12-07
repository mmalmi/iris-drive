#!/usr/bin/env node

import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
  accessSync,
  constants as fsConstants,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import os from 'node:os'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import process from 'node:process'
import { fileURLToPath, pathToFileURL } from 'node:url'

import { normalizeTag, splitCsv } from './local-release-lib.mjs'
import { runCommandAsync } from './release-env.mjs'

const __dirname = dirname(fileURLToPath(import.meta.url))
const repoRoot = resolve(__dirname, '..')
const rootCargoToml = join(repoRoot, 'Cargo.toml')
const umbrelDir = join(repoRoot, 'umbrel')
const baseComposePath = join(umbrelDir, 'docker-compose.yml')
const baseManifestPath = join(umbrelDir, 'umbrel-app.yml')
const baseIconPath = join(umbrelDir, 'icon.svg')
const baseExportsPath = join(umbrelDir, 'exports.sh')

function usage() {
  console.log(`Usage: node scripts/umbrel-release.mjs [options]

Generate a submission-ready Umbrel app bundle with a pinned container image.

Options:
  --image-ref <ref>       Full pinned image reference (repo:tag@sha256:...)
  --push                  Build and push the multi-arch image before rendering
  --image-repo <repo>     Registry repository to push (required with --push)
  --builder <name>        Optional Docker buildx builder name
  --tag <tag>             Release tag (defaults to workspace version)
  --platforms <csv>       Target platforms (default: linux/amd64,linux/arm64)
  --output-dir <path>     Bundle output directory (default: dist/umbrel-vX.Y.Z)
  --dry-run               Print actions without writing a bundle
  --help                  Show this help`)
}

function parseArgs(argv) {
  const options = {
    builder: process.env.IRIS_DRIVE_UMBREL_BUILDER || null,
    dryRun: false,
    imageRef: null,
    imageRepo: null,
    outputDir: null,
    platforms: ['linux/amd64', 'linux/arm64'],
    push: false,
    tag: null,
  }
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index]
    switch (arg) {
      case '--help':
      case '-h':
        usage()
        process.exit(0)
      case '--builder':
        options.builder = argv[++index] ?? ''
        break
      case '--dry-run':
        options.dryRun = true
        break
      case '--image-ref':
        options.imageRef = argv[++index] ?? ''
        break
      case '--image-repo':
        options.imageRepo = argv[++index] ?? ''
        break
      case '--output-dir':
        options.outputDir = argv[++index] ?? ''
        break
      case '--platforms':
      case '--platform':
        options.platforms = splitCsv(argv[++index] ?? '')
        break
      case '--push':
        options.push = true
        break
      case '--tag':
        options.tag = normalizeTag(argv[++index] ?? '')
        break
      default:
        throw new Error(`Unknown argument: ${arg}`)
    }
  }
  return options
}

export function readWorkspaceVersionTag(cargoTomlText) {
  const match = cargoTomlText.match(
    /\[workspace\.package\][\s\S]*?^\s*version\s*=\s*"([^"]+)"/m,
  )
  if (!match) {
    throw new Error('Could not find [workspace.package] version in Cargo.toml')
  }
  return normalizeTag(match[1])
}

function resolveReleaseTag(explicitTag) {
  if (explicitTag) {
    return normalizeTag(explicitTag)
  }
  return readWorkspaceVersionTag(readFileSync(rootCargoToml, 'utf8'))
}

function defaultOutputDir(tag) {
  return join(repoRoot, 'dist', `umbrel-${normalizeTag(tag)}`)
}

function quote(arg) {
  const value = String(arg)
  return /[^\w./:@=-]/.test(value) ? JSON.stringify(value) : value
}

function run(command, args, { capture = false, cwd = repoRoot, dryRun = false, env = process.env } = {}) {
  console.log(`$ ${[command, ...args].map(quote).join(' ')}`)
  if (dryRun) return ''
  const result = spawnSync(command, args, {
    cwd,
    encoding: 'utf8',
    env,
    stdio: capture ? 'pipe' : 'inherit',
  })
  if (result.status !== 0) {
    const stderr = capture ? result.stderr.trim() : ''
    throw new Error(stderr || `${command} exited with status ${result.status ?? 'unknown'}`)
  }
  return capture ? result.stdout.trim() : ''
}

function commandExists(command) {
  const result =
    process.platform === 'win32'
      ? spawnSync('where', [command], { stdio: 'ignore' })
      : spawnSync('sh', ['-lc', `command -v "${command}"`], { stdio: 'ignore' })
  return result.status === 0
}

export function extractDockerCliPluginPath(infoText, pluginName) {
  let plugins
  try {
    plugins = JSON.parse(infoText)
  } catch {
    throw new Error('Docker CLI plugin metadata is not valid JSON')
  }
  const matches = Array.isArray(plugins)
    ? plugins.filter((plugin) => plugin?.Name === pluginName)
    : []
  const pluginPath = matches.length === 1 ? String(matches[0]?.Path ?? '').trim() : ''
  if (!isAbsolute(pluginPath)) {
    throw new Error(`Docker CLI plugin metadata must contain exactly one absolute ${pluginName} path`)
  }
  return pluginPath
}

function resolveDockerCliPluginExecutable(pluginName) {
  const pluginPath = extractDockerCliPluginPath(
    run('docker', ['info', '--format', '{{json .ClientInfo.Plugins}}'], { capture: true }),
    pluginName,
  )
  const executable = realpathSync(pluginPath)
  if (!statSync(executable).isFile()) {
    throw new Error(`Docker CLI plugin is not a regular file: ${pluginPath}`)
  }
  accessSync(executable, fsConstants.X_OK)
  return executable
}

function normalizeImageRepo(imageRepo) {
  const value = String(imageRepo ?? '').trim().replace(/\/$/, '')
  if (!/^[a-z0-9.-]+(?::[0-9]+)?\/[a-z0-9._/-]+$/i.test(value)) {
    throw new Error(`Invalid Umbrel image repository: ${imageRepo}`)
  }
  return value
}

function normalizePlatforms(platforms) {
  const values = [...new Set((platforms ?? []).map((value) => String(value).trim()))]
  if (values.length !== 2 || values[0] !== 'linux/amd64' || values[1] !== 'linux/arm64') {
    throw new Error(
      `Umbrel release platforms must be exactly linux/amd64,linux/arm64; got ${values.join(',')}`,
    )
  }
  return values
}

export function buildPinnedImageRef(imageRepo, tag, digest) {
  const normalizedTag = normalizeTag(tag)
  const trimmedRepo = normalizeImageRepo(imageRepo)
  if (!/^sha256:[0-9a-f]{64}$/.test(String(digest ?? '').trim())) {
    throw new Error(`Invalid image digest: ${digest}`)
  }
  return `${trimmedRepo}:${normalizedTag}@${digest.trim()}`
}

export function validatePinnedImageRef(imageRef) {
  const trimmed = String(imageRef ?? '').trim()
  if (!/^.+@sha256:[0-9a-f]{64}$/.test(trimmed)) {
    throw new Error(`Expected a pinned image reference ending with @sha256:..., got: ${imageRef}`)
  }
  return trimmed
}

export function parsePinnedImageRef(imageRef) {
  const pinned = validatePinnedImageRef(imageRef)
  const at = pinned.lastIndexOf('@')
  const tagged = pinned.slice(0, at)
  const tagSeparator = tagged.lastIndexOf(':')
  if (tagSeparator <= tagged.lastIndexOf('/')) {
    throw new Error(`Expected a tagged image reference before the digest: ${imageRef}`)
  }
  return {
    digest: pinned.slice(at + 1),
    imageRef: pinned,
    imageRepo: normalizeImageRepo(tagged.slice(0, tagSeparator)),
    tag: normalizeTag(tagged.slice(tagSeparator + 1)),
  }
}

export function extractBuildxDigest(metadataText) {
  const metadata = JSON.parse(metadataText)
  const candidates = [
    metadata['containerimage.digest'],
    metadata.containerimage?.digest,
    metadata['containerimage.descriptor']?.digest,
    metadata.containerimage?.descriptor?.digest,
  ]
  const digest = candidates.find((value) => /^sha256:[0-9a-f]{64}$/.test(String(value ?? '')))
  if (!digest) {
    throw new Error('Could not find container image digest in docker buildx metadata')
  }
  return digest
}

export function validatePublishedImageIndex(indexText, { digest, imageRef, platforms }) {
  if (!/^sha256:[0-9a-f]{64}$/.test(String(digest ?? ''))) {
    throw new Error(`Invalid published Umbrel image digest: ${digest}`)
  }
  if (validatePinnedImageRef(imageRef) !== imageRef || !imageRef.endsWith(`@${digest}`)) {
    throw new Error('Published Umbrel image reference is not bound to the expected digest')
  }
  const expected = normalizePlatforms(platforms)
  let index
  try {
    index = JSON.parse(indexText)
  } catch {
    throw new Error('Published Umbrel image index is not valid JSON')
  }
  if (index?.schemaVersion !== 2 || !Array.isArray(index.manifests)) {
    throw new Error('Published Umbrel image index has an invalid shape')
  }
  const runnable = []
  let attestationManifestCount = 0
  for (const descriptor of index.manifests) {
    if (!/^sha256:[0-9a-f]{64}$/.test(String(descriptor?.digest ?? ''))) {
      throw new Error('Published Umbrel image index contains an invalid descriptor digest')
    }
    const osName = String(descriptor?.platform?.os ?? '')
    const architecture = String(descriptor?.platform?.architecture ?? '')
    if (osName === 'unknown' && architecture === 'unknown') {
      const referenceType = descriptor?.annotations?.['vnd.docker.reference.type']
      if (!descriptor?.artifactType && referenceType !== 'attestation-manifest') {
        throw new Error('Published Umbrel image index contains an unclassified unknown platform')
      }
      attestationManifestCount += 1
      continue
    }
    const variant = String(descriptor?.platform?.variant ?? '').trim()
    runnable.push(`${osName}/${architecture}${variant ? `/${variant}` : ''}`)
  }
  runnable.sort()
  const sortedExpected = [...expected].sort()
  if (
    runnable.length !== sortedExpected.length ||
    runnable.some((value, idx) => value !== sortedExpected[idx])
  ) {
    throw new Error(
      `Published Umbrel image platforms differ: expected ${sortedExpected.join(',')}; got ${runnable.join(',')}`,
    )
  }
  return { digest, imageRef, platforms: expected, attestationManifestCount }
}

export function renderUmbrelCompose(
  imageRef,
  templateText = readFileSync(baseComposePath, 'utf8'),
) {
  const pinnedRef = validatePinnedImageRef(imageRef)
  let replacementCount = 0
  const compose = templateText.replace(
    /^(\s*image:\s*)iris-drive-umbrel:local\s*$/gm,
    (_line, prefix) => {
      replacementCount += 1
      return `${prefix}${pinnedRef}`
    },
  )
  if (replacementCount !== 1) {
    throw new Error(
      `Expected canonical Umbrel compose to contain exactly one local image reference, found ${replacementCount}`,
    )
  }
  return compose.endsWith('\n') ? compose : `${compose}\n`
}

export function renderUmbrelManifest(templateText, { tag, releaseNotes } = {}) {
  const normalizedTag = normalizeTag(tag)
  let manifest = templateText.replace(/^version: .*$/m, `version: "${normalizedTag}"`)
  if (releaseNotes) {
    manifest = manifest.replace(/^releaseNotes: .*$/m, `releaseNotes: "${releaseNotes}"`)
  }
  manifest = manifest.replace(/^icon:.*\r?\n/m, '')
  manifest = manifest.replace(/^submission:\s*""\s*\r?\n/m, '')
  return manifest.endsWith('\n') ? manifest : `${manifest}\n`
}

function releaseNotesUrl(tag) {
  return `https://github.com/mmalmi/iris-drive/releases/tag/${normalizeTag(tag)}`
}

function renderBundleReadme({ imageRef, tag }) {
  return `# Iris Drive Umbrel bundle

This directory is a submission-ready Umbrel app bundle for ${normalizeTag(tag)}.

Pinned image:

\`${imageRef}\`

Files:

- \`docker-compose.yml\`: Umbrel app service definition
- \`umbrel-app.yml\`: Umbrel metadata with synced version and release notes
- \`exports.sh\`: empty app exports file
- \`icon.svg\`: app icon
- \`IMAGE.txt\`: pinned container image reference used for this bundle
- \`publication.json\`: public registry readback and bundle-file digests
`
}

export function writeBundle({ imageRef, outputDir, publication = null, tag }) {
  const parent = dirname(outputDir)
  mkdirSync(parent, { recursive: true })
  if (existsSync(outputDir)) {
    throw new Error(`Refusing to replace existing Umbrel bundle: ${outputDir}`)
  }
  const temporary = mkdtempSync(join(parent, `.${basename(outputDir)}.`))
  let completed = false
  try {
    mkdirSync(join(temporary, 'data'), { recursive: true })
    writeFileSync(join(temporary, 'data', '.gitkeep'), '')
    copyFileSync(baseIconPath, join(temporary, 'icon.svg'))
    copyFileSync(baseExportsPath, join(temporary, 'exports.sh'))
    writeFileSync(join(temporary, 'README.md'), renderBundleReadme({ imageRef, tag }))
    writeFileSync(join(temporary, 'docker-compose.yml'), renderUmbrelCompose(imageRef))
    writeFileSync(
      join(temporary, 'umbrel-app.yml'),
      renderUmbrelManifest(readFileSync(baseManifestPath, 'utf8'), {
        releaseNotes: releaseNotesUrl(tag),
        tag,
      }),
    )
    writeFileSync(join(temporary, 'IMAGE.txt'), `${imageRef}\n`)
    if (publication) {
      publication.bundleFiles = Object.fromEntries(
        ['IMAGE.txt', 'README.md', 'docker-compose.yml', 'exports.sh', 'icon.svg', 'umbrel-app.yml'].map(
          (name) => [name, createHash('sha256').update(readFileSync(join(temporary, name))).digest('hex')],
        ),
      )
      writeFileSync(join(temporary, 'publication.json'), `${JSON.stringify(publication, null, 2)}\n`)
    }
    renameSync(temporary, outputDir)
    completed = true
  } finally {
    if (!completed) {
      rmSync(temporary, { force: true, recursive: true })
    }
  }
}

function sourceDateEpoch() {
  const fromEnv = process.env.SOURCE_DATE_EPOCH?.trim()
  if (fromEnv && /^\d+$/.test(fromEnv)) return fromEnv
  const git = spawnSync('git', ['log', '-1', '--format=%ct'], {
    cwd: repoRoot,
    encoding: 'utf8',
    stdio: 'pipe',
  })
  return git.status === 0 && /^\d+$/.test(git.stdout.trim())
    ? git.stdout.trim()
    : String(Math.floor(Date.now() / 1000))
}

export function selectNativeBuildxBuilder(lsText, platforms = ['linux/amd64', 'linux/arm64']) {
  const expected = normalizePlatforms(platforms)
  const builders = []
  let current = null
  for (const rawLine of String(lsText ?? '').split(/\r?\n/)) {
    const line = rawLine.trimEnd()
    if (!line.trim() || /^NAME\/NODE\b/.test(line)) continue
    if (!/^\s/.test(line)) {
      const header = line.match(/^([a-zA-Z0-9._-]+)\*?\s+(\S+)/)
      if (!header) {
        current = null
        continue
      }
      current = { name: header[1], driver: header[2], runningPlatforms: new Set(), allPlatforms: new Set() }
      builders.push(current)
      continue
    }
    if (!current) continue
    const isRunning = /\brunning\b/.test(line)
    for (const match of line.matchAll(/\b(linux\/[a-z0-9_/-]+)\*/g)) {
      current.allPlatforms.add(match[1])
      if (isRunning) current.runningPlatforms.add(match[1])
    }
  }
  const coversAll = (set) => expected.every((platform) => set.has(platform))
  const containerBuilders = builders.filter((entry) => entry.driver === 'docker-container')
  const runningMatches = containerBuilders.filter((entry) => coversAll(entry.runningPlatforms))
  const matches = runningMatches.length > 0
    ? runningMatches
    : containerBuilders.filter((entry) => coversAll(entry.allPlatforms))
  if (matches.length === 0) return null
  const preferred = matches.find((entry) => entry.name === 'iris-drive-umbrel-native')
  return (preferred ?? matches[0]).name
}

function resolveAutoBuildxBuilder(platforms) {
  const result = spawnSync('docker', ['buildx', 'ls'], {
    cwd: repoRoot,
    encoding: 'utf8',
    stdio: 'pipe',
  })
  if (result.status !== 0) return null
  return selectNativeBuildxBuilder(result.stdout, platforms)
}

async function buildAndPushImage({ builder = null, dryRun, imageRepo, platforms, tag }) {
  if (!imageRepo) throw new Error('--image-repo is required with --push')
  if (!dryRun && !commandExists('docker')) {
    throw new Error('Missing docker; cannot build or push Umbrel image')
  }
  const effectiveBuilder = builder || (dryRun ? null : resolveAutoBuildxBuilder(platforms))
  if (!builder && effectiveBuilder) {
    console.log(`Using native multi-arch Docker buildx builder: ${effectiveBuilder}`)
  }
  const tempDir = mkdtempSync(join(os.tmpdir(), 'iris-drive-umbrel-'))
  const metadataPath = join(tempDir, 'buildx-metadata.json')
  const buildArgs = ['buildx', 'build']
  if (effectiveBuilder) {
    buildArgs.push('--builder', effectiveBuilder)
  }
  buildArgs.push(
    '--platform',
    platforms.join(','),
    '--file',
    'umbrel/Dockerfile',
    '--build-arg',
    `SOURCE_DATE_EPOCH=${sourceDateEpoch()}`,
    '--tag',
    `${imageRepo}:${tag}`,
    '--metadata-file',
    metadataPath,
    '--output',
    'type=image,push=true,rewrite-timestamp=true',
    '.',
  )
  try {
    await runCommandAsync('docker', buildArgs, { cwd: repoRoot, dryRun })
    if (dryRun) return null
    const digest = extractBuildxDigest(readFileSync(metadataPath, 'utf8'))
    return buildPinnedImageRef(imageRepo, tag, digest)
  } finally {
    rmSync(tempDir, { force: true, recursive: true })
  }
}

export function preflightUmbrelPublication({
  dryRun = false,
  imageRepo,
  platforms = ['linux/amd64', 'linux/arm64'],
} = {}) {
  const normalized = {
    imageRepo: normalizeImageRepo(imageRepo),
    platforms: normalizePlatforms(platforms),
  }
  if (!dryRun) {
    if (!commandExists('docker')) {
      throw new Error('Missing docker; cannot publish the required Umbrel image')
    }
    const buildx = spawnSync('docker', ['buildx', 'version'], {
      cwd: repoRoot,
      encoding: 'utf8',
      stdio: 'pipe',
    })
    if (buildx.status !== 0) {
      throw new Error('Docker buildx is unavailable; cannot publish the required Umbrel image')
    }
  }
  return normalized
}

export async function publishVerifiedUmbrelRelease({
  builder = process.env.IRIS_DRIVE_UMBREL_BUILDER || null,
  dryRun = false,
  imageRepo,
  outputDir,
  platforms = ['linux/amd64', 'linux/arm64'],
  tag,
} = {}) {
  const preflight = preflightUmbrelPublication({ dryRun, imageRepo, platforms })
  const normalizedTag = normalizeTag(tag)
  const targetDir = resolve(repoRoot, outputDir || defaultOutputDir(normalizedTag))
  const imageRef = await buildAndPushImage({
    builder,
    dryRun,
    imageRepo: preflight.imageRepo,
    platforms: preflight.platforms,
    tag: normalizedTag,
  })
  if (dryRun) {
    console.log(`Would anonymously verify ${preflight.imageRepo}:${normalizedTag} by immutable digest`)
    console.log(`Would write verified Umbrel bundle to ${targetDir}`)
    return { published: false, imageRef: null, outputDir: targetDir }
  }
  const parsed = parsePinnedImageRef(imageRef)
  const inspection = await inspectPublishedImage({
    digest: parsed.digest,
    imageRepo: preflight.imageRepo,
    platforms: preflight.platforms,
    tag: normalizedTag,
  })
  const publication = {
    receiptSchema: 1,
    status: 'published-and-publicly-verified',
    tag: normalizedTag,
    imageRepository: preflight.imageRepo,
    imageRef,
    digest: parsed.digest,
    platforms: inspection.platforms,
    attestationManifestCount: inspection.attestationManifestCount,
    anonymousRegistryReadback: inspection.anonymousReadback,
    imageIndexSha256: inspection.indexSha256,
  }
  writeBundle({ imageRef, outputDir: targetDir, publication, tag: normalizedTag })
  return {
    published: true,
    imageRef,
    outputDir: targetDir,
    publication,
  }
}

export async function publishUmbrelFromReleaseEnv({ env = process.env, tag, assetDir, dryRun = false } = {}) {
  const umbrel = await publishVerifiedUmbrelRelease({
    builder: env.IRIS_DRIVE_UMBREL_BUILDER || null,
    dryRun,
    imageRepo: env.IRIS_DRIVE_UMBREL_IMAGE_REPO || 'ghcr.io/mmalmi/iris-drive-umbrel',
    outputDir: join(assetDir, `umbrel-${normalizeTag(tag)}`),
    tag,
  })
  console.log(`${umbrel.published ? 'Published and anonymously verified' : 'Would publish'} ${normalizeTag(tag)} for Umbrel.`)
  return umbrel
}

export function parseWwwAuthenticateBearer(headerValue) {
  if (!headerValue || !/^Bearer\s+/i.test(headerValue)) return null
  const params = {}
  for (const match of headerValue.matchAll(/([a-zA-Z0-9_-]+)="([^"]*)"/g)) {
    params[match[1].toLowerCase()] = match[2]
  }
  return params.realm ? params : null
}

async function fetchAnonymousRegistryIndex(imageRepo, digest) {
  const normalized = normalizeImageRepo(imageRepo)
  const slash = normalized.indexOf('/')
  const registry = normalized.slice(0, slash)
  const repository = normalized.slice(slash + 1)
  const manifestUrl = `https://${registry}/v2/${repository}/manifests/${digest}`
  const accept = [
    'application/vnd.oci.image.index.v1+json',
    'application/vnd.docker.distribution.manifest.list.v2+json',
  ].join(', ')

  let response = await fetch(manifestUrl, { headers: { Accept: accept } })
  if (response.status === 401) {
    const challenge = parseWwwAuthenticateBearer(response.headers.get('www-authenticate'))
    if (challenge) {
      const tokenUrl = new URL(challenge.realm)
      if (challenge.service) tokenUrl.searchParams.set('service', challenge.service)
      if (challenge.scope) tokenUrl.searchParams.set('scope', challenge.scope)
      const tokenResp = await fetch(tokenUrl)
      if (!tokenResp.ok) {
        throw new Error(
          `Anonymous registry token request failed for ${normalized}@${digest} (HTTP ${tokenResp.status}). Ensure the container package visibility is Public.`,
        )
      }
      const tokenJson = await tokenResp.json()
      const token = tokenJson.token || tokenJson.access_token
      if (!token) {
        throw new Error(`Registry token response for ${normalized} did not include a token`)
      }
      response = await fetch(manifestUrl, {
        headers: { Accept: accept, Authorization: `Bearer ${token}` },
      })
    }
  }
  if (!response.ok) {
    throw new Error(
      `Anonymous registry readback rejected for ${normalized}@${digest} (HTTP ${response.status}). Ensure the container package visibility is Public.`,
    )
  }
  const indexText = await response.text()
  const actualDigest = `sha256:${createHash('sha256').update(indexText).digest('hex')}`
  if (actualDigest !== digest) {
    throw new Error(
      `Anonymous registry readback digest mismatch for ${normalized}: expected ${digest}, got ${actualDigest}`,
    )
  }
  return indexText
}

async function inspectPublishedImage({ digest, imageRepo, platforms, tag }) {
  const imageRef = buildPinnedImageRef(imageRepo, tag, digest)
  const indexText = await fetchAnonymousRegistryIndex(imageRepo, digest)
  const validation = validatePublishedImageIndex(indexText, { digest, imageRef, platforms })
  return {
    ...validation,
    anonymousReadback: true,
    indexSha256: createHash('sha256').update(indexText).digest('hex'),
  }
}

export async function main(argv = process.argv.slice(2)) {
  const options = parseArgs(argv)
  const tag = resolveReleaseTag(options.tag)
  const outputDir = resolve(repoRoot, options.outputDir || defaultOutputDir(tag))
  const platforms = normalizePlatforms(options.platforms)

  let imageRef = options.imageRef ? validatePinnedImageRef(options.imageRef) : null
  if (!imageRef && options.push) {
    const published = await publishVerifiedUmbrelRelease({
      builder: options.builder,
      dryRun: options.dryRun,
      imageRepo: options.imageRepo,
      outputDir,
      platforms,
      tag,
    })
    if (options.dryRun) return
    console.log(`Wrote anonymously verified Umbrel bundle to ${published.outputDir}`)
    console.log(`Pinned image: ${published.imageRef}`)
    return
  }
  if (!imageRef) {
    throw new Error('Pass --image-ref or use --push --image-repo')
  }
  if (options.dryRun) {
    console.log(`Would write Umbrel bundle to ${outputDir}`)
    console.log(`Pinned image: ${imageRef}`)
    return
  }
  const parsed = parsePinnedImageRef(imageRef)
  if (parsed.tag !== tag) {
    throw new Error(`Pinned Umbrel image tag ${parsed.tag} does not match release tag ${tag}`)
  }
  const inspection = await inspectPublishedImage({
    digest: parsed.digest,
    imageRepo: parsed.imageRepo,
    platforms,
    tag,
  })
  writeBundle({
    imageRef,
    outputDir,
    publication: {
      receiptSchema: 1,
      status: 'published-and-publicly-verified',
      tag,
      imageRepository: parsed.imageRepo,
      imageRef,
      digest: parsed.digest,
      platforms: inspection.platforms,
      attestationManifestCount: inspection.attestationManifestCount,
      anonymousRegistryReadback: inspection.anonymousReadback,
      imageIndexSha256: inspection.indexSha256,
    },
    tag,
  })
  console.log(`Wrote anonymously verified Umbrel bundle to ${outputDir}`)
  console.log(`Pinned image: ${imageRef}`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error))
    process.exit(1)
  })
}
