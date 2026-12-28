import ts from 'typescript';
import { zipSync, strToU8 } from 'fflate';
import { readFileSync, mkdirSync, writeFileSync } from 'node:fs';
const read = (f) => readFileSync(new URL(f, import.meta.url), 'utf8');
mkdirSync('dist/sdk', { recursive: true });
for (const platform of ['wechat', 'alipay']) {
  const wx = platform === 'wechat',
    api = wx ? 'wx' : 'my',
    ext = wx ? 'wxml' : 'axml',
    style = wx ? 'wxss' : 'acss';
  const tap = wx ? 'bindtap' : 'onTap',
    prefix = wx ? 'wx' : 'a';
  const files = {
    'app.json': JSON.stringify({
      pages: ['pages/home', 'signal/chat', 'signal/h5'],
      window: wx ? { navigationBarTitleText: '在线客服' } : { defaultTitle: '在线客服' },
    }),
    'app.js': `const chat=require('./signal/index')
App({onShow(){chat.resume()},onHide(){chat.pause()}})`,
    'signal/config.js': `module.exports={siteId:'SITE_ID',appId:'APP_ID',baseUrl:'https://support.example.com'}`,
    'signal/index.js': `module.exports=require('./core')(${api},'${platform}',require('./config'))`,
    'signal/core.js': read('core.js'),
    'signal/transfer.js': ts.transpileModule(read('../src/chat/transfer.ts'), {
      compilerOptions: { target: ts.ScriptTarget.ES2017, module: ts.ModuleKind.CommonJS },
    }).outputText,
    'signal/chat.js': read('chat.js').replace("typeof wx === 'undefined' ? my : wx", api),
    'signal/chat.json': '{}',
    ['signal/chat.' + ext]: read('chat.tpl')
      .replaceAll(' IF=', ' ' + prefix + ':if=')
      .replaceAll(' FOR=', ' ' + prefix + ':for=')
      .replaceAll(' KEY=', ' ' + prefix + ':key=')
      .replaceAll(' TAP=', ' ' + tap + '=')
      .replaceAll(' INPUT=', wx ? ' bindinput=' : ' onInput=')
      .replaceAll(' CONFIRM=', wx ? ' bindconfirm=' : ' onConfirm='),
    ['signal/chat.' + style]: read('chat.css'),
    'signal/h5.js': "const c=require('./config');Page({data:{url:c.baseUrl+'/chat/'+c.siteId}})",
    ['signal/h5.' + ext]: '<web-view src="{{url}}"></web-view>',
    'signal/entry.js': `const sdk=require('./index')
Component({
 data:{unread:0},
 ${wx ? 'attached' : 'didMount'}(){this.unsubscribe=sdk.subscribe(r=>this.setData({unread:r.unread}));sdk.init().catch(()=>{})},
 ${wx ? 'detached' : 'didUnmount'}(){if(this.unsubscribe)this.unsubscribe()},
 methods:{open(){sdk.open()}}
})`,
    'signal/entry.json': '{"component":true}',
    ['signal/entry.' + ext]:
      `<view class="signal-button" ${tap}="open">客服<text ${prefix}:if="{{unread}}">{{unread}}</text></view>`,
    ['signal/entry.' + style]:
      '.signal-button{position:fixed;right:30rpx;bottom:140rpx;padding:24rpx;background:#126559;color:#fff;border-radius:60rpx;z-index:100}.signal-button text{padding:6rpx;background:#bd202c;color:white;border-radius:20rpx;font-size:24rpx}',
    'pages/home.json': '{"usingComponents":{"signal-chat":"/signal/entry"}}',
    'pages/home.js': `const sdk=require('../signal/index')
Page({native(){sdk.open()},web(){${api}.navigateTo({url:'/signal/h5'})}})`,
    ['pages/home.' + ext]:
      `<button ${tap}="native">原生客服</button><button ${tap}="web">网页客服</button><signal-chat/>`,
    'README.md': read('README.md'),
    'docs/webchat.md': read('../public/docs/webchat.md'),
    'docs/webchat-ai.md': read('../public/docs/webchat-ai.md'),
  };
  if (wx)
    files['project.config.json'] =
      '{"compileType":"miniprogram","appid":"touristappid","projectname":"SignalChat","setting":{"es6":true}}';
  else files['mini.project.json'] = '{"miniprogramRoot":"./"}';
  writeFileSync(
    'dist/sdk/' + platform + '.zip',
    zipSync(Object.fromEntries(Object.entries(files).map(([k, v]) => [k, strToU8(v)]))),
  );
}
