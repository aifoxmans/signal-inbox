const { chromium } = require('playwright-core');
const assert = require('node:assert/strict');
const { createServer } = require('node:http');
const root = 'http://127.0.0.1:8080';
(async () => {
  const browser = await chromium.launch({ channel: 'chrome', headless: true });
  const api = async (path, payload, token = '') => {
    const res = await fetch(root + '/api/' + path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token },
      body: JSON.stringify(payload),
    });
    assert.equal(res.status, 200);
    return res.json();
  };
  const { token } = await api('auth/register', {
    tenant_name: 'Browser',
    email: 'browser@example.test',
    password: 'testing-only',
  });
  const { id, signing_key } = await api(
    'webchat/sites',
    { name: 'Store', origins: ['http://127.0.0.1:8089'] },
    token,
  );
  const host = createServer((_, res) =>
    res.end('<script src="' + root + '/widget.js" data-site-id="' + id + '"></script>'),
  );
  await new Promise((resolve) => host.listen(8089, '127.0.0.1', resolve));
  const admin = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const guest = await browser.newPage({ viewport: { width: 375, height: 740 }, locale: 'en-US' });
  const errors = [];
  for (const p of [admin, guest]) {
    p.on('pageerror', (e) => {
      console.error(e.stack);
      errors.push(e.message);
    });
    p.setDefaultTimeout(12000);
  }
  try {
    await admin.addInitScript((t) => localStorage.setItem('si_token', t), token);
    await admin.goto(root + '/#/desk');
    await admin.getByText('接待在线').waitFor();
    const fs = require('node:fs');
    const css = fs
      .readFileSync('node_modules/@fontsource/noto-sans-sc/400.css', 'utf8')
      .replace(
        /url\\?\((?:['"])?\.\/(files\/[^)'"]+)(?:['"])?\)/g,
        (_, file) =>
          'url(data:font/woff2;base64,' +
          fs.readFileSync('node_modules/@fontsource/noto-sans-sc/' + file).toString('base64') +
          ')',
      );
    await admin.addStyleTag({ content: css + "body{font-family:'Noto Sans SC',sans-serif!important}" });
    await guest.goto('http://127.0.0.1:8089');
    await guest.locator('button').click();
    const frame = guest.frameLocator('iframe');
    await frame.locator('textarea').fill('Question from store');
    await frame.getByText('Send', { exact: true }).click();
    await admin.getByText('Question from store', { exact: true }).click();
    await admin.getByRole('button', { name: /认领|人工接管/ }).click();
    await admin.locator('textarea').fill('From support');
    await admin.getByRole('button', { name: '发送', exact: true }).click();
    await frame.getByText('From support').waitFor();
    await admin.screenshot({ path: 'desk.png' });
    await guest.screenshot({ path: 'mobile.png' });
    await frame.locator('input[type=file]').setInputFiles('mobile.png');
    await admin.waitForFunction(() => document.querySelector('.sc-line img')?.naturalWidth === 375);
    await admin.locator('input[type=file]').setInputFiles('mobile.png');
    await frame.locator('.sc-line img').nth(1).waitFor();
    await guest.reload();
    await guest.locator('button').click();
    await frame.getByText('From support').waitFor();
    await guest.goto(root + '/chat/' + id);
    await guest.locator('textarea').fill('Mobile web');
    await guest.getByText('Send', { exact: true }).click();
    await guest.getByText('Mobile web').waitFor();
    await admin.goto(root + '/#/chat-stats');
    await admin.getByText('咨询来源').waitFor();
    await admin.goto(root + '/#/knowledge');
    await admin.getByLabel('标题 / 常见问题').fill('Where?');
    await admin.locator('.sc-form textarea').fill('At home.');
    await admin.getByRole('button', { name: '发布', exact: true }).click();
    await admin.locator('.sc-item').filter({ hasText: 'Where?' }).waitFor();
    await admin.goto(root + '/#/sites');
    const logo = await admin.evaluate(() => {
      const c = document.createElement('canvas');
      const ctx = c.getContext('2d');
      for (let i = 0; i < 50; i++) ctx.fillText('客服' + i, i * 5, i * 3);
      return c.toDataURL('image/webp');
    });
    assert.ok(logo.startsWith('data:image/webp;base64,') && logo.length > 500);
    await admin.getByLabel('站点头像').fill(logo.split(',')[1]);
    assert.ok((await admin.getByLabel('站点头像').inputValue()) === logo);
    await admin.waitForFunction(() => document.querySelector('.sc-preview img')?.naturalWidth === 300);
    await admin.getByLabel('站点头像').fill(logo.replace(',', ', '));
    await admin.getByRole('button', { name: '保存设置' }).click();
    await admin.getByText('站点已保存').waitFor();
    await guest.reload();
    await guest.waitForFunction(() => document.querySelector('.sc-guest header img')?.naturalWidth === 300);
    // A slow list response must not expose an empty, editable form before the site arrives.
    await admin.route('**/api/webchat/sites', async (route) => {
      await new Promise((resolve) => setTimeout(resolve, 350));
      await route.continue();
    });
    await admin.reload();
    assert.ok((await admin.getByLabel('站点头像').inputValue()) === logo);
    await admin.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: root });
    await admin.bringToFront();
    await admin.getByRole('button', { name: '会员签名', exact: true }).click();
    await admin.getByRole('button', { name: '复制当前签名密钥' }).click();
    await admin.getByText(/已复制当前密钥/).waitFor();
    assert.ok((await admin.evaluate(() => navigator.clipboard.readText())) === signing_key);
    await admin.getByRole('button', { name: 'H5 链接' }).click();
    await admin.getByText('下载二维码').waitFor();
    assert.deepEqual(errors, []);
  } finally {
    console.log('Browser errors', errors);
    await admin.screenshot({ path: 'admin-final.png' });
    await guest.screenshot({ path: 'guest-final.png' });
    await browser.close();
    host.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
