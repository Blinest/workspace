/* 配置桥：把「连接 / 密钥 / 路径」这类配置从 config.json 读进来。
 *
 * 为什么需要它：
 *   以前这些字段存在 localStorage 里（由 kv-bridge 从 SQLite 异步填充）。
 *   主窗口有两个独立的 script 块都读写同一个 key，各自把「自己关心的字段」
 *   整份写回去 —— 后写的会抹掉先写的，退出后 API 地址/令牌就没了。
 *
 *   现在统一由 Rust 侧读写 config.json：
 *     · 启动时同步读，一次拿到全部字段
 *     · 保存走 config_set，Rust 按字段 merge，谁都不会覆盖谁
 *
 * 对外接口（挂在 window.__CFG 上）：
 *   get()        拿当前配置（字段名与旧代码一致：base/token/wsBase/…）
 *   set(patch)   保存（用旧字段名传入，内部转成 Rust 的字段名）
 *   ready(cb)    数据就绪回调（已经就绪会立刻调用）
 */
(function(){
  'use strict';

  var cfgCache = {};
  var readyCbs = [];
  var isReady = false;

  /* Rust 字段名 → 页面里一直沿用的旧名字 */
  function toLegacy(c){
    return {
      base: c.siyuan_base || "",
      token: c.siyuan_token || "",
      wsBase: c.cloud_base || "",
      wsToken: c.cloud_token || "",
      aiBase: c.ai_base || "",
      aiKey: c.ai_key || "",
      aiModel: c.ai_model || "",
      pushNb: c.push_nb || "",
      pushRoot: c.push_root || "",
      cloudNb: c.cloud_nb || "",
      cloudRoot: c.cloud_root || "",
      weeklyRoot: c.weekly_root || ""
    };
  }
  /* 旧名字 → Rust 字段名（只有这些能落盘） */
  var BACK = {
    base: 'siyuan_base', token: 'siyuan_token',
    wsBase: 'cloud_base', wsToken: 'cloud_token',
    aiBase: 'ai_base', aiKey: 'ai_key', aiModel: 'ai_model',
    pushNb: 'push_nb', pushRoot: 'push_root',
    cloudNb: 'cloud_nb', cloudRoot: 'cloud_root',
    weeklyRoot: 'weekly_root'
  };

  function invoke(){
    return (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) || null;
  }
  function fireReady(){
    isReady = true;
    var list = readyCbs.splice(0);
    list.forEach(function(cb){ try { cb(cfgCache); } catch(e){} });
    try { window.dispatchEvent(new CustomEvent('cfg-ready', { detail: cfgCache })); } catch(e){}
  }

  var api = {
    get: function(){ return cfgCache; },
    ready: function(cb){
      if (typeof cb !== 'function') return;
      if (isReady) { try { cb(cfgCache); } catch(e){} return; }
      readyCbs.push(cb);
    },
    set: function(patch){
      var out = {};
      for (var k in patch) {
        if (!Object.prototype.hasOwnProperty.call(patch, k)) continue;
        if (BACK[k]) out[BACK[k]] = patch[k];
      }
      /* 本地先更新，界面立刻有反馈 */
      for (var k2 in patch) {
        if (Object.prototype.hasOwnProperty.call(patch, k2)) cfgCache[k2] = patch[k2];
      }
      var inv = invoke();
      if (!inv) return Promise.resolve(cfgCache);
      return inv('config_set', { patch: out }).then(function(fresh){
        if (fresh) cfgCache = toLegacy(fresh);
        return cfgCache;
      }).catch(function(e){
        try { console.warn('[config] 保存失败', e); } catch(_){}
        return cfgCache;
      });
    }
  };
  window.__CFG = api;

  var inv0 = invoke();
  if (!inv0) { fireReady(); return; }

  inv0('config_get').then(function(c){
    cfgCache = toLegacy(c || {});
    /* 迁移：老版本把这些字段混在 dsh.worktable.learninggraph.v1 里，
       config.json 还是空的话把老值搬过来，用户不用重新填一遍。 */
    try {
      var old = JSON.parse(localStorage.getItem('dsh.worktable.learninggraph.v1') || '{}');
      var patch = {};
      if (!cfgCache.token && old.token) patch.token = old.token;
      if (!cfgCache.base && old.base) patch.base = old.base;
      if (!cfgCache.wsToken && old.wsToken) patch.wsToken = old.wsToken;
      if (!cfgCache.wsBase && old.wsBase) patch.wsBase = old.wsBase;
      if (!cfgCache.aiKey && old.aiKey) patch.aiKey = old.aiKey;
      if (!cfgCache.aiBase && old.aiBase) patch.aiBase = old.aiBase;
      if (!cfgCache.aiModel && old.aiModel) patch.aiModel = old.aiModel;
      if (Object.keys(patch).length) api.set(patch);
    } catch(eMig){}
    fireReady();
  }).catch(function(e){
    try { console.warn('[config] 读取失败', e); } catch(_){}
    fireReady();
  });
})();
