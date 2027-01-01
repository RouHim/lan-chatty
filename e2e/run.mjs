// lan-chatty e2e: drives a real chromium against the real server binary.
// Run: cd e2e && npm install && node run.mjs   (env: CHROMIUM_BIN, LAN_CHATTY_BIN)
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, execSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, '..');
const BIN = process.env.LAN_CHATTY_BIN || path.join(ROOT, 'target/release/lan-chatty');
const CHROMIUM_BIN = process.env.CHROMIUM_BIN || '/usr/bin/chromium';

let serverProc = null;
let port = 0;
let dbPath = '';
let browser = null;
const BASE = () => `http://127.0.0.1:${port}`;
const TINY_PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
  'base64'
);

async function waitCaptionImage(page, caption, timeout = 5000) {
  const handle = await page.waitForFunction((text) => {
    const msg = Array.from(document.querySelectorAll('.msg:not(.system)')).find(
      (m) => m.querySelector('.msg-body')?.textContent === text && m.querySelector('.msg-image')
    );
    if (!msg) return null;
    const body = msg.querySelector('.msg-body');
    const link = msg.querySelector('.msg-image-link');
    const img = msg.querySelector('.msg-image');
    return {
      src: img.getAttribute('src'),
      alt: img.alt,
      target: link.target,
      rel: link.rel,
      bodyBeforeImage: Boolean(body.compareDocumentPosition(link) & Node.DOCUMENT_POSITION_FOLLOWING),
      id: Number(msg.dataset.id),
    };
  }, caption, { timeout });
  return handle.jsonValue();
}

function freePort() {
  return new Promise((res, rej) => {
    const s = net.createServer().listen(0, '127.0.0.1', () => {
      const p = s.address().port;
      s.close(() => res(p));
    });
    s.on('error', rej);
  });
}

async function waitForHttp(base) {
  const deadline = Date.now() + 15000;
  for (;;) {
    try {
      const r = await fetch(base + '/');
      if (r.ok) return;
    } catch { /* not up yet */ }
    if (Date.now() > deadline) throw new Error('server did not come up');
    await new Promise((r) => setTimeout(r, 200));
  }
}

function serverEnv(p, db, files = null) {
  const env = {
    ...process.env,
    PORT: String(p),
    LAN_CHATTY_DB_PATH: db,
    LAN_CHATTY_LOG: 'warn',
  };
  if (files === null) delete env.LAN_CHATTY_FILES_DIR;
  else env.LAN_CHATTY_FILES_DIR = files;
  return env;
}

