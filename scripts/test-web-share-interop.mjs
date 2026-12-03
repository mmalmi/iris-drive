#!/usr/bin/env node
/**
 * Live Playwright interop test between native `idrive` and `~/src/iris-drive-web`:
 * 1. Native -> Web: General access (`link`, `public`, `off`) and read-only copy (`nhash`) links.
 * 2. Web -> Native: Web `Anyone with the link` + read-only copy links opened natively by `idrive`.
 * 3. Bidirectional Direct Person Add: Web adds native user by `npub` (auto-join via `share-added`),
 *    and native adds web user by `npub` (appears in Web's Shared with me).
 *
 * Keeps `~/src/iris-drive-web` working tree untouched.
 */
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const WEB_DIR = process.env.IRIS_DRIVE_WEB_DIR || path.join(os.homedir(), 'src', 'iris-drive-web');
const IDRIVE_BIN = process.env.IRIS_DRIVE_BIN || path.join(ROOT, 'target', 'debug', 'idrive');
const HTREE_BIN = process.env.HTREE_BIN || 'htree';

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      srv.close(() => resolve(addr.port));
    });
  });
}

async function waitForHttp(url, timeoutMs = 30_000, expectedOk = false) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(url);
      if (!expectedOk || res.ok) return;
    } catch {
      // retry until ready
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`Timed out waiting for ${url}`);
}

async function waitUntil(fn, timeoutMs = 45_000, label = 'condition') {
  const deadline = Date.now() + timeoutMs;
  let lastErr;
  while (Date.now() < deadline) {
    try {
      const result = await fn();
      if (result) return result;
    } catch (err) {
      lastErr = err;
    }
    await new Promise((r) => setTimeout(r, 400));
  }
  throw new Error(`Timed out waiting for ${label}${lastErr ? `: ${lastErr.message}` : ''}`);
}

