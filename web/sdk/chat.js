const chat = require('./index');
const api = typeof wx === 'undefined' ? my : wx;
const labels = {
  en: [
    'Support',
    'How can we help?',
    'Message',
    'Send',
    'Agent',
    'Photo',
    'Contact (optional)',
    'Earlier',
    'Offline · Leave a message',
    'Waiting for an agent',
    'Closed · Send to restart',
    'AI assistant',
    'Retry',
    'Read',
  ],
  zh: [
    '在线客服',
    '你好，有什么可以帮你？',
    '输入消息',
    '发送',
    '转人工',
    '图片',
    '联系方式（选填）',
    '更早的消息',
    '离线，请留言',
    '等待人工客服',
    '已结束，发送消息重新咨询',
    'AI 助手',
    '重试',
    '已读',
  ],
  tw: [
    '線上客服',
    '你好，有什麼可以幫你？',
    '輸入訊息',
    '傳送',
    '轉人工',
    '圖片',
    '聯絡方式（選填）',
    '更早的訊息',
    '離線，請留言',
    '等待客服',
    '已結束，傳送訊息重新諮詢',
    'AI 助理',
    '重試',
    '已讀',
  ],
};
Page({
  data: { l: labels.zh, messages: [], text: '', contact: '', busy: false },
  onLoad() {
    this.off = chat.subscribe((data) => {
      const site = data.site || {},
        lang = site.lang === 'auto' ? api.getSystemInfoSync().language : site.lang;
      const l =
        labels[lang] || (/zh/i.test(lang) ? (/tw|hk|hant/i.test(lang) ? labels.tw : labels.zh) : labels.en);
      const rows = data.messages,
        last = rows[rows.length - 1];
      const notice =
        { offline: site.offline || l[8], waiting: l[9], closed: l[10], ai: l[11] }[data.status] || '';
      if (!data.ready) {
        this.failed = null;
        this.setData({ text: '', contact: '', failed: false });
      }
      this.setData(
        Object.assign({ status: '', error: '', more: false, site: {}, read: 0 }, data, {
          l,
          notice,
          end: last ? 'm' + last.id : '',
        }),
      );
    });
    chat.init().catch(() => {});
  },
  onShow() {
    chat.show();
  },
  onHide() {
    chat.hide();
  },
  onUnload() {
    chat.hide();
    this.off();
  },
  text(e) {
    this.setData({ text: e.detail.value });
  },
  contact(e) {
    this.setData({ contact: e.detail.value });
  },
  async submit(data) {
    if (this.data.busy) return;
    this.setData({ busy: true });
    try {
      await chat.send(Object.assign(data, { contact: this.data.contact }));
      this.failed = null;
      this.setData({ text: '', contact: '', failed: false });
    } catch (e) {
      this.failed = data;
      this.setData({ failed: true, error: e.message || e.errMsg || 'Network error' });
    } finally {
      this.setData({ busy: false });
    }
  },
  send() {
    if (this.data.text.trim()) this.submit({ text: this.data.text });
  },
  human() {
    this.submit({ text: this.data.l[4], human: true });
  },
  photo() {
    api.chooseImage({
      count: 1,
      success: (r) => this.submit({ path: (r.tempFilePaths || r.apFilePaths)[0] }),
    });
  },
  retry() {
    if (this.failed) this.submit(this.failed);
    else chat.init().catch(() => {});
  },
  earlier() {
    chat.earlier();
  },
});