async function spawnServer(p, db, files = null) {
  const proc = spawn(BIN, [], {
    env: serverEnv(p, db, files),
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  proc.stderr.on('data', (d) => process.stderr.write('[server] ' + d));
  await waitForHttp(`http://127.0.0.1:${p}`);
  return proc;
}

async function stopProc(proc) {
  if (!proc) return;
  proc.kill('SIGTERM');
  // wait for the real exit instead of a fixed delay
  await new Promise((resolve) => {
    const t = setTimeout(resolve, 3000); // fallback if the exit event is missed
    proc.once('exit', () => { clearTimeout(t); resolve(); });
  });
}

async function startServer() {
  serverProc = await spawnServer(port, dbPath);
}

async function stopServer() {
  await stopProc(serverProc);
  serverProc = null;
}

async function joinNewPage(name, base = BASE()) {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await ctx.newPage();
  page.on('pageerror', (e) => console.error('[pageerror]', e.message));
  await page.goto(base, { waitUntil: 'load' });
  await page.fill('#name-input', name);
  await page.click('#name-form button[type="submit"]');
  await page.waitForSelector('#name-gate.hidden', { state: 'attached', timeout: 5000 });
  // wait until the online list (delivered over SSE) actually contains us
  await page.waitForFunction(
    (n) => Array.from(document.querySelectorAll('#user-list li')).some((li) => li.textContent === n),
    name,
    { timeout: 5000 }
  );
  return page;
}

// system join/leave lines are cross-test noise; chat assertions wait for the
// expected text instead of counting (history from /api/state renders async)
const sysCount = (page) => page.locator('.msg.system').count();
async function waitSysText(page, text, timeout = 10000) {
  await page.waitForFunction(
    (t) => Array.from(document.querySelectorAll('.msg.system .msg-body')).some((el) => el.textContent.includes(t)),
    text,
    { timeout }
  );
}
async function waitMsgText(page, text, timeout = 5000) {
  await page.waitForFunction(
    (t) => Array.from(document.querySelectorAll('.msg:not(.system) .msg-body')).some((el) => el.textContent === t),
    text,
    { timeout }
  );
}
const userCount = (page) => page.locator('#user-count').textContent();

async function sendMsg(page, text) {
  await page.fill('#msg-input', text);
  await page.click('#composer button[type="submit"]');
}



// wait until the poll card whose text contains `title` has `snippet` in its meta line
function waitCardMeta(page, title, snippet, timeout = 5000) {
  return page.waitForFunction(
    ([t, s]) => {
      const card = Array.from(document.querySelectorAll('.poll-card')).find((c) => c.textContent.includes(t));
      return !!card && card.querySelector('.poll-meta').textContent.includes(s);
    },
    [title, snippet],
    { timeout }
  );
}

function cardDisabled(page, title, timeout = 5000) {
  return page.waitForFunction(
    (t) => {
      const card = Array.from(document.querySelectorAll('.poll-card')).find((c) => c.textContent.includes(t));
      return !!card && card.querySelector('.poll-option-btn').disabled;
    },
    title,
    { timeout }
  );
}

before(async () => {
  if (!fs.existsSync(BIN)) {
    execSync('cargo build --release', { cwd: ROOT, stdio: 'inherit' });
  }
  port = await freePort();
  dbPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-e2e-')), 'chat.db');
  await startServer();
  browser = await chromium.launch({
    executablePath: CHROMIUM_BIN,
    headless: true,
    args: ['--no-sandbox', '--disable-dev-shm-usage'],
  });
});

after(async () => {
  if (browser) await browser.close();
  await stopServer();
  fs.rmSync(path.dirname(dbPath), { recursive: true, force: true });
});

test('given first visit when app opens then name gate is shown', { timeout: 20000 }, async () => {
  const page = await (await browser.newContext()).newPage();
  await page.goto(BASE(), { waitUntil: 'load' });
  assert.ok(await page.locator('#name-gate').isVisible());
  await page.close();
});

test('given name entered when joining then gate hides, header shows name, and it persists across reload', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  assert.equal(await page.locator('#name-btn').textContent(), 'alice');
  await page.reload({ waitUntil: 'load' });
  await page.waitForFunction(() => document.querySelector('#name-btn').textContent === 'alice', null, { timeout: 5000 });
  assert.ok(await page.locator('#name-gate.hidden').count() === 1, 'gate stays hidden after reload');
  assert.equal(await page.locator('#name-btn').textContent(), 'alice');
  await page.close();
});

test('given a stale state response when the users event arrives first then it does not overwrite the newer online list', { timeout: 20000 }, async () => {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  let releaseState = () => {};
  const stateGate = new Promise((resolve) => { releaseState = resolve; });
  let markStateCaptured = () => {};
  const stateCaptured = new Promise((resolve) => { markStateCaptured = resolve; });
  let capturedUsers = null;
  try {
    await page.route('**/api/events?**', async (route) => {
      await stateCaptured;
      await route.continue();
    });
    await page.route('**/api/state', async (route) => {
      const response = await route.fetch();
      const body = await response.text();
      capturedUsers = JSON.parse(body).users;
      markStateCaptured();
      await stateGate;
      await route.fulfill({ response, body });
    });
    await page.goto(BASE(), { waitUntil: 'load' });
    await page.fill('#name-input', 'stale-user');
    await page.click('#name-form button[type="submit"]');
    await stateCaptured;
    assert.ok(!capturedUsers.includes('stale-user'), 'test requires a stale state snapshot');
    await page.waitForFunction(() => Array.from(document.querySelectorAll('#user-list li')).some((li) => li.textContent === 'stale-user'), null, { timeout: 5000 });
    const stateResponse = page.waitForResponse((response) => response.url().endsWith('/api/state'));
    releaseState();
    await stateResponse;
    await page.waitForFunction(() => document.querySelector('#files-status').hidden, null, { timeout: 5000 });
    const names = await page.locator('#user-list li').allTextContents();
    assert.ok(names.includes('stale-user'), `stale state overwrote the newer users event: ${JSON.stringify(names)}`);
  } finally {
    releaseState();
    await context.close();
  }
});

test('given joined user when sending a message then it appears in the chat without reload', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  await sendMsg(page, 'hello from e2e');
  await waitMsgText(page, 'hello from e2e');
  await page.close();
});

