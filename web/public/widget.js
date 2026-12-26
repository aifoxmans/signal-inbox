/* Signal Inbox · single self-contained website loader */
(() => {
  const tag = document.currentScript,
    site = tag.dataset.siteId;
  if (!site || window.SignalChat) return;
  const origin = new URL(tag.src).origin;
  const frame = document.createElement('iframe'),
    button = document.createElement('button');
  frame.title = 'Online support';
  frame.allow = 'clipboard-write';
  frame.src = origin + '/chat/' + encodeURIComponent(site) + '?embed=' + encodeURIComponent(location.origin);
  frame.style.cssText =
    'position:fixed;z-index:2147483646;border:0;background:white;box-shadow:0 12px 60px #132e4540;border-radius:20px';
  button.type = 'button';
  button.style.cssText =
    'position:fixed;bottom:20px;right:20px;z-index:2147483645;width:58px;height:58px;cursor:pointer;background:#126559;color:white;border-radius:50%;border:0;box-shadow:0 4px 20px #122b3d38';
  button.setAttribute('aria-label', 'Online support');
  button.innerHTML =
    '<svg viewBox="0 0 32 32" width="30" height="30" fill="none" stroke="currentColor" stroke-width="2.3"><path d="M6 22a12 12 0 1 1 6 5L4 29z" /><path d="M10 14h12m-12 5h8"/></svg><b style="position:absolute;right:-3px;top:-6px;background:#c52a37;border-radius:15px;padding:3px 6px;font: bold 13px sans-serif" hidden></b>';
  const badge = button.lastChild;
  const listeners = new Set();
  let visible = false,
    ready = false,
    pending = [];
  const send = (type, data) => {
    if (ready) frame.contentWindow.postMessage({ type, data }, origin);
    else pending.push([type, data]);
  };
  function size() {
    const small = window.innerWidth <= 600;
    Object.assign(frame.style, {
      width: small ? '100%' : '390px',
      height: small ? (window.visualViewport?.height || window.innerHeight) + 'px' : 'min(690px, 90dvh)',
      top: small ? (window.visualViewport?.offsetTop || 0) + 'px' : 'auto',
      bottom: small ? '0' : '20px',
      right: small ? '0' : '20px',
      borderRadius: small ? '0' : '20px',
      display: visible ? 'block' : 'none',
    });
    button.style.display = visible || tag.dataset.button === 'hidden' ? 'none' : 'block';
  }
  function toggle(on) {
    visible = on;
    size();
    send('visible', on);
    if (on) frame.focus();
  }
  window.SignalChat = {
    open: () => toggle(true),
    close: () => toggle(false),
    identify: (data) => send('identify', data),
    logout: () => send('logout'),
    on: (ev, f) => {
      if (ev === 'unread') listeners.add(f);
      return () => listeners.delete(f);
    },
  };
  button.onclick = () => toggle(true);
  window.addEventListener('resize', size);
  window.visualViewport?.addEventListener('resize', size);
  window.visualViewport?.addEventListener('scroll', size);
  window.addEventListener('message', (e) => {
    if (e.origin !== origin || e.source !== frame.contentWindow) return;
    const { type, data } = e.data || {};
    if (type === 'ready') {
      ready = true;
      send('init', { page: location.origin + location.pathname, visible });
      const queued = pending;
      pending = [];
      queued.forEach((args) => send(...args));
    } else if (type === 'close') toggle(false);
    else if (type === 'color') button.style.backgroundColor = data;
    else if (type === 'unread') {
      badge.textContent = String(data);
      badge.hidden = !data;
      listeners.forEach((f) => f(data));
    }
  });
  function mount() {
    size();
    document.body.append(button, frame);
  }
  if (document.body) mount();
  else document.addEventListener('DOMContentLoaded', mount, { once: true });
  window.dispatchEvent(new Event('signalchat:ready'));
})();
