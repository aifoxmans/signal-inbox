// CommonJS module distributed inside each mini program, without browser dependencies.
module.exports = function createChat(api, platform, options) {
  const alipay = platform === 'alipay';
  const { siteId, appId, baseUrl } = options;
  const path = baseUrl.replace(/\/$/, '') + '/api/public/chat';
  const key = 'signal:' + siteId + ':' + appId;
  let token = '',
    socket = null,
    timer = null,
    connected = false,
    paused = false,
    version = 0,
    visible = false,
    opening;
  let state = { messages: [], unread: 0 },
    listeners = [],
    loading = false,
    dirty = false;
  const files = {};
  const auth = () => ({ Authorization: 'Bearer ' + token });
  const storage = () => (alipay ? api.getStorageSync({ key }).data : api.getStorageSync(key));
  const store = (data) => (alipay ? api.setStorageSync({ key, data }) : api.setStorageSync(key, data));
  function emit(data) {
    state = Object.assign({}, state, data);
    listeners.forEach((f) => f(state));
  }
  function request(endpoint, data) {
    const headers = Object.assign({ 'content-type': 'application/json' }, auth());
    return new Promise((resolve, reject) => {
      const opts = {
        url: path + endpoint,
        method: data ? 'POST' : 'GET',
        data,
        success: (r) => {
          const code = r.statusCode || r.status;
          if (code === 200) resolve(r.data);
          else
            reject(
              Object.assign(new Error((r.data && r.data.error && r.data.error.message) || 'HTTP ' + code), {
                status: code,
              }),
            );
        },
        fail: reject,
      };
      opts[alipay ? 'headers' : 'header'] = headers;
      api.request(opts);
    });
  }
  const { headers, uploadImage, downloadImage } = require('./transfer');
  const control = (current) => (endpoint, body) =>
    current === version ? request(endpoint, body) : Promise.reject(Error('Session changed'));
  const headerName = alipay ? 'headers' : 'header';
  function put(t, data) {
    return new Promise((resolve, reject) =>
      api.request({
        method: t.method,
        url: t.url,
        [headerName]: headers(t),
        data,
        dataType: 'text',
        responseType: 'text',
        success: (r) => {
          const code = r.statusCode || r.status;
          if (code >= 200 && code < 300) resolve();
          else reject(Error('Upload failed'));
        },
        fail: () => reject(Error('Upload failed')),
      }),
    );
  }
  async function photo(m) {
    if (!m.file) return m;
    const current = version;
    try {
      const src =
        files[m.file] ||
        (await downloadImage(
          control(current),
          m.file,
          (t) =>
            new Promise((resolve, reject) => {
              api.downloadFile({
                url: t ? t.url : path + '/files/' + m.file,
                [headerName]: t ? headers(t) : auth(),
                success: (r) => {
                  const code = r.statusCode || r.status;
                  const tmp = r.tempFilePath || r.apFilePath;
                  if (tmp && (!code || (code >= 200 && code < 300))) resolve(tmp);
                  else reject(Error('Download failed'));
                },
                fail: () => reject(Error('Download failed')),
              });
            }),
        ));
      if (current === version) files[m.file] = src;
      return Object.assign({}, m, { src });
    } catch {
      return m;
    }
  }
  async function sync(before) {
    if (!token || paused) return;
    if (loading) {
      dirty = true;
      return;
    }
    const current = version;
    loading = true;
    try {
      const rows = state.messages,
        last = rows[rows.length - 1];
      const data = await request(
        '/messages' + (before ? '?before=' + before : last ? '?after=' + last.id : ''),
      );
      const messages = await Promise.all(data.messages.map(photo));
      if (version !== current) return;
      emit(
        Object.assign({}, data, {
          messages: before ? messages.concat(rows) : rows.concat(messages),
          more: before || !last ? messages.length === 80 : state.more,
          error: '',
        }),
      );
      if (last && !before && messages.length === 80) dirty = true;
      if (!dirty && visible && data.unread)
        await request('/read', { conversation: data.conversation, seq: data.seq });
    } catch (e) {
      if (version === current) emit({ error: e.message || e.errorMessage || 'Network error' });
    } finally {
      loading = false;
      if (dirty) {
        dirty = false;
        sync();
      }
    }
  }
  function stop() {
    clearInterval(timer);
    timer = null;
    connected = false;
    const old = socket;
    socket = null;
    if (old) old.close({});
  }
  function connect() {
    if (!token || paused || socket) return;
    try {
      const ws = api.connectSocket({ url: baseUrl.replace(/^http/, 'ws') + '/ws/webchat', multiple: true });
      if (!ws || !ws.onOpen) return;
      socket = ws;
      ws.onOpen(() => {
        if (socket === ws) {
          connected = true;
          ws.send({ data: token });
        }
      });
      ws.onMessage(() => {
        if (socket === ws) sync();
      });
      const down = () => {
        if (socket === ws) {
          socket = null;
          connected = false;
        }
      };
      ws.onClose(down);
      ws.onError(down);
    } catch (_) {
      socket = null;
    }
  }
  function live() {
    if (!token || paused) return;
    sync();
    connect();
    if (!timer)
      timer = setInterval(() => {
        if (!connected) {
          sync();
          connect();
        }
      }, 5000);
  }
  async function start(identity, reset) {
    const current = ++version;
    stop();
    Object.keys(files).forEach((k) => delete files[k]);
    const previous = token || storage();
    token = '';
    state = { messages: [], unread: 0 };
    emit({ error: '', ready: false });
    if (reset || identity) {
      store('');
      if (previous) {
        token = previous;
        const revoke = request('/logout', {});
        token = '';
        await revoke.catch(() => {});
      }
    }
    const route = typeof getCurrentPages === 'function' ? getCurrentPages().slice(-1)[0] : null;
    const data = {
      platform,
      site: siteId,
      app_id: appId,
      identity,
      page: route && route.route,
      lang: api.getSystemInfoSync().language,
    };
    try {
      let r;
      try {
        r = await request('/session', Object.assign({ resume: reset || identity ? '' : previous }, data));
      } catch (e) {
        if (identity || e.status !== 401) throw e;
        r = await request('/session', data);
      }
      if (version !== current) return;
      store(r.token);
      token = r.token;
      emit({ site: r.site, ready: true });
      live();
    } catch (e) {
      if (version === current) emit({ error: e.message || e.errorMessage || 'Connection failed' });
      throw e;
    }
  }
  function init() {
    if (token) return Promise.resolve();
    if (!opening)
      opening = start().finally(() => {
        opening = null;
      });
    return opening;
  }
  async function send(message) {
    if (!token) throw new Error('Session unavailable');
    const current = version;
    message.client_id = message.client_id || Date.now() + '-' + Math.random().toString(36).slice(2);
    if (message.path && !message.file) {
      const bytes = await new Promise((resolve, reject) =>
        api.getFileSystemManager().readFile({
          filePath: message.path,
          success: (r) => resolve(r.data),
          fail: () => reject(Error('Image read failed')),
        }),
      );
      message.file = await uploadImage(control(current), put, message.client_id, bytes);
    }
    if (current !== version) return;
    await request('/messages', {
      client_id: message.client_id,
      text: message.text || '',
      human: !!message.human,
      contact: message.contact,
      file: message.file,
    });
    await sync();
  }
  return {
    init,
    send,
    identify: (identity) => start(identity),
    logout: () => start(null, true),
    open: () => api.navigateTo({ url: '/signal/chat' }),
    subscribe(f) {
      listeners.push(f);
      f(state);
      return () => {
        listeners = listeners.filter((x) => x !== f);
      };
    },
    show() {
      visible = true;
      live();
    },
    hide() {
      visible = false;
    },
    pause() {
      paused = true;
      stop();
    },
    resume() {
      paused = false;
      live();
    },
    earlier() {
      if (state.messages.length) return sync(state.messages[0].id);
    },
  };
};