test('given two joined users when one sends then the other receives it live via SSE', { timeout: 20000 }, async () => {
  const a = await joinNewPage('alice');
  const b = await joinNewPage('bob');
  await sendMsg(a, 'live sse message');
  await waitMsgText(b, 'live sse message');
  await a.close();
  await b.close();
});

test('given joined users when one uploads an image then both see it inline and the original serves with image headers', { timeout: 30000 }, async () => {
  const a = await joinNewPage('alice');
  const b = await joinNewPage('bob');
  try {
    const chooserPromise = a.waitForEvent('filechooser');
    await a.click('#attach-btn');
    const chooser = await chooserPromise;
    await chooser.setFiles({ name: 'tiny.png', mimeType: 'image/png', buffer: TINY_PNG });
    await a.waitForSelector('#composer-attachment:not([hidden])', { timeout: 5000 });
    await a.waitForFunction(() => {
      const img = document.querySelector('#composer-preview');
      return img.complete && img.naturalWidth === 1;
    }, null, { timeout: 5000 });
    await a.fill('#msg-input', 'caption text');
    await a.click('#composer button[type="submit"]');

    const infoA = await waitCaptionImage(a, 'caption text');
    const infoB = await waitCaptionImage(b, 'caption text');
    assert.equal(infoA.src, infoB.src);
    assert.match(infoA.src, /^\/api\/images\/\d+$/);
    assert.equal(infoA.alt, 'caption text');
    assert.equal(infoA.target, '_blank');
    assert.ok(infoA.rel.includes('noopener'), `rel: ${infoA.rel}`);
    assert.equal(infoA.bodyBeforeImage, true, 'caption renders above the image');
    assert.ok(await a.locator('#composer-attachment').isHidden(), 'composer attachment clears after send');
    assert.equal(await a.locator('#msg-input').inputValue(), '');
    await a.waitForFunction((text) => {
      const msg = Array.from(document.querySelectorAll('.msg:not(.system)')).find(
        (m) => m.querySelector('.msg-body')?.textContent === text
      );
      const img = msg?.querySelector('.msg-image');
      return Boolean(img && img.complete && img.naturalWidth === 1);
    }, 'caption text', { timeout: 5000 });

    const response = await a.request.get(BASE() + infoA.src);
    assert.equal(response.status(), 200);
    const headers = response.headers();
    assert.equal(headers['content-type'], 'image/png');
    assert.equal(headers['content-disposition'], 'inline; filename="image.png"');
    assert.equal(headers['x-content-type-options'], 'nosniff');
    assert.deepEqual(await response.body(), TINY_PNG);

    const popupPromise = a.waitForEvent('popup');
    await a.locator('.msg-image-link').last().click();
    const popup = await popupPromise;
    await popup.waitForLoadState('load');
    assert.ok(popup.url().endsWith(infoA.src), `popup url: ${popup.url()}`);
    await popup.close();

    // image-only message: optional caption allows empty text
    const chooser2 = a.waitForEvent('filechooser');
    await a.click('#attach-btn');
    await (await chooser2).setFiles({ name: 'second.png', mimeType: 'image/png', buffer: TINY_PNG });
    await a.waitForSelector('#composer-attachment:not([hidden])', { timeout: 5000 });
    await a.click('#composer button[type="submit"]');
    await a.waitForFunction(() => {
      const imgs = Array.from(document.querySelectorAll('.msg:not(.system)')).filter((m) => m.querySelector('.msg-image'));
      if (imgs.length < 2) return false;
      const last = imgs[imgs.length - 1];
      return !last.querySelector('.msg-body') && last.querySelector('.msg-image').alt === 'image attached by alice';
    }, null, { timeout: 5000 });
    await b.waitForFunction(
      () => document.querySelectorAll('.msg:not(.system) .msg-image').length >= 2,
      null,
      { timeout: 5000 }
    );

    await a.reload({ waitUntil: 'load' });
    await a.waitForSelector('#name-gate.hidden', { state: 'attached', timeout: 5000 });
    await waitCaptionImage(a, 'caption text');
    assert.equal(await a.locator('.msg:not(.system) .msg-image').count(), 2);
  } finally {
    await a.close();
    await b.close();
  }
});

