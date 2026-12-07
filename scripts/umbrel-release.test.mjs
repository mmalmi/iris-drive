import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import os from 'node:os'
import { join } from 'node:path'

import {
  buildPinnedImageRef,
  parsePinnedImageRef,
  parseWwwAuthenticateBearer,
  preflightUmbrelPublication,
  publishVerifiedUmbrelRelease,
  readWorkspaceVersionTag,
  renderUmbrelCompose,
  renderUmbrelManifest,
  selectNativeBuildxBuilder,
  validatePublishedImageIndex,
  writeBundle,
} from './umbrel-release.mjs'

const SAMPLE_DIGEST = `sha256:${'a'.repeat(64)}`
const SAMPLE_REF = buildPinnedImageRef('ghcr.io/mmalmi/iris-drive-umbrel', '0.1.53', SAMPLE_DIGEST)

test('readWorkspaceVersionTag parses workspace version from Cargo.toml', () => {
  const tag = readWorkspaceVersionTag('[workspace.package]\nversion = "0.1.53"\n')
  assert.equal(tag, 'v0.1.53')
})

test('parsePinnedImageRef extracts repository, tag, and digest', () => {
  const parsed = parsePinnedImageRef(SAMPLE_REF)
  assert.equal(parsed.imageRepo, 'ghcr.io/mmalmi/iris-drive-umbrel')
  assert.equal(parsed.tag, 'v0.1.53')
  assert.equal(parsed.digest, SAMPLE_DIGEST)
})

test('renderUmbrelCompose pins the single web image reference', () => {
  const rendered = renderUmbrelCompose(SAMPLE_REF)
  assert.match(rendered, new RegExp(`image: ${SAMPLE_REF.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`))
  assert.doesNotMatch(rendered, /iris-drive-umbrel:local/)
})

test('renderUmbrelManifest updates version and strips community-only icon and empty submission', () => {
  const template = readFileSync(new URL('../umbrel/umbrel-app.yml', import.meta.url), 'utf8')
  const rendered = renderUmbrelManifest(template, {
    tag: 'v0.1.53',
    releaseNotes: 'https://github.com/mmalmi/iris-drive/releases/tag/v0.1.53',
  })
  assert.match(rendered, /^version: "v0\.1\.53"$/m)
  assert.match(rendered, /^releaseNotes: "https:\/\/github\.com\/mmalmi\/iris-drive\/releases\/tag\/v0\.1\.53"$/m)
  assert.doesNotMatch(rendered, /^icon:/m)
  assert.doesNotMatch(rendered, /^submission:\s*""/m)
})

test('validatePublishedImageIndex requires linux/amd64 and linux/arm64', () => {
  const validIndex = JSON.stringify({
    schemaVersion: 2,
    manifests: [
      { digest: SAMPLE_DIGEST, platform: { os: 'linux', architecture: 'amd64' } },
      { digest: `sha256:${'b'.repeat(64)}`, platform: { os: 'linux', architecture: 'arm64' } },
    ],
  })
  const result = validatePublishedImageIndex(validIndex, {
    digest: SAMPLE_DIGEST,
    imageRef: SAMPLE_REF,
    platforms: ['linux/amd64', 'linux/arm64'],
  })
  assert.deepEqual(result.platforms, ['linux/amd64', 'linux/arm64'])

  const singleArch = JSON.stringify({
    schemaVersion: 2,
    manifests: [{ digest: SAMPLE_DIGEST, platform: { os: 'linux', architecture: 'amd64' } }],
  })
  assert.throws(() =>
    validatePublishedImageIndex(singleArch, {
      digest: SAMPLE_DIGEST,
      imageRef: SAMPLE_REF,
      platforms: ['linux/amd64', 'linux/arm64'],
    }),
  )
})

test('writeBundle creates all required files and refuses overwrite', () => {
  const tempRoot = mkdtempSync(join(os.tmpdir(), 'iris-drive-umbrel-test-'))
  try {
    const out = join(tempRoot, 'bundle')
    writeBundle({ imageRef: SAMPLE_REF, outputDir: out, tag: 'v0.1.53' })
    assert.equal(readFileSync(join(out, 'IMAGE.txt'), 'utf8').trim(), SAMPLE_REF)
    assert.match(readFileSync(join(out, 'docker-compose.yml'), 'utf8'), /APP_HOST: iris-drive_web_1/)
    assert.match(readFileSync(join(out, 'umbrel-app.yml'), 'utf8'), /id: iris-drive/)
    assert.equal(readFileSync(join(out, 'data', '.gitkeep'), 'utf8'), '')
    assert.throws(() => writeBundle({ imageRef: SAMPLE_REF, outputDir: out, tag: 'v0.1.53' }))
  } finally {
    rmSync(tempRoot, { force: true, recursive: true })
  }
})