function runIdrive(configDir, args) {
  const env = {
    ...process.env,
    IRIS_DRIVE_CONFIG_DIR: configDir,
    HTREE_DATA_DIR: path.join(configDir, 'hashtree-data'),
  };
  const stdout = execFileSync(IDRIVE_BIN, ['--config-dir', configDir, ...args], {
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const trimmed = stdout.trim();
  if (!trimmed) return null;
  try {
    return JSON.parse(trimmed);
  } catch {
    return trimmed;
  }
}

function setupNativeAccount(tmpRoot, name, relayUrl, blossomUrl, files = null) {
  const configDir = path.join(tmpRoot, `native-${name}`);
  fs.mkdirSync(configDir, { recursive: true });
  runIdrive(configDir, ['init', '--label', name, '--username', name]);
  const relaysRaw = runIdrive(configDir, ['relays', 'list']);
  const relays = Array.isArray(relaysRaw) ? relaysRaw : (relaysRaw?.relays ?? []);
  for (const r of relays) {
    runIdrive(configDir, ['relays', 'remove', r]);
  }
  runIdrive(configDir, ['relays', 'add', relayUrl]);
  const serversRaw = runIdrive(configDir, ['blossom-servers', 'list']);
  const servers = Array.isArray(serversRaw) ? serversRaw : (serversRaw?.blossom_servers ?? []);
  for (const s of servers) {
    const url = typeof s === 'string' ? s : s.url;
    if (url) runIdrive(configDir, ['blossom-servers', 'remove', url]);
  }
  runIdrive(configDir, ['blossom-servers', 'add', blossomUrl]);

  if (files) {
    const srcDir = path.join(tmpRoot, `src-${name}`);
    for (const [relPath, content] of Object.entries(files)) {
      const full = path.join(srcDir, relPath);
      fs.mkdirSync(path.dirname(full), { recursive: true });
      fs.writeFileSync(full, content);
    }
    runIdrive(configDir, ['import', srcDir]);
  }
  runIdrive(configDir, ['publish']);
  runIdrive(configDir, ['sync']);
  const who = runIdrive(configDir, ['whoami']);
  const npub = who.current_app_key_npub ?? who.npub;
  assert.ok(npub, `Missing npub in whoami: ${JSON.stringify(who)}`);
  return { configDir, npub, profileId: who.profile_id };
}

function startChild(cmd, args, opts, logPath) {
  const out = fs.openSync(logPath, 'w');
  const child = spawn(cmd, args, {
    ...opts,
    stdio: ['ignore', out, out],
  });
  return { child, logPath };
}

async function stopChild(entry) {
  if (!entry?.child || entry.child.exitCode !== null) return;
  entry.child.kill('SIGTERM');
  await new Promise((resolve) => {
    const timer = setTimeout(() => {
      try { entry.child.kill('SIGKILL'); } catch {}
      resolve();
    }, 3_000);
    entry.child.once('exit', () => {
      clearTimeout(timer);
      resolve();
    });
  });
}

async function prepareWebPage(context, baseUrl, relayUrl, blossomUrl) {
  const blossomServers = [{ url: blossomUrl, read: true, write: true }];
  await context.addInitScript(({ relay, servers }) => {
    localStorage.setItem('hashtree:disableTestAutoCreate', '1');
    window.__testRelayUrl = relay;
    window.__testBlossomServers = servers;
  }, { relay: relayUrl, servers: blossomServers });

  const page = await context.newPage();
  await page.goto(baseUrl, { waitUntil: 'domcontentloaded' });
  await page.waitForFunction(() => Boolean(window.__nostrStore && window.__configureBlossomServers), {
    timeout: 45_000,
  });
  await page.evaluate(async ({ relay, servers }) => {
    const { settingsStore } = await import('/src/stores/settings.ts');
    settingsStore.setNetworkSettings({ relays: [relay] });
    window.__configureBlossomServers?.(servers);
    const adapter = window.__getWorkerAdapter?.() ?? window.__workerAdapter;
    if (adapter?.setRelays) await adapter.setRelays([relay]);
    if (adapter?.setBlossomServers) await adapter.setBlossomServers(servers);
  }, { relay: relayUrl, servers: blossomServers });
  await page.waitForFunction(
    () => (window.__nostrStore?.getState?.().connectedRelays ?? 0) > 0,
    { timeout: 30_000 },
  );
  return page;
}

async function createWebProfile(page, name) {
  await page.getByTestId('drive-setup').waitFor({ state: 'visible', timeout: 30_000 });
  await page.getByTestId('generate-new-account').click();
  await page.getByTestId('identity-create-name').waitFor({ state: 'visible', timeout: 30_000 });
  await page.getByTestId('identity-create-name').fill(name);
  await page.getByTestId('create-new-after-recovery-miss').click();
  const handle = await page.waitForFunction(() => {
    const stored = JSON.parse(localStorage.getItem('iris:identity:session') ?? 'null');
    const npub = window.__nostrStore?.getState?.().npub;
    return stored?.status === 'active' && stored.profileId && npub
      ? { profileId: stored.profileId, npub }
      : null;
  }, undefined, { timeout: 30_000 });
  return await handle.jsonValue();
}

function fileRow(page, name) {
  return page.getByTestId('file-list').locator('a').filter({ has: page.getByTitle(name, { exact: true }) });
}

function toLocalHashUrl(baseUrl, shareUrl) {
  const hash = shareUrl.split('#')[1];
  assert.ok(hash, `Expected hash fragment in URL: ${shareUrl}`);
  return `${baseUrl}/#${hash}`;
}

async function main() {
  assert.ok(fs.existsSync(IDRIVE_BIN), `Missing idrive binary at ${IDRIVE_BIN}`);
  assert.ok(fs.existsSync(WEB_DIR), `Missing iris-drive-web checkout at ${WEB_DIR}`);

  const pwUrl = pathToFileURL(path.join(WEB_DIR, 'node_modules', '@playwright', 'test', 'index.mjs')).href;
  const { chromium } = await import(pwUrl);

  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'iris-drive-web-share-interop-'));
  const children = [];
  let browser;
  try {
    const [relayPort, blossomPort, webPort] = await Promise.all([freePort(), freePort(), freePort()]);
    const relayUrl = `ws://127.0.0.1:${relayPort}`;
    const blossomUrl = `http://127.0.0.1:${blossomPort}`;
    const baseUrl = `http://127.0.0.1:${webPort}`;

    // 1. Local Nostr relay
    children.push(startChild(
      process.execPath,
      [path.join(WEB_DIR, 'e2e', 'relay', 'index.js')],
      {
        cwd: WEB_DIR,
        env: { ...process.env, RELAY_PORT: String(relayPort), RELAY_CLEAR_EVENTS_INTERVAL_MS: '0' },
      },
      path.join(tmpRoot, 'relay.log'),
    ));
    await waitForHttp(`http://127.0.0.1:${relayPort}/`, 20_000, false);

    // 2. Local htree Blossom server
    const htreeConfigDir = path.join(tmpRoot, 'htree-config');
    const htreeDataDir = path.join(tmpRoot, 'htree-data');
    fs.mkdirSync(htreeConfigDir, { recursive: true });
    fs.mkdirSync(htreeDataDir, { recursive: true });
    fs.writeFileSync(path.join(htreeConfigDir, 'config.toml'), [
      '[server]',
      `bind_address = "127.0.0.1:${blossomPort}"`,
      'enable_auth = false',
      'public_writes = true',
      'enable_webrtc = false',
      'stun_port = 0',
      '',
      '[storage]',
      `data_dir = "${htreeDataDir}"`,
      'max_size_gb = 1',
      '',
      '[nostr]',
      'relays = []',
      'allowed_npubs = []',
      'crawl_depth = 0',
      'db_max_size_gb = 1',
      'spambox_max_size_gb = 0',
      '',
      '[blossom]',
      'servers = []',
      'read_servers = []',
      'write_servers = []',
      'max_upload_mb = 50',
      '',
      '[sync]',
      'enabled = false',
      '',
    ].join('\n'));
    children.push(startChild(
      HTREE_BIN,
      ['start', '--addr', `127.0.0.1:${blossomPort}`, '--data-dir', htreeDataDir],
      { env: { ...process.env, HTREE_CONFIG_DIR: htreeConfigDir, HTREE_DATA_DIR: htreeDataDir } },
      path.join(tmpRoot, 'blossom.log'),
    ));
    await waitForHttp(blossomUrl, 20_000, false);

    // 3. iris-drive-web Vite dev server
    children.push(startChild(
      'pnpm',
      ['exec', 'vite', '--host', '127.0.0.1', '--port', String(webPort), '--strictPort'],
      { cwd: WEB_DIR, env: { ...process.env } },
      path.join(tmpRoot, 'vite.log'),
    ));
    await waitForHttp(baseUrl, 45_000, true);

    browser = await chromium.launch({ headless: true });

    // === Scenario 1: Native -> Web (link, public, read-only copy, and unpublish) ===
    console.log('[1/3] Native -> Web: link, public, copy-link, and unpublish...');
    const alice = setupNativeAccount(tmpRoot, 'Alice', relayUrl, blossomUrl, {
      'Trip/plan.txt': 'Day one from native',
      'Solo.txt': 'Public note from native',
    });
    const tripLinkRes = runIdrive(alice.configDir, ['shares', 'link-access', 'set', 'Trip', 'link']);
    assert.match(tripLinkRes.url, /^https:\/\/drive\.iris\.to\/#\/npub1[a-z0-9]+\/Trip\?k=[0-9a-f]+$/);
    const soloLinkRes = runIdrive(alice.configDir, ['shares', 'link-access', 'set', 'Solo.txt', 'public']);
    assert.match(soloLinkRes.url, /^https:\/\/drive\.iris\.to\/#\/npub1[a-z0-9]+\/Solo\.txt\/Solo\.txt$/);
    const copyLinkRes = runIdrive(alice.configDir, ['shares', 'copy-link', 'Trip']);
    assert.match(copyLinkRes.url, /^https:\/\/drive\.iris\.to\/#\/nhash1/);

    const guestCtx = await browser.newContext();
    try {
      const guest = await prepareWebPage(guestCtx, baseUrl, relayUrl, blossomUrl);
      await guest.goto(toLocalHashUrl(baseUrl, tripLinkRes.url));
      await fileRow(guest, 'plan.txt').waitFor({ state: 'visible', timeout: 45_000 });
      assert.equal(await guest.getByTestId('drive-setup').count(), 0);
      await fileRow(guest, 'plan.txt').dblclick();
      await guest.getByText('Day one from native').waitFor({ state: 'visible', timeout: 30_000 });

      await guest.goto(toLocalHashUrl(baseUrl, soloLinkRes.url));
      await guest.getByText('Public note from native').waitFor({ state: 'visible', timeout: 45_000 });

      await guest.goto(toLocalHashUrl(baseUrl, copyLinkRes.url));
      await fileRow(guest, 'plan.txt').waitFor({ state: 'visible', timeout: 45_000 });
    } finally {
      await guestCtx.close();
    }

    // Turn off General access on Trip -> fresh guest sees "This link no longer works".
    runIdrive(alice.configDir, ['shares', 'link-access', 'set', 'Trip', 'off']);
    const afterOffCtx = await browser.newContext();
    try {
      const afterOff = await prepareWebPage(afterOffCtx, baseUrl, relayUrl, blossomUrl);
      await afterOff.goto(toLocalHashUrl(baseUrl, tripLinkRes.url));
      await afterOff.getByTestId('protected-tree-notice').waitFor({ state: 'visible', timeout: 45_000 });
      const notice = await afterOff.getByTestId('protected-tree-notice').textContent();
      assert.ok(notice?.includes('This link no longer works'), `Unexpected notice: ${notice}`);
    } finally {
      await afterOffCtx.close();
    }
    console.log('  PASS: Scenario 1');

    // === Scenario 2 & 3: Web -> Native (link + copy-link + bidirectional direct person add) ===
    console.log('[2/3] Web -> Native: link-visible folder + read-only copy opened natively...');
    const bob = setupNativeAccount(tmpRoot, 'Bob', relayUrl, blossomUrl);

    const ownerCtx = await browser.newContext({ permissions: ['clipboard-read', 'clipboard-write'] });
    try {
      const owner = await prepareWebPage(ownerCtx, baseUrl, relayUrl, blossomUrl);
      const webOwner = await createWebProfile(owner, 'WebOwner');

      // Create WebTrip folder and upload hello.txt
      await owner.getByTestId('new-menu').filter({ visible: true }).first().click();
      await owner.getByRole('menuitem', { name: 'Folder', exact: true }).click();
      await owner.getByPlaceholder('Folder name...').fill('WebTrip');
      await owner.getByPlaceholder('Folder name...').press('Enter');
      await fileRow(owner, 'WebTrip').dblclick();
      await owner.waitForURL(/\/main\/WebTrip$/, { timeout: 30_000 });
      await owner.getByTestId('upload-files-input').setInputFiles({
        name: 'hello.txt',
        mimeType: 'text/plain',
        buffer: Buffer.from('Hello from web link!'),
      });
      await fileRow(owner, 'hello.txt').waitFor({ state: 'visible', timeout: 30_000 });

      // Enable General access = Anyone with the link
      await owner.locator('button[title="Share"]').filter({ visible: true }).first().click();
      await owner.getByTestId('share-modal').waitFor({ state: 'visible', timeout: 30_000 });
      if (await owner.getByTestId('general-access').count() === 0) {
        await owner.getByTestId('share-tab-people').click();
      }
      await owner.getByTestId('general-access-select').selectOption('link');
      await owner.getByTestId('general-access-link').waitFor({ state: 'visible', timeout: 30_000 });
      await owner.getByTestId('general-access-link').click();
      const webLink = await owner.evaluate(() => navigator.clipboard.readText());
      assert.match(webLink, /^https:\/\/drive\.iris\.to\/#\/npub1[a-z0-9]+\/WebTrip\?k=[0-9a-f]+$/);

      // Copy read-only snapshot link too
      await owner.getByTestId('share-tab-link').click();
      await owner.getByTestId('share-copy-url').click();
      const webCopyLink = await owner.evaluate(() => navigator.clipboard.readText());
      assert.match(webCopyLink, /^https:\/\/drive\.iris\.to\/#\/nhash1/);
      await owner.keyboard.press('Escape');

      // Native Bob opens both links directly!
      const inspected = await waitUntil(
        () => {
          const res = runIdrive(bob.configDir, ['shares', 'open-link', webLink]);
          return res?.entries?.some((e) => e.name === 'hello.txt') ? res : null;
        },
        30_000,
        'native open-link on WebTrip',
      );
      assert.equal(inspected.kind, 'directory');

      const outFile1 = path.join(tmpRoot, 'from-web-link.txt');
      runIdrive(bob.configDir, ['shares', 'open-link', webLink, '--subpath', 'hello.txt', '--output', outFile1]);
      assert.equal(fs.readFileSync(outFile1, 'utf8'), 'Hello from web link!');

      const outFile2 = path.join(tmpRoot, 'from-web-copy.txt');
      runIdrive(bob.configDir, ['shares', 'open-link', webCopyLink, '--subpath', 'hello.txt', '--output', outFile2]);
      assert.equal(fs.readFileSync(outFile2, 'utf8'), 'Hello from web link!');
      console.log('  PASS: Scenario 2');

      // === Scenario 3: Direct Person Add (Web -> Native AND Native -> Web) ===
      console.log('[3/3] Bidirectional direct person add by npub...');
      await owner.locator('button[title="Share"]').filter({ visible: true }).first().click();
      await owner.getByTestId('share-modal').waitFor({ state: 'visible', timeout: 30_000 });
      if (await owner.getByTestId('share-people').count() === 0) {
        await owner.getByTestId('share-tab-people').click();
      }
      await owner.getByTestId('share-people-create').click();
      await owner.getByTestId('share-people-link').waitFor({ state: 'visible', timeout: 45_000 });
      await owner.getByTestId('share-people-add-role').selectOption('editor');
      await owner.getByTestId('share-people-search').fill(bob.npub);
      await owner.getByTestId('share-people-result').first().waitFor({ state: 'visible', timeout: 15_000 });
      await owner.getByTestId('share-people-result').first().click();
      await waitUntil(
        async () => (await owner.getByTestId('share-people-member').count()) >= 2,
        45_000,
        'web share-people-member count >= 2',
      );
      await owner.keyboard.press('Escape');

      // Native Bob syncs and automatically joins WebTrip without opening any invite link!
      const bobShare = await waitUntil(
        () => {
          runIdrive(bob.configDir, ['sync']);
          const listed = runIdrive(bob.configDir, ['shares', 'list']);
          return listed?.shares?.find((s) => s.display_name === 'WebTrip') ?? null;
        },
        30_000,
        'Bob auto-joining WebTrip via share-added',
      );
      assert.equal(bobShare.local_role, 'editor');

      // Reverse direction: Native Alice creates NativeTeam and adds WebOwner directly by npub!
      const aliceTeamSrc = path.join(tmpRoot, 'src-Alice');
      fs.mkdirSync(path.join(aliceTeamSrc, 'NativeTeam'), { recursive: true });
      fs.writeFileSync(path.join(aliceTeamSrc, 'NativeTeam', 'native.txt'), 'Added directly from native');
      runIdrive(alice.configDir, ['import', aliceTeamSrc]);
      const created = runIdrive(alice.configDir, ['shares', 'create', 'NativeTeam']);
      const shareId = created?.share?.share_id ?? created?.share_id;
      assert.ok(shareId, `Expected share_id from shares create: ${JSON.stringify(created)}`);
      const added = await waitUntil(
        () => runIdrive(alice.configDir, ['shares', 'add-person', shareId, webOwner.npub, '--role', 'editor']),
        30_000,
        'Native Alice add-person WebOwner',
      );
      assert.equal(added.role, 'editor');

      await owner.goto(`${baseUrl}/#/shared-with-me`);
      await owner.getByTestId('shared-with-me-row').filter({ hasText: 'NativeTeam' }).waitFor({
        state: 'visible',
        timeout: 45_000,
      });
      console.log('  PASS: Scenario 3');
    } finally {
      await ownerCtx.close();
    }

    console.log('ALL WEB <-> NATIVE SHARE INTEROP TESTS PASSED (3/3)');
  } finally {
    if (browser) await browser.close().catch(() => {});
    for (const c of children.reverse()) {
      await stopChild(c);
    }
    if (process.env.KEEP_INTEROP_TMP !== '1') {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    } else {
      console.log(`Kept temp dir: ${tmpRoot}`);
    }
  }
}

main().catch((err) => {
  console.error('INTEROP TEST FAILED:', err);
  process.exit(1);
});