test('given pending image when selecting dropping removing or rejecting files then composer state follows rules', { timeout: 30000 }, async () => {
  const page = await joinNewPage('alice');
  try {
    await page.setInputFiles('#image-input', { name: 'one.png', mimeType: 'image/png', buffer: TINY_PNG });
    await page.waitForSelector('#composer-attachment:not([hidden])', { timeout: 5000 });
    await page.waitForFunction(() => {
      const img = document.querySelector('#composer-preview');
      return img.complete && img.naturalWidth === 1;
    }, null, { timeout: 5000 });
    const firstSrc = await page.locator('#composer-preview').getAttribute('src');

    await page.setInputFiles('#image-input', { name: 'two.png', mimeType: 'image/png', buffer: TINY_PNG });
    await page.waitForFunction((old) => {
      const img = document.querySelector('#composer-preview');
      return img.getAttribute('src') && img.getAttribute('src') !== old && img.complete && img.naturalWidth === 1;
    }, firstSrc, { timeout: 5000 });
    const secondSrc = await page.locator('#composer-preview').getAttribute('src');

    const dropFiles = (files) => page.evaluate((specs) => {
      const dt = new DataTransfer();
      for (const spec of specs) {
        const bytes = spec.size ? new Uint8Array(spec.size) : new TextEncoder().encode(spec.text || '');
        dt.items.add(new File([bytes], spec.name, { type: spec.type }));
      }
      document.querySelector('#chat-view').dispatchEvent(
        new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt })
      );
    }, files);
    const waitToast = (text) => page.waitForFunction(
      (t) => Array.from(document.querySelectorAll('.toast')).some((el) => el.textContent === t),
      text,
      { timeout: 5000 }
    );

    await dropFiles([
      { name: 'a.png', type: 'image/png', text: 'x' },
      { name: 'b.png', type: 'image/png', text: 'y' },
    ]);
    await waitToast('one image per message');
    assert.equal(await page.locator('#composer-preview').getAttribute('src'), secondSrc, 'multi-drop leaves pending image unchanged');

    await dropFiles([{ name: 'note.txt', type: 'text/plain', text: 'plain' }]);
    await waitToast('only png, jpeg, gif, and webp images are allowed');
    assert.equal(await page.locator('#composer-preview').getAttribute('src'), secondSrc);

    await dropFiles([{ name: 'big.png', type: 'image/png', size: 10 * 1024 * 1024 + 1 }]);
    await waitToast('image must be at most 10 MiB');
    assert.equal(await page.locator('#composer-preview').getAttribute('src'), secondSrc);

    await dropFiles([{ name: 'broken.png', type: 'image/png', text: 'not really a png' }]);
    await waitToast('could not read that image');
    assert.equal(await page.locator('#composer-preview').getAttribute('src'), secondSrc);

    await page.click('#image-remove-btn');
    await page.waitForFunction(() => document.querySelector('#composer-attachment').hidden && !document.querySelector('#composer-preview').hasAttribute('src'), null, { timeout: 5000 });
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'attach-btn');

    await page.fill('#msg-input', 'kept caption');
    await page.evaluate((b64) => {
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], 'paste.png', { type: 'image/png' }));
      const event = new Event('paste', { bubbles: true, cancelable: true });
      Object.defineProperty(event, 'clipboardData', { value: dt });
      document.querySelector('#msg-input').dispatchEvent(event);
    }, TINY_PNG.toString('base64'));
    await page.waitForSelector('#composer-attachment:not([hidden])', { timeout: 5000 });
    assert.equal(await page.locator('#msg-input').inputValue(), 'kept caption', 'pasted image leaves caption text alone');
    await page.waitForFunction(() => {
      const img = document.querySelector('#composer-preview');
      return img.complete && img.naturalWidth === 1;
    }, null, { timeout: 5000 });

    await page.click('#image-remove-btn');
    await page.evaluate((b64) => {
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], 'drop.png', { type: 'image/png' }));
      document.querySelector('#chat-view').dispatchEvent(
        new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt })
      );
    }, TINY_PNG.toString('base64'));
    await page.waitForSelector('#composer-attachment:not([hidden])', { timeout: 5000 });
    await page.waitForFunction(() => {
      const img = document.querySelector('#composer-preview');
      return img.complete && img.naturalWidth === 1;
    }, null, { timeout: 5000 });
  } finally {
    await page.close();
  }
});

