// After `just web-build` and `cargo build -p iris-drive-web`, run from the repo root
// with `node scripts/test-umbrel-settings.mjs [--webkit]`.
// Use the same Playwright installation as test-web-share-interop.mjs.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { access, constants, mkdtemp, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

const web = process.env.IRIS_DRIVE_WEB_DIR || resolve('../iris-drive-web');
const { chromium, webkit, expect } = createRequire(resolve(web, 'package.json'))('@playwright/test');
const binary = process.env.IDRIVE_WEB_BIN || 'target/debug/idrive-web';

async function freePort() {
  const socket = createServer().listen(0, '127.0.0.1');
  await once(socket, 'listening');
  const port = socket.address().port;
  socket.close();
  await once(socket, 'close');
  return port;
}

async function waitForServer(url) {
  await expect.poll(async () => {
    const response = await fetch(url, { headers: { Connection: 'close' } }).catch(() => null);
    return response?.ok;
  }).toBe(true);
}

const relayScript = resolve(web, 'e2e/relay/index.js');
await access(binary, constants.X_OK);
await access(relayScript);
const [webPort, relayPort] = await Promise.all([freePort(), freePort()]);
const address = '127.0.0.1:' + webPort;
const data = await mkdtemp(resolve(tmpdir(), 'umbrel-settings-'));
const server = spawn(binary, ['--listen', address, '--data-dir', data, '--external-daemon'], {
  stdio: ['ignore', 'ignore', 'inherit'],
});
const relay = spawn(process.execPath, [relayScript], {
  env: { ...process.env, RELAY_PORT: String(relayPort), TEST_RELAY_HOST: '127.0.0.1' },
  stdio: ['ignore', 'ignore', 'inherit'],
});
const exited = Promise.all([once(server, 'exit'), once(relay, 'exit')]);
let browser;
try {
  const baseURL = 'http://' + address;
  browser = process.argv.includes('--webkit')
    ? await webkit.launch()
    : await chromium.launch({ channel: 'chromium' });
  const page = await browser.newPage({ baseURL });
  const button = name => page.getByRole('button', { name, exact: true });
  const section = async name => {
    const picker = page.getByRole('combobox', { name: 'Settings section' });
    if (await picker.isVisible()) await picker.selectOption({ label: name });
    else await button(name).click();
  };
  await waitForServer(baseURL + '/api/health');
  await waitForServer('http://127.0.0.1:' + relayPort);
  for (const action of [
    { type: 'create_profile', app_key_label: 'Umbrel' },
    { type: 'replace_relays', urls: ['wss://' + 'long.'.repeat(15) + 'example.test'] },
    { type: 'replace_blossom_servers', urls: [] },
  ]) {
    const response = await page.request.post('/api/action', { data: action });
    assert.equal((await response.json()).state.error, '');
  }
  await page.goto('/');
  await button('Settings').click();
  await expect(page.getByText('Node details')).toBeVisible();
  await expect(page.getByText('Nostr relays')).toBeHidden();

  await section('Storage');
  const limit = page.getByLabel('Cache limit (GB)');
  await limit.fill('2');
  await button('Sync now').click();
  await expect(button('Sync now')).toBeEnabled();
  await section('Network');
  await expect(page.getByText(/^wss:/)).toBeVisible();
  await section('Storage');
  await expect(limit).toHaveValue('2');
  await button('Save cache limit').click();
  await expect(page.getByRole('status')).toContainText('2 GB');
  await expect(button('Save cache limit')).toBeDisabled();
  await page.getByText('Hashtree cache', { exact: true }).click();
  await expect(page.getByText(/Embedded htree cache cap/)).toBeVisible();
  await button('Dismiss').click();
  await button('Add bucket').click();
  const nameInput = page.getByLabel('Bucket name');
  await nameInput.fill('cache');
  await button('Save bucket').click();
  await expect(page.getByRole('alert')).toContainText('built-in');
  await expect(nameInput).toHaveValue('cache');
  await nameInput.fill('family-archive');
  await button('Save bucket').click();
  await expect(page.getByText('family-archive', { exact: true })).toBeVisible();
  await button('Edit').click();
  await expect(nameInput).toHaveValue('family-archive');
  await button('Dismiss').click();

  for (const width of [320, 390, 768, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    for (const name of ['General', 'Storage', 'Paid cache', 'Network', 'Identity']) {
      await section(name);
      if (name === 'Paid cache') await page.getByLabel('Enable paid cache').check();
      if (name === 'Identity') await button('Revoke from Nostr key').click();
      if (name === 'Storage') await expect(nameInput).toBeVisible();
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      assert.equal(overflow, 0, name + ' overflow at ' + width + 'px');
      if (name === 'Identity') await button('Cancel').click();
    }
  }
  const signer = page.getByLabel('Signer URL or private key');
  await signer.fill('test draft');
  await section('Paid cache');
  const enabled = page.getByLabel('Enable paid cache');
  await expect(enabled).toBeChecked();
  await button('Save paid cache settings').click();
  await expect(page.getByRole('status')).toContainText('saved');
  await enabled.uncheck();
  await expect(page.getByRole('status')).toContainText('turned off');
  await expect(page.getByLabel('Disk limit (GB)')).toBeHidden();
  await section('Identity');
  await expect(signer).toHaveValue('');
  await section('Network');
  await button(/^Remove wss:/).click();
  await expect(page.getByText('No relays configured.')).toBeVisible();
  const url = 'ws://127.0.0.1:' + relayPort;
  await page.getByLabel('Relay URL').fill(url);
  await button('Add relay').click();
  await expect(page.getByText(url)).toBeVisible();
  await section('General');
  await button('Pause sync').click();
  await expect(button('Resume sync')).toBeVisible();
  const [resumed] = await Promise.all([
    page.waitForResponse('**/api/action'),
    button('Resume sync').click(),
  ]);
  assert.equal((await resumed.json()).state.error, '');
  await expect(button('Pause sync')).toBeVisible();
  console.log('Umbrel settings passed');
} finally {
  await browser?.close();
  server.kill();
  relay.kill();
  await exited;
  await rm(data, { recursive: true });
}
