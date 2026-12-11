// With the local web dev server running and playwright-cli open on its origin:
// playwright-cli run-code --filename scripts/test-telegram-verify.js
async (page) => {
  const { origin, hostname } = new URL(page.url());
  if (!['localhost', '127.0.0.1'].includes(hostname)) throw new Error('Open the local web app first');
  const channel = { channel_id: 'fixture', kind: 'telegram', name: 'Test TG' };
  let stage;
  await page.addInitScript(() => localStorage.setItem('si_token', 'fixture'));
  await page.route('**/api/**', async route => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith('/verify')) {
      const { password } = route.request().postDataJSON();
      stage = password === ' test 密码! ' ? 'online' : 'awaiting_password';
      if (password && stage === 'awaiting_password')
        return route.fulfill({ status: 400, json: { error: { code: 'INVALID_PASSWORD' } } });
      return route.fulfill({ json: { state: stage } });
    }
    if (path === '/api/channels')
      return route.fulfill({ json: [{ ...channel, raw_state: stage, status: stage === 'online' ? 'online' : 'awaiting_verify' }] });
    return route.fulfill({ json: path.endsWith('/chats') ? [] : {} });
  });

  const code = page.locator('input[autocomplete="one-time-code"]');
  const password = page.locator('input[name="si-tg-2fa"]');
  const submit = page.getByRole('button', { name: '验证并上线' });
  const start = async () => {
    stage = 'awaiting_code';
    await page.goto('about:blank');
    await page.goto(origin + '/#/channels');
    await page.getByRole('button', { name: '去验证' }).click();
  };
  // A silent autofill can replace a non-empty value, fill an empty input, or clear it.
  const autofill = (field, value) => field.evaluate((el, v) => { el.value = v; }, value);
  const checkSubmit = async (expected, status) => {
    const response = page.waitForResponse(r => r.url().endsWith('/sessions/fixture/verify'));
    await submit.click();
    const result = await response;
    const actual = result.request().postDataJSON();
    if (result.status() !== status || actual.code !== expected.code ||
        actual.password !== expected.password || ('password' in actual) !== ('password' in expected))
      throw new Error('Verification request differed from the visible form');
  };

  await start();
  await code.fill('11111');
  await password.fill('stale');
  await autofill(code, ' 54321 ');
  await autofill(password, ' test 密码! ');
  await checkSubmit({ code: '54321', password: ' test 密码! ' }, 200);
  await submit.waitFor({ state: 'hidden' });

  await start();
  await autofill(code, '54321');
  await password.fill('stale');
  await autofill(password, '');
  await checkSubmit({ code: '54321' }, 200);
  await code.waitFor({ state: 'hidden' });
  await autofill(password, ' test 密码! ');
  await checkSubmit({ code: '', password: ' test 密码! ' }, 200);
  await submit.waitFor({ state: 'hidden' });

  await start();
  await code.fill('54321');
  await password.fill('incorrect');
  await checkSubmit({ code: '54321', password: 'incorrect' }, 400);
  await code.waitFor({ state: 'hidden' });
  await autofill(password, ' test 密码! ');
  await checkSubmit({ code: '', password: ' test 密码! ' }, 200);
  await submit.waitFor({ state: 'hidden' });
}