test('given second user joins then online list contains both, and shrinks when they leave', { timeout: 20000 }, async () => {
  const a = await joinNewPage('alice');
  const b = await joinNewPage('bob');
  await a.waitForFunction(() => document.querySelector('#user-count').textContent === '2', null, { timeout: 5000 });
  const names = await a.locator('#user-list li').allTextContents();
  assert.deepEqual(names.sort(), ['alice', 'bob']);
  await b.close();
  await a.waitForFunction(() => document.querySelector('#user-count').textContent === '1', null, { timeout: 20000 });
  await a.close();
});

async function openPollModal(page) {
  await page.click('#new-poll-btn');
  await page.waitForSelector('#poll-modal:not(.hidden)', { timeout: 5000 });
}

test('given joined user when creating a poll then it appears with options and voting updates counts', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  await openPollModal(page);
  await page.fill('#poll-title', 'e2e poll?');
  const opts = page.locator('#poll-options input');
  await opts.nth(0).fill('yes');
  await opts.nth(1).fill('no');
  await page.click('#poll-form button[type="submit"]');
  await page.waitForSelector('.poll-card', { timeout: 5000 });
  assert.match(await page.locator('.poll-title').textContent(), /e2e poll\?/);

  await page.locator('.poll-option-btn').first().click();
  await page.waitForFunction(() => document.querySelector('.poll-meta').textContent.includes('1 vote'), null, { timeout: 5000 });
  // vote change: click second option -> still 1 vote, now on option 2
  await page.locator('.poll-option-btn').nth(1).click();
  await page.waitForFunction(() => {
    const btns = document.querySelectorAll('.poll-option-btn');
    return btns[1].classList.contains('voted') && document.querySelector('.poll-meta').textContent.includes('1 vote');
  }, null, { timeout: 5000 });
  await page.close();
});

test('given poll created by alice when bob opens it then bob has no close/delete buttons; creator closes and voting becomes disabled', { timeout: 20000 }, async () => {
  const a = await joinNewPage('alice');
  await page_fillPoll(a, 'close me', ['x', 'y']);
  const cardA = a.locator('.poll-card', { hasText: 'close me' });
  await cardA.waitFor({ timeout: 5000 });
  const b = await joinNewPage('bob');
  const cardB = b.locator('.poll-card', { hasText: 'close me' });
  await cardB.waitFor({ timeout: 5000 });
  assert.equal(await cardB.locator('.poll-actions button').count(), 0, 'non-creator sees no actions');
  await cardB.locator('.poll-option-btn').first().click();
  await waitCardMeta(b, 'close me', '1 vote');

  await cardA.locator('.poll-actions button', { hasText: 'close' }).click();
  await waitCardMeta(a, 'close me', 'closed');
  await cardDisabled(b, 'close me');
  // bob tries to vote via API directly -> 403 toast path exists; here just assert disabled in UI
  await a.close();
  await b.close();
});

async function page_fillPoll(page, title, options) {
  await openPollModal(page);
  await page.fill('#poll-title', title);
  const opts = page.locator('#poll-options input');
  for (let i = 0; i < options.length; i++) await opts.nth(i).fill(options[i]);
  await page.click('#poll-form button[type="submit"]');
}

test('given joined user when polls panel renders then the form stays hidden until + new poll opens the modal; escape and successful submit close it', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  assert.ok(await page.locator('#poll-form').isHidden(), 'poll form must not be visible before opening the modal');
  await openPollModal(page);
  assert.ok(await page.locator('#poll-form').isVisible());
  await page.keyboard.press('Escape');
  await page.waitForSelector('#poll-modal.hidden', { state: 'attached', timeout: 5000 });
  await openPollModal(page);
  await page.fill('#poll-title', 'modal flow');
  const opts = page.locator('#poll-options input');
  await opts.nth(0).fill('a');
  await opts.nth(1).fill('b');
  await page.click('#poll-form button[type="submit"]');
  await page.waitForSelector('.poll-card', { timeout: 5000 });
  await page.waitForSelector('#poll-modal.hidden', { state: 'attached', timeout: 5000 });
  await page.close();
});

