const { chromium } = require('playwright-core');
const assert = require('node:assert/strict');
const { createServer } = require('node:http');
const root = 'http://127.0.0.1:8080';
async function checkGuide(guest, css, id, secret) {
  for (const [path, mime, sample] of [
    ['/docs/webchat/', 'text/html', 'SignalChat.identify'],
    ['/docs/webchat', 'text/html', 'signalchat:ready'],
    ['/docs/webchat.md', 'text/markdown', 'POST /api/public/chat/session'],
    ['/docs/webchat-ai.md', 'text/markdown', 'HMAC-SHA256'],
    ['/llms.txt', 'text/plain', '/docs/webchat-ai.md'],
  ]) {
    const response = await fetch(root + path);
    assert.equal(response.status, 200);
    assert.ok(response.headers.get('content-type').startsWith(mime));
    const text = await response.text();
    assert.ok(text.includes(sample) && !text.includes(secret) && !text.includes(id));
  }
  assert.equal((await fetch(root + '/docs/missing.md')).status, 404);
  await guest.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: root });
  await guest.goto(root + '/docs/webchat/?site=' + id);
  await guest.bringToFront();
  assert.equal(await guest.locator('#site-id').inputValue(), id);
  assert.equal(await guest.locator('article h2').count(), 8);
  assert.equal(await guest.locator('iframe').count(), 0);
  const clipboard = () => guest.evaluate(() => navigator.clipboard.readText());
  await guest.locator('#share').click();
  assert.equal(await clipboard(), root + '/docs/webchat/?site=' + id);
  await guest.getByText('复制代码', { exact: true }).first().click();
  const snippet = await clipboard();
  assert.ok(snippet.includes(root + '/widget.js') && snippet.includes(id) && !snippet.includes(secret));
  await guest.getByText('复制 AI 接入指令', { exact: true }).click();
  const prompt = await clipboard();
  assert.match(prompt, /先确认身份方式/);
  const mode = guest.getByLabel('访客身份');
  await mode.selectOption('member');
  await guest.locator('#share').click();
  const memberUrl = await clipboard();
  assert.equal(memberUrl, root + '/docs/webchat/?site=' + id + '&identity=member');
  await guest.goto(memberUrl);
  assert.equal(await mode.inputValue(), 'member');
  await guest.locator('#prompt').click();
  const signed = await clipboard();
  assert.ok(
    signed.includes('已选择会员签名') && signed.includes('CHAT_SECRET') && !signed.includes(secret),
  );
  const [download] = await Promise.all([
    guest.waitForEvent('download'),
    guest.locator('#download-ai').click(),
  ]);
  const offline = require('node:fs').readFileSync(await download.path(), 'utf8');
  assert.ok(offline.includes(signed) && offline.includes(root + '/widget.js') && !offline.includes(secret));
  await mode.selectOption('anonymous');
  await guest.locator('#prompt').click();
  assert.match(await clipboard(), /已选择匿名接入/);
  await mode.selectOption('ask');
  assert.ok(
    prompt.includes(id) && prompt.includes(root + '/docs/webchat-ai.md') && !prompt.includes(secret),
  );
  await guest.locator('#site-id').fill('invalid-id');
  assert.ok(await guest.locator('#share').isDisabled());
  assert.ok(await guest.locator('#download-ai').isDisabled());
  await guest.locator('#site-id').fill('');
  assert.ok((await guest.locator('pre').first().innerText()).includes('SITE_ID'));
  await guest.addStyleTag({
    content: css + "body,button{font-family:'Noto Sans SC',sans-serif!important}",
  });
  await guest.evaluate(() => document.fonts.ready);
  await guest.locator('#status').waitFor({ state: 'hidden' });
  await guest.evaluate(() => {
    document.activeElement.blur();
    window.scrollTo(0, 0);
  });
  assert.ok(await guest.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await guest.screenshot({ path: 'docs-mobile.png' });
  await guest.setViewportSize({ width: 1360, height: 950 });
  await guest.screenshot({ path: 'docs-desktop.png' });
  await guest.setViewportSize({ width: 375, height: 740 });
  return snippet;
}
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
  let snippet = '';
  const host = createServer((_, res) => res.end(snippet));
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
    let auditQueries = 0;
    admin.on('request', (r) => {
      if (r.url().includes('/api/audit-logs')) auditQueries++;
    });
    await admin.goto(root + '/#/settings');
    const storage = admin.getByRole('region', { name: 'S3C 附件存储' });
    await storage.getByText('服务器默认', { exact: true }).waitFor();
    assert.equal(auditQueries, 0);
    await storage.getByLabel('S3C Token').fill('tenant-fixture');
    await storage.getByLabel('对象前缀').fill('signal-inbox/browser');
    await storage.getByText('测试签名').click();
    await storage.getByText(/签名测试通过/).waitFor();
    await storage.getByText('保存 S3C').click();
    await storage.getByText('租户配置', { exact: true }).waitFor();
    await admin.reload();
    await storage.getByText('租户配置', { exact: true }).waitFor();
    assert.equal(await storage.getByLabel('S3C Token').inputValue(), '');
    assert.equal(await storage.getByLabel('对象前缀').inputValue(), 'signal-inbox/browser');
    assert.equal(auditQueries, 0);
    // A saved override must serve both widget and channel transfers.
    await storage.getByText('测试签名').click();
    await storage.getByText(/签名测试通过/).waitFor();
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
    // Use the exact HTML copied from the anonymous public guide as the live embed.
    snippet = await checkGuide(guest, css, id, signing_key);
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
    // The host backend signs a fresh proof on each account switch. The browser
    // only receives the proof, never the site secret.
    const identify = async (member) => {
      const { createHmac, randomUUID } = require('node:crypto');
      const payload = JSON.stringify({
        site: id,
        member,
        exp: Math.floor(Date.now() / 1000) + 120,
        nonce: randomUUID(),
      });
      const signature = createHmac('sha256', signing_key).update(payload).digest('hex');
      const started = guest.waitForResponse(
        (r) =>
          r.url() === root + '/api/public/chat/session' &&
          r.request().postDataJSON()?.identity?.payload === payload,
      );
      await guest.evaluate((proof) => window.SignalChat.identify(proof), { payload, signature });
      assert.equal((await started).status(), 200);
      await frame.locator('textarea:enabled').waitFor();
    };
    await identify('shop-a');
    await frame.getByText('From support').waitFor({ state: 'hidden' });
    await frame.locator('textarea').fill('Private shop account A');
    await frame.getByText('Send', { exact: true }).click();
    await frame.getByText('Private shop account A').waitFor();
    await guest.evaluate(() => window.SignalChat.logout());
    await identify('shop-b');
    await frame.getByText('Private shop account A').waitFor({ state: 'hidden' });
    await frame.locator('textarea').fill('Private shop account B');
    await frame.getByText('Send', { exact: true }).click();
    await frame.getByText('Private shop account B').waitFor();
    await identify('shop-a');
    await frame.getByText('Private shop account A').waitFor();
    assert.equal(await frame.getByText('Private shop account B').count(), 0);
    console.log('Web widget member signing, account isolation and member resume OK');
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
      c.width = c.height = 300;
      const ctx = c.getContext('2d');
      ctx.fillStyle = '#5037b6';
      ctx.fillRect(0, 0, 300, 300);
      ctx.fillStyle = 'white';
      ctx.font = 'bold 180px sans-serif';
      ctx.textAlign = 'center';
      ctx.fillText('S', 150, 215);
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
    const docsUrl = await admin.getByRole('link', { name: /公开接入文档/ }).getAttribute('href');
    assert.equal(docsUrl, root + '/docs/webchat/?site=' + id);
    await admin.getByText('复制 AI 接入指令', { exact: true }).click();
    const prompt = await admin.evaluate(() => navigator.clipboard.readText());
    assert.ok(prompt.includes(id) && !prompt.includes(token) && !prompt.includes(signing_key));
    await admin.getByLabel('AI 接入身份方式').selectOption('member');
    assert.equal(
      await admin.getByRole('link', { name: /公开接入文档/ }).getAttribute('href'),
      docsUrl + '&identity=member',
    );
    await admin.getByText('复制 AI 接入指令', { exact: true }).click();
    assert.match(await admin.evaluate(() => navigator.clipboard.readText()), /已选择会员签名/);
    await admin.getByRole('button', { name: '会员签名', exact: true }).click();
    await admin.getByText('复制 AI 接入指令', { exact: true }).click();
    const memberPrompt = await admin.evaluate(() => navigator.clipboard.readText());
    assert.ok(
      memberPrompt.includes('会员签名') &&
        !memberPrompt.includes('默认匿名') &&
        !memberPrompt.includes(signing_key),
    );
    await admin.getByRole('button', { name: '复制当前签名密钥' }).click();
    await admin.getByText(/已复制当前密钥/).waitFor();
    assert.ok((await admin.evaluate(() => navigator.clipboard.readText())) === signing_key);
    await admin.getByRole('button', { name: 'H5 链接' }).click();
    await admin.getByText('下载二维码').waitFor();
    // The channel card uses the saved logo on both REST load and live updates.
    const updateSite = (changes) => api('webchat/sites', { id, ...changes }, token);
    await updateSite({ bound: true });
    await admin.goto(root + '/#/channels');
    const card = admin.locator('.channel-card').filter({ hasText: 'Web 在线客服' });
    const loaded = () =>
      admin.waitForFunction((src) => {
        const image = document.querySelector('.channel-ico.site-logo');
        return image?.naturalWidth === 300 && image.src === src && image.offsetWidth === 40;
      }, logo);
    await loaded();
    await admin.addStyleTag({
      content: css + "body,button{font-family:'Noto Sans SC',sans-serif!important}",
    });
    await admin.evaluate(() => document.fonts.ready);
    await card.screenshot({ path: 'channel-logo.png' });
    await updateSite({ name: 'Store Support' });
    await card.getByText('Store Support', { exact: true }).waitFor();
    await loaded();
    const fallback = card.locator('.channel-ico.webchat');
    await updateSite({ logo: '' });
    await fallback.waitFor();
    assert.notEqual(await fallback.evaluate((el) => getComputedStyle(el).backgroundImage), 'none');
    await card.screenshot({ path: 'channel-default.png' });
    await admin.route('https://logo.invalid/image.png', (route) => route.abort());
    const broken = admin.waitForRequest('https://logo.invalid/image.png');
    await updateSite({ logo: 'https://logo.invalid/image.png' });
    await broken;
    await fallback.waitFor();
    await updateSite({ logo: logo.split(',')[1] });
    await loaded();
    const instance = await api('qq/instances', { name: '海外仓咨询' }, token);
    const qq = 'qq/instances/' + instance.id;
    const qqUser = (await api(qq + '/mock-login', {}, token)).qq_uin;
    const inject = async (mid, message, privateChat = true) =>
      api(
        qq + '/mock-event',
        {
          event: {
            post_type: 'message',
            message_type: privateChat ? 'private' : 'group',
            group_id: 10001,
            user_id: 1234567,
            self_id: qqUser,
            message_id: mid,
            sender: { nickname: '小陈' },
            message,
            time: Math.floor(Date.now() / 1000),
          },
        },
        token,
      );
    await admin.goto(root + '/#/dialogs');
    await admin.getByRole('button', { name: /开通会话/ }).click();
    const dialog = admin.getByRole('dialog');
    await dialog.getByLabel('会话类型').selectOption('private');
    await dialog.getByLabel('联系人数字 ID').fill('1234567');
    await dialog.getByLabel('联系人备注').fill('小陈 · 深圳');
    await dialog.getByLabel('接待模式').selectOption('assist');
    await dialog.getByLabel(/识别图片文字/).check();
    await dialog.getByLabel(/确认已获账号/).check();
    await dialog.getByText('保存授权').click();
    await admin.getByText('人工接管', { exact: true }).waitFor();
    const img = fs.readFileSync('mobile.png').toString('base64');
    await inject(44, [{ type: 'image', data: { url: 'base64://' + img } }]);
    await admin.waitForFunction(() => document.querySelector('.dc-bubble img')?.naturalWidth === 375);
    await admin.locator('.dc-ocr').filter({ hasText: '每天 300 单' }).waitFor();
    await admin.getByText('人工接管', { exact: true }).click();
    await admin.getByText('引用回复', { exact: true }).click();
    await admin.getByText(/生成回复草稿/).click();
    await admin.waitForFunction(() =>
      document.querySelector('.dc-main textarea')?.value.includes('哪个地区'),
    );
    admin.once('dialog', (d) => d.accept());
    await admin.getByText('确认发送', { exact: true }).click();
    await admin.getByText(/模拟成功/).waitFor();
    await admin.addStyleTag({
      content: css + "body,button,input,textarea,select{font-family:'Noto Sans SC',sans-serif!important}",
    });
    await admin.evaluate(() => document.fonts.ready);
    await admin.locator('.toasts .toast').first().waitFor({ state: 'hidden' });
    await admin.screenshot({ path: 'channel-desk.png' });
    await admin.setViewportSize({ width: 390, height: 844 });
    await admin.screenshot({ path: 'channel-mobile.png' });
    assert.ok(
      await admin
        .getByText('确认发送', { exact: true })
        .evaluate((el) => el.getBoundingClientRect().bottom <= window.innerHeight),
    );
    const qqLeads = async () =>
      (
        await fetch(root + '/api/leads?platform=qq', { headers: { Authorization: 'Bearer ' + token } })
      ).json();
    const before = await qqLeads();
    assert.ok(
      before.items.some(
        (l) => l.community_external_id === 'private:1234567' && l.text.includes('每天 300 单'),
      ),
    );
    await admin.getByText('创建线索', { exact: true }).click();
    await admin.getByText('已建线索', { exact: true }).waitFor();
    assert.equal((await qqLeads()).total, before.total);
    const headers = { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token };
    const groups = await fetch(root + '/api/' + qq + '/groups', {
      method: 'PUT',
      headers,
      body: JSON.stringify({ groups: [{ external_id: '10001', name: '测试群', enabled: true }] }),
    });
    assert.ok(groups.ok);
    const list = await (await fetch(root + '/api/dialogs', { headers })).json();
    const kb = await api(
      'webchat/knowledge',
      { site: id, title: 'Returns', text: 'Returns within 14 days', published: true },
      token,
    );
    const auto = await api(
      'dialogs',
      {
        source: list.sources[0].id,
        kind: 'group',
        peer: '10001',
        mode: 'auto',
        site: id,
        ack: true,
        auto_ack: true,
      },
      token,
    );
    const history = async () => (await fetch(root + '/api/dialogs/' + auto.id, { headers })).json();
    const text = { type: 'text', data: { text: 'Returns?' } };
    await inject(45, [text], false);
    assert.equal((await history()).messages.length, 1);
    await inject(46, [{ type: 'at', data: { qq: qqUser } }, text], false);
    for (let n = 0; n < 80; n++) {
      if ((await history()).messages.some((m) => m.state === 'simulated')) break;
      await new Promise((ok) => setTimeout(ok, 100));
    }
    const sent = (await history()).messages.filter((m) => m.role === 'ai');
    assert.equal(sent.length, 1);
    assert.equal(sent[0].text, '退货期限为 14 天。');
    await inject(
      47,
      [
        { type: 'at', data: { qq: qqUser } },
        { type: 'text', data: { text: '转人工' } },
      ],
      false,
    );
    await admin.getByText('待接管', { exact: true }).waitFor({ state: 'attached' });
    assert.ok((await history()).room.waiting);
    await admin.setViewportSize({ width: 1280, height: 900 });
    await admin.goto(root + '/#/settings');
    await storage.getByText('租户配置', { exact: true }).waitFor();
    await admin.addStyleTag({
      content: css + "body,button,input,textarea,select{font-family:'Noto Sans SC',sans-serif!important}",
    });
    await admin.evaluate(() => document.fonts.ready);
    await storage.screenshot({ path: 's3c-settings.png' });
    const reception = admin.getByRole('region', { name: '客服接待对接' });
    await reception.getByText('配置接待').click();
    assert.ok(await reception.getByRole('button', { name: /Signal APP/ }).isDisabled());
    await reception.getByLabel('企业 ID（CorpID）').fill('wwDemoCompany');
    await reception.getByLabel('AppID（AgentId）').fill('1000861');
    await reception.getByLabel('AppSecret').fill('demoWecomSecret5678');
    await reception.getByLabel('回调 Token').fill('CallbackTestToken');
    await reception.getByLabel('EncodingAESKey').fill('a'.repeat(43));
    await reception.getByLabel('成员 UserID 1').fill('support_01');
    await reception.getByText('保存接待配置').click();
    await reception.getByText('已停用', { exact: true }).waitFor();
    assert.equal(await reception.getByLabel('AppSecret').inputValue(), '');
    assert.equal(await reception.getByLabel('AppSecret').getAttribute('placeholder'), 'demo••••••5678');
    assert.ok((await reception.locator('#wc-url').textContent()).startsWith(root + '/api/public/wecom/'));
    await reception.getByLabel('启用企业微信接待').check();
    await reception.getByText('保存接待配置').click();
    await reception.getByText('企业微信已启用', { exact: true }).waitFor();
    await admin.waitForFunction(() => !document.querySelector('.toast'));
    await admin.evaluate(() => window.scrollTo(0, 0));
    await reception.screenshot({ path: 'wecom-settings.png' });
    await admin.setViewportSize({ width: 375, height: 810 });
    await admin.evaluate(() => window.scrollTo(0, 0));
    assert.ok(await reception.evaluate((node) => node.scrollWidth <= node.clientWidth + 1));
    await reception.screenshot({ path: 'wecom-mobile.png' });
    await admin.setViewportSize({ width: 1280, height: 900 });
    admin.once('dialog', (d) => d.accept());
    await reception.getByText('清除配置').click();
    await reception.getByText('未配置', { exact: true }).waitFor();
    await reception.getByText('收起', { exact: true }).click();
    const audit = admin.getByRole('region', { name: '审计日志' });
    assert.equal(auditQueries, 0);
    await audit.getByText('清理设置', { exact: true }).click();
    const policy = admin.getByRole('dialog', { name: '审计日志清理' });
    await policy.getByRole('switch').click();
    await policy.getByLabel('保留天数').fill('30');
    admin.once('dialog', (d) => d.accept());
    await policy.getByText('保存清理设置').click();
    await audit.getByText('自动保留 30 天').waitFor();
    for (let i = 0; i < 26; i++)
      assert.equal(
        (
          await fetch(root + '/api/audit-settings', {
            method: 'PUT',
            headers,
            body: JSON.stringify({ days: 30, enabled: true }),
          })
        ).status,
        200,
      );
    await audit.getByText('查看日志').click();
    await audit.locator('.audit-row').first().waitFor();
    assert.equal(await audit.locator('.audit-row').count(), 25);
    await audit.getByText('下一页').click();
    await audit.getByText(/第 2 页/).waitFor();
    await audit.getByText('上一页').click();
    await audit.getByLabel('动作类型（包含）').fill('s3c.');
    await audit.getByText('筛选', { exact: true }).click();
    await audit.getByText('s3c.updated', { exact: true }).click();
    await admin
      .getByRole('dialog', { name: '审计详情' })
      .getByText(/token_changed/)
      .waitFor();
    await admin.keyboard.press('Escape');
    await audit.getByText('清理设置', { exact: true }).click();
    admin.once('dialog', (d) => d.accept());
    await policy.getByText('立即清理过期日志').click();
    await admin.getByText('已清理 0 条日志', { exact: true }).waitFor();
    await audit.getByText('清理设置', { exact: true }).click();
    await policy.screenshot({ path: 'audit-settings.png' });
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