test('preflightUmbrelPublication and dryRun publication validate repo and platforms', async () => {
  const preflight = preflightUmbrelPublication({
    dryRun: true,
    imageRepo: 'ghcr.io/mmalmi/iris-drive-umbrel',
  })
  assert.equal(preflight.imageRepo, 'ghcr.io/mmalmi/iris-drive-umbrel')
  assert.deepEqual(preflight.platforms, ['linux/amd64', 'linux/arm64'])

  const dry = await publishVerifiedUmbrelRelease({
    dryRun: true,
    imageRepo: 'ghcr.io/mmalmi/iris-drive-umbrel',
    tag: 'v0.1.53',
  })
  assert.equal(dry.published, false)
  assert.equal(dry.imageRef, null)
  assert.match(dry.outputDir, /umbrel-v0\.1\.53$/)

  assert.deepEqual(
    parseWwwAuthenticateBearer('Bearer realm="https://ghcr.io/token",service="ghcr.io",scope="repository:mmalmi/iris-drive-umbrel:pull"'),
    {
      realm: 'https://ghcr.io/token',
      service: 'ghcr.io',
      scope: 'repository:mmalmi/iris-drive-umbrel:pull',
    },
  )

  const localRelease = readFileSync(new URL('./local-release.mjs', import.meta.url), 'utf8')
  assert.match(localRelease, /--skip-umbrel/)
  assert.match(localRelease, /IRIS_DRIVE_UMBREL_IMAGE_REPO/)
  assert.match(localRelease, /Promise\.all\(publishers\.map/, 'Final downstream publishers run concurrently')
  const dockerfile = readFileSync(new URL('../umbrel/Dockerfile', import.meta.url), 'utf8')
  assert.match(dockerfile, /^FROM --platform=\$BUILDPLATFORM node:24-bookworm@sha256:/m)
  assert.match(dockerfile, /cargo build --release --locked -p iris-drive-web/)
  assert.match(dockerfile, /ln -s \/usr\/local\/bin\/idrive-web \/usr\/local\/bin\/idrive/)
})

test('selectNativeBuildxBuilder prefers a running native multi-node builder covering all platforms', () => {
  const lsOutput = [
    'NAME/NODE                       DRIVER/ENDPOINT     STATUS     BUILDKIT   PLATFORMS',
    'other-multi                     docker-container',
    ' \\_ other0                      \\_ desktop-linux   inactive',
    ' \\_ other1                      \\_ ubuntu-dev      running    v0.35.1    linux/amd64* (+4)',
    'custom-native                   docker-container',
    ' \\_ custom0                     \\_ desktop-linux   running    v0.35.1    linux/amd64 (+2), linux/arm64*',
    ' \\_ custom1                     \\_ ubuntu-dev      running    v0.35.1    linux/amd64* (+4)',
    'iris-drive-umbrel-native        docker-container',
    ' \\_ iris-drive-umbrel-native0    \\_ desktop-linux   running    v0.35.1    linux/amd64 (+2), linux/arm64*, linux/arm (+2)',
    ' \\_ iris-drive-umbrel-native1    \\_ ubuntu-dev      running    v0.35.1    linux/amd64* (+4), linux/386',
    'desktop-linux*                  docker',
    ' \\_ desktop-linux                \\_ desktop-linux   running    v0.34.2    linux/amd64 (+2), linux/arm64',
  ].join('\n')
  assert.equal(selectNativeBuildxBuilder(lsOutput), 'iris-drive-umbrel-native')

  const onlyCustom = lsOutput.replace(/iris-drive-umbrel-native[\s\S]*?(?=desktop-linux\*)/, '')
  assert.equal(selectNativeBuildxBuilder(onlyCustom), 'custom-native')

  const singleHostOnly = [
    'NAME/NODE       DRIVER/ENDPOINT   STATUS    BUILDKIT   PLATFORMS',
    'desktop-linux*  docker',
    ' \\_ desktop-linux \\_ desktop-linux running  v0.34.2    linux/amd64 (+2), linux/arm64',
  ].join('\n')
  assert.equal(selectNativeBuildxBuilder(singleHostOnly), null)
})