test('given message containing html when sent then it is rendered as literal text, not markup', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  await sendMsg(page, '<img src=x onerror=alert(1)>');
  await waitMsgText(page, '<img src=x onerror=alert(1)>');
  assert.equal(await page.locator('.msg-body img').count(), 0);
  await page.close();
});

test('given empty message when submitting then nothing is sent', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  await sendMsg(page, '   ');
  // negative assertion: nothing should be sent, so there is no DOM/network event to wait on;
  // bound a short window to let a hypothetical buggy send manifest
  await page.waitForTimeout(500);
  // a sent message clears the composer and only server errors toast
  assert.equal(await page.locator('#msg-input').inputValue(), '   ', 'composer not cleared: nothing was sent');
  assert.equal(await page.locator('.toast').count(), 0, 'no error toast');
  await page.close();
});

test('given single option poll when creating then server 400 surfaces as toast and the modal stays open', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  await openPollModal(page);
  await page.fill('#poll-title', 'bad poll');
  await page.locator('#poll-options input').nth(0).fill('only');
  await page.locator('.remove-option').nth(0).click(); // leaves 1 option
  await page.click('#poll-form button[type="submit"]');
  await page.waitForSelector('.toast', { timeout: 5000 });
  assert.match(await page.locator('.toast').textContent(), /at least 2 options/);
  assert.ok(await page.locator('#poll-modal').isVisible(), 'modal stays open on validation error');
  await page.close();
});

test('given server restarted with same db when reloading then history persists', { timeout: 30000 }, async () => {
  // isolated server on its own port+db so the shared server is not disturbed mid-suite
  const p = await freePort();
  const db = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-restart-')), 'chat.db');
  const base = `http://127.0.0.1:${p}`;
  let proc = await spawnServer(p, db);
  const page = await joinNewPage('alice', base);
  await sendMsg(page, 'survives restart');
  await waitMsgText(page, 'survives restart'); // ensure rendered
  await page.setInputFiles('#image-input', { name: 'restart.png', mimeType: 'image/png', buffer: TINY_PNG });
  await page.waitForSelector('#composer-attachment:not([hidden])', { timeout: 5000 });
  await page.click('#composer button[type="submit"]');
  await page.waitForSelector('.msg:not(.system) .msg-image', { timeout: 5000 });
  await page.close();
  await stopProc(proc);
  proc = await spawnServer(p, db); // same port + same db file
  const page2 = await joinNewPage('bob', base);
  const texts = await page2.locator('.msg .msg-body').allTextContents();
  assert.ok(texts.includes('survives restart'), `history after restart: ${JSON.stringify(texts)}`);
  await page2.waitForSelector('.msg:not(.system) .msg-image', { timeout: 5000 });
  assert.equal(await page2.locator('.msg:not(.system) .msg-image').count(), 1);
  await page2.close();
  await stopProc(proc);
  fs.rmSync(path.dirname(db), { recursive: true, force: true });
});

test('given second user joins then a system join message appears in the chat, and a leave message when they go', { timeout: 30000 }, async () => {
  const a = await joinNewPage('alice');
  const b = await joinNewPage('bob');
  await waitSysText(a, 'bob joined the party');
  assert.ok((await sysCount(a)) >= 1, 'system message uses the system style');
  await b.close();
  await waitSysText(a, 'bob left the party', 20000);
  await a.close();
});

test('given multi poll when voting two options then both count, re-click toggles off, and anyone can add an option', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  await openPollModal(page);
  await page.fill('#poll-title', 'pizza order');
  const opts = page.locator('#poll-options input');
  await opts.nth(0).fill('salami');
  await opts.nth(1).fill('hawaii');
  await page.check('#poll-multi');
  await page.click('#poll-form button[type="submit"]');
  const card = page.locator('.poll-card', { hasText: 'pizza order' });
  await card.waitFor({ timeout: 5000 });
  await page.waitForFunction(() => {
    const c = Array.from(document.querySelectorAll('.poll-card')).find((x) => x.textContent.includes('pizza order'));
    return !!c && c.querySelector('.poll-meta').textContent.includes('multi');
  }, null, { timeout: 5000 });

  await card.locator('.poll-option-btn').nth(0).click();
  await card.locator('.poll-option-btn').nth(1).click();
  await waitCardMeta(page, 'pizza order', '2 votes');
  // toggle: clicking the first option again withdraws that vote
  await card.locator('.poll-option-btn').nth(0).click();
  await waitCardMeta(page, 'pizza order', '1 vote');
  // append a free-text option while the poll is open
  await card.locator('.poll-add-option input').fill('funghi');
  await card.locator('.poll-add-option button').click();
  await page.waitForFunction(() => {
    const c = Array.from(document.querySelectorAll('.poll-card')).find((x) => x.textContent.includes('pizza order'));
    return !!c && Array.from(c.querySelectorAll('.poll-option-label > span:first-child')).some((s) => s.textContent === 'funghi');
  }, null, { timeout: 5000 });
  await page.close();
});

