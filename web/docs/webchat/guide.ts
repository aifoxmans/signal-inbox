import { guideUrl, integrationPrompt, isSiteId, type IdentityMode } from '../../src/chat/integration';

const site = document.querySelector<HTMLInputElement>('#site-id')!;
const hint = document.querySelector('#hint')!;
const status = document.querySelector('#status')!;
const button = (id: string) => document.querySelector<HTMLButtonElement>('#' + id)!;
const initial = new URLSearchParams(location.search).get('site') ?? '';
if (isSiteId(initial)) site.value = initial;
const identity = document.querySelector<HTMLSelectElement>('#identity-mode')!;
const inputMode = new URLSearchParams(location.search).get('identity');
if (inputMode === 'member' || inputMode === 'anonymous') identity.value = inputMode;
function mode(): IdentityMode {
  return identity.value === 'member' || identity.value === 'anonymous' ? identity.value : 'ask';
}
function describeMode() {
  document.querySelector('#identity-hint')!.textContent = {
    ask: '已有登录用户的业务系统建议选择会员签名。选择结果会写入分享链接、AI 指令和下载的 AI 说明。',
    member: '网站挂件和原生小程序通过业务后端签发凭据。请按下方「会员签名」章节接入，勿向 AI 提供密钥。',
    anonymous: '适用于匿名网站挂件、独立 H5、二维码和小程序。无需配置业务签名接口。',
  }[mode()];
}
identity.onchange = describeMode;
describeMode();

let timer: number;
async function copy(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    status.textContent = label;
    window.clearTimeout(timer);
    timer = window.setTimeout(() => (status.textContent = ''), 2400);
  } catch {
    window.prompt('请手动复制', text);
  }
}

const blocks = Array.from(document.querySelectorAll<HTMLElement>('article pre code')).map((code) => {
  const pre = code.parentElement!;
  const bar = document.createElement('div');
  bar.className = 'codebar';
  bar.textContent = code.className.replace('language-', '').toUpperCase();
  const action = document.createElement('button');
  action.textContent = '复制代码';
  action.onclick = () => copy(code.textContent!.trimEnd(), '代码已复制');
  bar.append(action);
  pre.before(bar);
  return { code, template: code.textContent!, action };
});

function personalize(template: string, id: string) {
  return template
    .replaceAll('https://support.example.com', location.origin)
    .replaceAll('wss://support.example.com', location.origin.replace(/^http/, 'ws'))
    .replaceAll('Host: support.example.com', 'Host: ' + location.host)
    .replace(/\bSITE_ID\b/g, id || 'SITE_ID');
}
const inline = Array.from(document.querySelectorAll('article :not(pre) > code'))
  .filter((node) => node.textContent?.includes('support.example.com') || node.textContent === 'SITE_ID')
  .map((node) => ({ node, template: node.textContent! }));
function update() {
  const value = site.value.trim().toLowerCase();
  const invalid = !!value && !isSiteId(value);
  const id = invalid ? '' : value;
  site.setAttribute('aria-invalid', String(invalid));
  hint.textContent = invalid
    ? '请输入完整的站点 UUID，请勿填写签名密钥。'
    : id
      ? '示例及分享链接已使用这个公开 ID。'
      : '只需公开 ID，请勿填写签名密钥。';
  button('download-ai').disabled = button('prompt').disabled = button('share').disabled = invalid;
  for (const { code, template, action } of blocks) {
    code.textContent = personalize(template, id);
    action.disabled = invalid;
  }
  for (const { node, template } of inline) node.textContent = personalize(template, id);
}
site.oninput = update;
update();
button('prompt').onclick = () =>
  copy(integrationPrompt(site.value.trim().toLowerCase(), undefined, mode()), '已复制 AI 接入指令');
button('share').onclick = () => copy(guideUrl(site.value.trim().toLowerCase(), mode()), '已复制文档链接');
button('download-ai').onclick = async () => {
  const id = site.value.trim().toLowerCase();
  const prompt = integrationPrompt(id, undefined, mode());
  try {
    const response = await fetch('/docs/webchat-ai.md');
    if (!response.ok) throw new Error();
    const body = personalize(await response.text(), id);
    const file = new Blob(['# 本次接入要求\n\n', prompt, '\n\n', body], {
      type: 'text/markdown;charset=utf-8',
    });
    const link = document.createElement('a');
    link.href = URL.createObjectURL(file);
    link.download = 'webchat-ai.md';
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(link.href), 30000);
  } catch {
    window.clearTimeout(timer);
    status.textContent = '下载失败，请重试或复制 AI 接入指令。';
  }
};

const sections = Array.from(document.querySelectorAll('article h2'));
const links = Array.from(document.querySelectorAll('nav a'));
function highlight() {
  const index = sections.reduce(
    (current, heading, i) => (heading.getBoundingClientRect().top < 158 ? i : current),
    0,
  );
  links.forEach((link, i) => {
    if (i === index) link.setAttribute('aria-current', 'location');
    else link.removeAttribute('aria-current');
  });
}
window.addEventListener('scroll', highlight, { passive: true });
highlight();