test('given files dir env when server starts then file api is enabled', { timeout: 20000 }, async () => {
  const p = await freePort();
  const dbDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-config-db-'));
  const files = fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-config-files-'));
  let proc = null;
  try {
    proc = await spawnServer(p, path.join(dbDir, 'chat.db'), files);
    const state = await fetch(`http://127.0.0.1:${p}/api/state`).then((r) => r.json());
    assert.equal(state.files_enabled, true);
    const listing = await fetch(`http://127.0.0.1:${p}/api/files`);
    assert.equal(listing.status, 200);
  } finally {
    await stopProc(proc);
    fs.rmSync(dbDir, { recursive: true, force: true });
    fs.rmSync(files, { recursive: true, force: true });
  }
});

test('given missing files dir env when server starts then startup fails', { timeout: 10000 }, async () => {
  const p = await freePort();
  const dbDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-invalid-db-'));
  const files = fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-invalid-files-'));
  const proc = spawn(BIN, [], {
    env: serverEnv(p, path.join(dbDir, 'chat.db'), path.join(files, 'missing')),
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let stderr = '';
  let exited = false;
  proc.stderr.on('data', (d) => { stderr += d.toString(); });
  try {
    const code = await new Promise((resolve) => {
      const timer = setTimeout(() => {
        proc.kill('SIGTERM');
        resolve(null);
      }, 3000);
      proc.once('exit', (code) => {
        exited = true;
        clearTimeout(timer);
        resolve(code);
      });
    });
    assert.notEqual(code, null, `server stayed running: ${stderr}`);
    assert.notEqual(code, 0, `server exited successfully: ${stderr}`);
  } finally {
    if (!exited) await stopProc(proc);
    fs.rmSync(dbDir, { recursive: true, force: true });
    fs.rmSync(files, { recursive: true, force: true });
  }
});

async function startFilesServer() {
  const p = await freePort();
  const dbDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-files-db-'));
  const files = fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-files-root-'));
  fs.writeFileSync(path.join(files, 'root.txt'), 'root content');
  fs.writeFileSync(path.join(files, '.hidden'), 'hidden');
  fs.mkdirSync(path.join(files, 'folder'));
  fs.writeFileSync(path.join(files, 'folder', 'nested.txt'), 'nested content');
  try {
    const proc = await spawnServer(p, path.join(dbDir, 'chat.db'), files);
    return { proc, base: `http://127.0.0.1:${p}`, dbDir, files };
  } catch (error) {
    fs.rmSync(dbDir, { recursive: true, force: true });
    fs.rmSync(files, { recursive: true, force: true });
    throw error;
  }
}

async function stopFilesServer(server) {
  await stopProc(server.proc);
  fs.rmSync(server.dbDir, { recursive: true, force: true });
  fs.rmSync(server.files, { recursive: true, force: true });
}

async function openFilesView(page) {
  await page.waitForSelector('#view-nav:not([hidden])', { timeout: 5000 });
  await page.click('#view-files-btn');
  await page.waitForSelector('#files-panel:not([hidden])', { timeout: 5000 });
}

test('given files feature when files view opens then host folders downloads and external refresh work', { timeout: 30000 }, async () => {
  const server = await startFilesServer();
  let page = null;
  try {
    page = await joinNewPage('alice', server.base);
    await openFilesView(page);
    assert.ok(await page.locator('#chat-view').isHidden(), 'chat hides while the files view is open');
    await page.waitForSelector('#file-list a:has-text("root.txt")', { timeout: 5000 });
    assert.ok(!(await page.locator('#files-panel').textContent()).includes('.hidden'));
    await page.locator('#file-list button', { hasText: 'folder' }).click();
    await page.waitForSelector('#file-list a:has-text("nested.txt")', { timeout: 5000 });
    const downloadPromise = page.waitForEvent('download');
    await page.locator('#file-list a', { hasText: 'nested.txt' }).click();
    const download = await downloadPromise;
    assert.equal(download.suggestedFilename(), 'nested.txt');
    const downloadPath = await download.path();
    assert.ok(downloadPath);
    assert.equal(fs.readFileSync(downloadPath, 'utf8'), 'nested content');
    fs.writeFileSync(path.join(server.files, 'folder', 'external.txt'), 'external');
    await page.click('#files-refresh');
    await page.waitForSelector('#file-list a:has-text("external.txt")', { timeout: 5000 });
    await page.click('#view-chat-btn');
    await page.waitForSelector('#chat-view:not([hidden])', { timeout: 5000 });
    assert.ok(await page.locator('#files-panel').isHidden(), 'files view hides when switching back to chat');
  } finally {
    if (page) await page.close();
    await stopFilesServer(server);
  }
});

test('given multiple files when uploading from a subfolder then uploads are sequential to root with progress and SSE', { timeout: 30000 }, async () => {
  const server = await startFilesServer();
  const uploadDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lan-chatty-upload-'));
  const first = path.join(uploadDir, 'one.txt');
  const second = path.join(uploadDir, 'two.txt');
  fs.writeFileSync(first, 'one');
  fs.writeFileSync(second, 'two');
  let a = null;
  let b = null;
  try {
    a = await joinNewPage('alice', server.base);
    b = await joinNewPage('bob', server.base);
    await openFilesView(a);
    await openFilesView(b);
    await a.locator('#file-list button', { hasText: 'folder' }).click();
    await a.waitForSelector('#file-list a:has-text("nested.txt")', { timeout: 5000 });
    assert.equal((await a.locator('#file-upload-btn').textContent()).trim(), 'upload to /');
    let active = 0;
    let maxActive = 0;
    await a.route('**/api/files?name=*', async (route) => {
      active += 1;
      maxActive = Math.max(maxActive, active);
      try {
        const response = await route.fetch();
        await new Promise((resolve) => setTimeout(resolve, 150));
        await route.fulfill({ response });
      } finally {
        active -= 1;
      }
    });
    await a.setInputFiles('#file-input', [first, second]);
    await a.waitForFunction(() => {
      const rows = Array.from(document.querySelectorAll('.file-progress-row'));
      return rows.length === 2 && rows[1].querySelector('.file-progress-status')?.textContent === 'waiting';
    }, null, { timeout: 5000 });
    await a.waitForFunction(() => {
      const rows = Array.from(document.querySelectorAll('.file-progress-row'));
      return rows.length === 2 && rows.every((row) => row.querySelector('progress')?.value === 100 && row.textContent.includes('done'));
    }, null, { timeout: 10000 });
    assert.equal(maxActive, 1, 'browser must upload one file at a time');
    await b.waitForSelector('#file-list a:has-text("one.txt")', { timeout: 5000 });
    await b.waitForSelector('#file-list a:has-text("two.txt")', { timeout: 5000 });
    assert.equal(await a.locator('#file-list a:has-text("one.txt")').count(), 0, 'subfolder view must not show root uploads');
    assert.ok(fs.existsSync(path.join(server.files, 'one.txt')));
    assert.ok(fs.existsSync(path.join(server.files, 'two.txt')));
    assert.ok(!fs.existsSync(path.join(server.files, 'folder', 'one.txt')));
    await a.locator('#files-breadcrumbs button').first().click();
    await a.waitForSelector('#file-list a:has-text("one.txt")', { timeout: 5000 });
  } finally {
    if (a) await a.close();
    if (b) await b.close();
    await stopFilesServer(server);
    fs.rmSync(uploadDir, { recursive: true, force: true });
  }
});

test('given files feature disabled when app opens then files view and switch are hidden', { timeout: 20000 }, async () => {
  const page = await joinNewPage('alice');
  assert.ok(await page.locator('#view-nav').isHidden());
  assert.ok(await page.locator('#files-panel').isHidden());
  assert.ok(await page.locator('#chat-view').isVisible());
  await page.close();
});
