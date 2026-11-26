/* ==========================================================================
 * 发票管家 · 独立模块
 *
 * 只依赖两样外部东西：
 *   INV_CFG   { base, token }   思源地址与令牌（由 init() 注入）
 *   window.__TAURI_INTERNALS__  Tauri 命令通道（可选）
 *
 * 数据存在思源笔记本「/生活工具/发票管家」的数据库里；
 * 本模块只负责界面与读写，不碰本地数据库。
 *
 * 用法：
 *   InvoiceModule.init({ base: 'http://127.0.0.1:6806', token: '...' })
 *                .mount(document.getElementById('app'));
 * ========================================================================== */

(function (root) {
  'use strict';

  /* 调用方注入的思源配置 */
  var INV_CFG = { base: '', token: '' };

  /* 面板结构（mount 时注入容器） */
  var INVOICE_PANEL_HTML = "<div class=\"lg-pane\" id=\"pane-invoice\">\n      <div class=\"lg-toolbar\">\n        <span class=\"lg-status\" id=\"invStatus\"></span>\n        <span class=\"lg-spacer\"></span>\n        <button id=\"invRefresh\" class=\"lg-neu\">↻ 刷新</button>\n        <label class=\"inv-upload\">\n          <input type=\"file\" id=\"invFiles\" accept=\".pdf,image/*\" multiple hidden>\n          <span>＋ 导入发票</span>\n        </label>\n      </div>\n      <div class=\"lg-scroll\" style=\"flex:1 1 0;min-height:0\">\n        <div id=\"invDrop\" class=\"inv-drop\">把发票 PDF 拖到这里，或点「导入发票」</div>\n        <div id=\"invImportBox\"></div>\n        <div id=\"invStats\" class=\"inv-stats\"></div>\n        <div id=\"invList\"></div>\n      </div>\n    </div>";

  /* Tauri 命令通道（浏览器里退化为 reject） */
  function invoke(cmd, args) {
    var iv = root.__TAURI_INTERNALS__ && root.__TAURI_INTERNALS__.invoke;
    if (!iv) return Promise.reject(new Error('不在 Tauri 环境中'));
    return iv(cmd, args || {});
  }

/* ===== 发票管家（第一阶段：本地管理，数据来自思源「发票管家」数据库） ===== */
var INV_ROOT = "/生活工具/发票管家";
var invData = { months: [], total: 0, count: 0, byCat: {}, loaded: false };

function invSetStatus(msg, color){
  var el = document.getElementById("invStatus");
  if (!el) return;
  el.textContent = msg || "";
  el.style.color = color || "#7b756a";
}

function invApi(path, body){
  var S = INV_CFG;
  var base = String(INV_CFG.base || "").replace(/\/+$/, "");
  return fetch(base + path, {
    method: "POST",
    headers: { "Content-Type": "application/json", "Authorization": "Token " + INV_CFG.token },
    body: JSON.stringify(body || {})
  }).then(function(r){ return r.json(); }).then(function(j){
    if (j && j.code !== 0) throw new Error(j.msg || ("code " + j.code));
    return j.data;
  });
}

/* 从 av 结构组装行（数据库实际数据在各列 values 里） */
function invRows(av){
  var map = {}, seen = {}, order = [];
  (av.keyValues || []).forEach(function(col){
    var kid = col.key && col.key.id;
    if (!kid) return;
    (col.values || []).forEach(function(c){
      var rid = c.blockID || c.id;
      if (!rid) return;
      if (!map[rid]) map[rid] = {};
      if (!map[rid][kid]) map[rid][kid] = c;
    });
  });
  var first = (av.keyValues || []).filter(function(c){ return c.key && (c.values || []).length; })[0];
  if (first) (first.values || []).forEach(function(c){
    var rid = c.blockID || c.id;
    if (rid && !seen[rid]) { seen[rid] = 1; order.push(rid); }
  });
  Object.keys(map).forEach(function(rid){ if (!seen[rid]) { seen[rid] = 1; order.push(rid); } });
  return order.map(function(rid){ return { id: rid, cells: map[rid] || {} }; });
}

function invCell(type, cell){
  if (!cell) return { text: "", num: null };
  var t = cell.type || type || "";
  if (t === "block") {
    var b2 = cell.block || {};
    return { text: b2.content || "", num: null, blockId: b2.id || null };
  }
  if (t === "text") return { text: (cell.text && cell.text.content) || "", num: null };
  if (t === "number") {
    var v = cell.number && cell.number.content;
    return { text: v == null ? "" : String(v), num: (v == null || isNaN(Number(v))) ? null : Number(v) };
  }
  if (t === "mSelect" || t === "select") {
    return { text: (cell.mSelect || []).map(function(x){ return x.content; }).join("、"), num: null };
  }
  if (t === "checkbox") return { text: (cell.checkbox && cell.checkbox.checked) ? "✓" : "", num: null };
  if (t === "mAsset" || t === "asset") {
    var a = (cell.mAsset && cell.mAsset[0]) || cell.asset || {};
    return { text: a.content || a.name || "", num: null, asset: a.content || a.name || "" };
  }
  if (t === "date") {
    var dv = cell.date && cell.date.content;
    if (!dv) return { text: "", num: null };
    var d = new Date(Number(dv));
    return { text: d.getFullYear() + "-" + ("0"+(d.getMonth()+1)).slice(-2) + "-" + ("0"+d.getDate()).slice(-2), num: null };
  }
  return { text: "", num: null };
}

/* 目标：发票总表（单库，字段 日期/金额/类别/销售方/发票号/项目） */
var INV_MASTER_PATH = "/生活工具/发票管家/发票总表";

/* 读全部发票数据 */
function invLoad(force){
  if (invData.loaded && !force) return Promise.resolve(invData);
  invSetStatus("正在读取发票总表…");
  return invApi("/api/query/sql", { stmt: "SELECT id FROM blocks WHERE type='d' AND hpath='" + INV_MASTER_PATH + "' LIMIT 1" })
    .then(function(rows){
      var docId = rows && rows[0] && rows[0].id;
      if (!docId) throw new Error("找不到「发票总表」，请确认 " + INV_MASTER_PATH + " 存在");
      return invApi("/api/block/getBlockKramdown", { id: docId }).then(function(k){
        var m = /data-av-id="([^"]+)"/.exec((k && k.kramdown) || "");
        if (!m) throw new Error("发票总表里没有数据库块");
        var avId = m[1];
        return invApi("/api/av/getAttributeView", { id: avId }).then(function(x){
          var av = x && x.av;
          if (!av) throw new Error("读取数据库失败");
          var cols = (av.keyValues || []).map(function(c){ return c.key; }).filter(Boolean);
          var rows2 = invRows(av);
          var items = rows2.map(function(r){
            var o = { id: r.id, cells: {} };
            cols.forEach(function(c){ o.cells[c.name] = invCell(c.type, r.cells[c.id]); });
            return o;
          });
          /* 按月份聚合，方便沿用原界面 */
          var byMonth = {}, months = [];
          items.forEach(function(it){
            var d = (it.cells["日期"] && it.cells["日期"].text) || "";
            var mm = /^(\d{4})-(\d{2})/.exec(d);
            var key = mm ? (Number(mm[2]) + "月") : "未分类";
            if (!byMonth[key]) {
              byMonth[key] = { name: key, hpath: INV_MASTER_PATH, docId: docId, avId: avId, cols: cols, items: [] };
              months.push(byMonth[key]);
            }
            byMonth[key].items.push(it);
          });
          months.sort(function(a, b){
            function key(x){
              if (x.name === "未分类") return 999;
              var n = parseInt(x.name);
              return isNaN(n) ? 998 : n;
            }
            return key(a) - key(b);
          });
          var total = 0, count = 0, byCat = {};
          items.forEach(function(it){
            var amt = it.cells["金额"] ? it.cells["金额"].num : null;
            count++;
            if (amt != null) total += amt;
            var cat = (it.cells["类别"] && it.cells["类别"].text) || "未分类";
            byCat[cat] = byCat[cat] || { n: 0, sum: 0 };
            byCat[cat].n++;
            if (amt != null) byCat[cat].sum += amt;
          });
          months.forEach(function(mo){
            mo.sum = 0;
            mo.items.forEach(function(it){
              var a = it.cells["金额"] ? it.cells["金额"].num : null;
              if (a != null) mo.sum += a;
            });
          });
          invData = { months: months, total: total, count: count, byCat: byCat, loaded: true,
                      docId: docId, avId: avId, cols: cols };
          invRender();
          invSetStatus("✓ " + count + " 张发票 · 合计 " + total.toFixed(2) + " 元", "#3E6B4F");
          return invData;
        });
      });
    })
    .catch(function(e){
      invSetStatus("读取失败：" + ((e && e.message) || e), "#c0392b");
      throw e;
    });
}

function invRender(){
  var box = document.getElementById("invList");
  var st = document.getElementById("invStats");
  if (!box || !st) return;
  var d = invData;
  if (!d.months.length) {
    st.innerHTML = "";
    box.innerHTML = '<div class="inv-empty">还没有发票数据。可以把 PDF 拖进上面的虚线框，或在思源里维护「' + INV_ROOT + '」下的数据库。</div>';
    return;
  }
  var cats = Object.keys(d.byCat).sort(function(a, b2){ return d.byCat[b2].sum - d.byCat[a].sum; });
  st.innerHTML = '<div class="inv-kpis">'
    + '<div><b>' + d.total.toFixed(2) + '</b><span>合计金额（元）</span></div>'
    + '<div><b>' + d.count + '</b><span>发票张数</span></div>'
    + '<div><b>' + d.months.length + '</b><span>覆盖月份</span></div>'
    + '</div>'
    + '<div class="inv-cats">' + cats.map(function(c){
        return '<span class="inv-cat">' + escH(c) + '<i>' + d.byCat[c].n + ' 张 · ' + d.byCat[c].sum.toFixed(2) + ' 元</i></span>';
      }).join("") + '</div>';

  var h = "";
  d.months.slice().sort(function(a, b2){
    function key(x){
      if (x.name === "未分类") return 999;
      var n = parseInt(x.name);
      return isNaN(n) ? 998 : n;
    }
    return key(a) - key(b2);
  }).forEach(function(mo){
    h += '<div class="inv-month" data-month="' + escH(mo.name) + '">'
       + '<div class="inv-mHead"><span class="inv-mName">' + escH(mo.name) + '</span>'
       + '<span class="inv-mSum">' + mo.items.length + ' 张 · ' + mo.sum.toFixed(2) + ' 元</span>'
       + '<a class="inv-open" href="#" data-siyuan="' + escH(invData.docId || "") + '">↗ 思源</a></div>'
       + '<div class="inv-rows">';
    mo.items.forEach(function(it){
      var link = (it.cells["主键"] && it.cells["主键"].text) || "(未命名)";
      var amt = it.cells["金额"] ? it.cells["金额"].num : null;
      var cat = (it.cells["类别"] && it.cells["类别"].text) || "";
      var day = (it.cells["日期"] && it.cells["日期"].text) || "";
      var seller = (it.cells["销售方"] && it.cells["销售方"].text) || "";
      var item = (it.cells["项目"] && it.cells["项目"].text) || "";
      var bid = (it.cells["主键"] && it.cells["主键"].blockId) || it.id;
      h += '<div class="inv-row">'
         + '<span class="inv-day">' + escH(day.slice(5)) + '</span>'
         + '<a class="inv-name" href="#" data-siyuan="' + escH(bid) + '" title="' + escH(link) + '">'
         + escH(seller || link) + '</a>'
         + '<span class="inv-item" title="' + escH(item) + '">' + escH(item) + '</span>'
         + (cat ? '<span class="inv-tag">' + escH(cat) + '</span>' : '')
         + '<span class="inv-amt">' + (amt != null ? amt.toFixed(2) : "—") + '</span>'
         + '<a class="inv-pdf" href="#" data-pdf="' + escH(link) + '" data-pdfblock="' + escH(bid) + '" title="打开 PDF">PDF</a>'
         + '</div>';
    });
    h += '</div></div>';
  });
  box.innerHTML = h;
}

var invInited = false;
function invInit(){
  if (!invInited) {
    invInited = true;
    /* 清掉可能残留的拖拽高亮 */
    try {
      var p0 = document.getElementById("pane-invoice");
      var d0 = document.getElementById("invDrop");
      if (p0) p0.classList.remove("inv-dragOn");
      if (d0) {
        d0.classList.remove("inv-dragOn");
        d0.textContent = "把发票 PDF 拖到这里，或点「导入发票」";
      }
    } catch(e0){}
    var files = document.getElementById("invFiles");
    if (files) files.addEventListener("change", function(){ invImport(this.files); this.value = ""; });
    var btn = document.getElementById("invRefresh");
    if (btn) btn.addEventListener("click", invRefresh);
    /* 拖放：监听整个发票面板，而不只是虚线框 */
    var pane = document.getElementById("pane-invoice");
    var drop = document.getElementById("invDrop");

    function hasFiles(e){
      if (!e.dataTransfer) return false;
      var t = e.dataTransfer.types;
      if (!t) return false;
      for (var i = 0; i < t.length; i++) {
        if (t[i] === "Files") return true;
      }
      return false;
    }
    function pickFiles(dt){
      var out = [];
      if (!dt) return out;
      if (dt.files && dt.files.length) {
        for (var i = 0; i < dt.files.length; i++) out.push(dt.files[i]);
        return out;
      }
      if (dt.items) {
        for (var j = 0; j < dt.items.length; j++) {
          var it = dt.items[j];
          if (it.kind === "file") {
            var f = it.getAsFile();
            if (f) out.push(f);
          }
        }
      }
      return out;
    }

    var ORIG_TEXT = "把发票 PDF 拖到这里，或点「导入发票」";
    var dragDepth = 0;

    function setDragUI(on){
      if (!pane) return;
      if (on) {
        pane.classList.add("inv-dragOn");
        if (drop) {
          drop.classList.add("inv-dragOn");
          drop.textContent = "松开即可导入发票";
        }
      } else {
        pane.classList.remove("inv-dragOn");
        if (drop) {
          drop.classList.remove("inv-dragOn");
          drop.textContent = ORIG_TEXT;
        }
      }
    }

    /* 全局：阻止浏览器默认打开文件；并检测指针离开面板时复位高亮 */
    document.addEventListener("dragover", function(e){
      if (!hasFiles(e)) return;
      e.preventDefault();
      if (pane && pane.classList.contains("inv-dragOn")) {
        var r = pane.getBoundingClientRect();
        var outside = !e.clientX || !e.clientY ||
                      e.clientX <= r.left || e.clientX >= r.right ||
                      e.clientY <= r.top  || e.clientY >= r.bottom;
        if (outside) { dragDepth = 0; setDragUI(false); }
      }
    }, false);
    document.addEventListener("drop", function(e){
      if (hasFiles(e)) e.preventDefault();
    }, false);

    if (pane) {
      pane.addEventListener("dragenter", function(e){
        if (!hasFiles(e)) return;
        e.preventDefault();
        dragDepth++;
        setDragUI(true);
      });
      pane.addEventListener("dragover", function(e){
        if (!hasFiles(e)) return;
        e.preventDefault();
        if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
        /* 某些 webview 不触发 dragenter，这里兜底保证高亮 */
        if (!pane.classList.contains("inv-dragOn")) setDragUI(true);
      });
      pane.addEventListener("dragleave", function(e){
        if (!hasFiles(e)) return;
        dragDepth--;
        /* 用坐标判断是否真的离开了面板，避免子元素抖动 */
        var r = pane.getBoundingClientRect();
        var outside = (e.clientX <= r.left || e.clientX >= r.right ||
                       e.clientY <= r.top  || e.clientY >= r.bottom);
        if (dragDepth <= 0 || outside) {
          dragDepth = 0;
          setDragUI(false);
        }
      });
      pane.addEventListener("drop", function(e){
        if (!hasFiles(e)) return;
        e.preventDefault();
        e.stopPropagation();
        dragDepth = 0;
        setDragUI(false);
        var fs = pickFiles(e.dataTransfer);
        if (fs.length) invImport(fs);
        else invSetStatus("没有识别到文件，请拖入 PDF", "#d9a015");
      });
    }

    /* ---- Tauri 原生拖放（WebView2 会接管系统文件拖放）----
       方案：Rust 侧把拖入路径存起来，前端定时取（避免依赖 event 插件权限） */
    (function(){
      var internals = window.__TAURI_INTERNALS__;
      if (!internals || !internals.invoke) return;

      window.__invNativeDropped = function(paths){
        if (!paths || !paths.length) return;
        setDragUI(false);
        var pdfs = paths.filter(function(p){ return /\.pdf$/i.test(p); });
        if (!pdfs.length) { invSetStatus("只支持 PDF 文件", "#d9a015"); return; }
        invSetStatus("正在读取 " + pdfs.length + " 个文件…", "#1B365D");
        Promise.all(pdfs.map(function(fp){
          return internals.invoke("read_file_base64", { path: fp }).then(function(b64){
            var bin = atob(b64);
            var u8 = new Uint8Array(bin.length);
            for (var i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
            var name = fp.split(/[\\/]/).pop();
            return new File([u8], name, { type: "application/pdf" });
          }).catch(function(){ return null; });
        })).then(function(list){
          var fs = list.filter(Boolean);
          if (!fs.length) { invSetStatus("读取文件失败", "#c0392b"); return; }
          invImport(fs);
        });
      };

      /* 轮询：Rust 收到 drop 后写入队列，这里取走（200ms 一次，足够灵敏） */
      var pollBusy = false;
      setInterval(function(){
        if (pollBusy) return;
        var pane2 = document.getElementById("pane-invoice");
        if (!pane2 || !pane2.classList.contains("lg-on")) return;
        pollBusy = true;
        internals.invoke("take_dropped_files").then(function(paths){
          pollBusy = false;
          if (paths && paths.length) window.__invNativeDropped(paths);
        }).catch(function(){ pollBusy = false; });
      }, 200);

      /* 轮询拖入状态：Rust 侧 DragDropEvent::Enter 置为 true，Leave/Drop 置为 false */
      var wasDragging = false;
      setInterval(function(){
        var pane3 = document.getElementById("pane-invoice");
        if (!pane3 || !pane3.classList.contains("lg-on")) return;
        internals.invoke("drag_state").then(function(on){
          if (on === wasDragging) return;
          wasDragging = on;
          setDragUI(!!on);
        }).catch(function(){});
      }, 120);
    })();

    /* 页面上任何地方 drop/dragend 都复位，防止状态卡住 */
    document.addEventListener("drop", function(){ dragDepth = 0; setDragUI(false); }, true);
    document.addEventListener("dragend", function(){ dragDepth = 0; setDragUI(false); }, true);

    if (drop) {
      drop.addEventListener("click", function(){ if (files) files.click(); });
    }
    /* 支持粘贴（Ctrl+V 截图或文件） */
    document.addEventListener("paste", function(e){
      if (!pane || !pane.classList.contains("lg-on")) return;
      var fs = pickFiles(e.clipboardData);
      if (fs.length) { e.preventDefault(); invImport(fs); }
    });
  }

  if (!INV_CFG.base || !INV_CFG.token) { invSetStatus("还没连上思源，请先到「设置」填 API 令牌"); return Promise.resolve(); }
  return invLoad(false);
}
function invRefresh(){
  invData.loaded = false;
  return invLoad(true).catch(function(){});
}

/* 导入发票：上传到思源 assets（存档）+ 交给解析服务（取字段）→ 写入数据库 */
/* 发票 PDF 解析服务地址。
   本机默认 127.0.0.1:3923；部署到服务器后填反向代理的地址即可。 */

var INV_PARSER_DEFAULT = "http://127.0.0.1:3923";

function invParserCfg(){
  var cfg = { base: INV_PARSER_DEFAULT, token: "" };
  try {
    var o = JSON.parse(localStorage.getItem("dsh.worktable.invoice.v1") || "{}");
    var b = String(o.base || "").trim().replace(/\/+$/, "");
    if (b) cfg.base = b;
    cfg.token = String(o.parserToken || "").trim();
  } catch (e) {}
  return cfg;
}
function invParserBase(){ return invParserCfg().base; }

/* 调解析服务时带上令牌（服务端没配 INVOICE_TOKEN 时，多带不影响） */
function invParserHeaders(){
  var t = invParserCfg().token;
  return t ? { "X-Token": t } : {};
}
var INV_PARSER = INV_PARSER_DEFAULT;

/* 导入发票：上传到思源 assets → 交给解析服务 → 展示结果 */
function invImport(files){
  if (!files || !files.length) return;
  var S = INV_CFG;
  var base = String(INV_CFG.base || "").replace(/\/+$/, "");
  var token = String(INV_CFG.token || "");
  var all = Array.prototype.slice.call(files);
  invSetStatus("正在上传 0/" + all.length + " 个文件…");
  var uploaded = 0;
  /* 每次并发 3 个，避免一次性打满 */
  function uploadOne(f){
    var fd = new FormData();
    fd.append("assetsDirPath", "/assets/发票/");
    fd.append("file[]", f, f.name);
    return fetch(base + "/api/asset/upload", {
      method: "POST",
      headers: { "Authorization": "Token " + token },
      body: fd
    }).then(function(r){ return r.json(); }).then(function(j){
      if (j.code !== 0) throw new Error(j.msg || "上传失败");
      var p = "";
      if (j.data && j.data.succMap) {
        var keys = Object.keys(j.data.succMap);
        if (keys.length) p = j.data.succMap[keys[0]];
      }
      uploaded++;
      invSetStatus("正在上传 " + uploaded + "/" + all.length + " 个文件…");
      return { name: f.name, path: p, file: f };
    }).catch(function(e){
      uploaded++;
      invSetStatus("正在上传 " + uploaded + "/" + all.length + " 个文件…");
      return { name: f.name, path: "", error: String(e && e.message || e) };
    });
  }
  function runPool(list, limit){
    var out = new Array(list.length);
    var idx = 0;
    function next(){
      if (idx >= list.length) return Promise.resolve();
      var i = idx++;
      return uploadOne(list[i]).then(function(r){ out[i] = r; return next(); });
    }
    var workers = [];
    for (var w = 0; w < Math.min(limit, list.length); w++) workers.push(next());
    return Promise.all(workers).then(function(){ return out; });
  }
  var tasks = runPool(all, 3);
  tasks.then(function(ok){
    var done = ok.filter(function(x){ return x && x.path; });
    if (!done.length) {
      var errs = ok.filter(function(x){ return x && x.error; }).map(function(x){ return x.error; });
      throw new Error("没有文件上传成功" + (errs.length ? "：" + errs[0] : ""));
    }
    invSetStatus("已上传 " + done.length + " 个，正在解析…", "#1B365D");
    /* 解析：把**文件内容**发给解析服务（/upload）。
       ⚠ 不再发服务器本地路径（/parse + 拼绝对路径）——
       那样只有「解析服务和浏览器在同一台机器」才行，
       解析服务放到服务器上就完全用不了。
       现在本地和服务器走同一条路：传内容、拿字段。 */
    var results = [];
    function parseOne(item){
      var fd = new FormData();
      fd.append("file", item.file, item.name);
      var url = invParserBase() + "/upload";
      return fetch(url, {
        method: "POST",
        headers: invParserHeaders(),
        body: fd
      }).then(function(r){
        if (r.status === 401) throw new Error("解析服务要求令牌（401）");
        if (!r.ok) throw new Error("解析服务返回 HTTP " + r.status);
        return r.json();
      }).then(function(j){
        /* 发相对路径不跨域时，服务端拿不到原文件名，这里补回来 */
        if (j && j.ok && !j.file) j.file = item.name;
        if (j && j.ok) j.assetPath = item.path;
        results.push(j);
      }).catch(function(e){
        results.push({ ok: false, file: item.name, error: String(e && e.message || e) });
      });
    }
    var pi = 0;
    function nextParse(){
      if (pi >= done.length) return Promise.resolve();
      var it = done[pi++];
      return parseOne(it).then(nextParse);
    }
    return nextParse().then(function(){
      return { ok: true, items: results };
    });
  }).then(function(res){
    var items = (res && res.items) || [];
    var good = items.filter(function(x){ return x.ok; });
    var bad = items.filter(function(x){ return !x.ok; });
    invImportResult = { ok: good, bad: bad };
    invShowImportResult();
    invSetStatus("解析完成：成功 " + good.length + " 张" + (bad.length ? "，失败 " + bad.length + " 个" : ""),
                 bad.length ? "#d9a015" : "#3E6B4F");
  }).catch(function(e){
    /* 网络层失败（fetch 直接抛 TypeError）通常是解析服务没起来。
       这里把原因说清楚：PDF 已经上传到思源了，只是解析这一步没完成。 */
    var msg = (e && e.message) || String(e);
    var isNet = /Failed to fetch|NetworkError|Load failed/i.test(msg);
    if (isNet) {
      invSetStatus("解析服务未连接（" + invParserBase() + "）。PDF 已上传到思源，"
        + "但没解析成表格；配置好解析服务后点「重新解析」即可。", "#d9a015");
    } else {
      invSetStatus("导入失败：" + msg, "#c0392b");
    }
  });
}

var invImportResult = null;
function invShowImportResult(){
  var box = document.getElementById("invImportBox");
  if (!box) return;
  var r = invImportResult;
  if (!r) { box.innerHTML = ""; return; }
  var h = '<div class="inv-impBox"><div class="inv-impHead">解析结果 <button class="inv-impClose" id="invImpClose">✕</button></div>';
  if (r.ok.length) {
    h += '<div class="inv-impList">' + r.ok.map(function(x){
      return '<div class="inv-impRow">'
        + '<span class="inv-impDate">' + escH(x.date || "—") + '</span>'
        + '<span class="inv-impSeller" title="' + escH(x.seller) + '">' + escH(x.seller || x.file) + '</span>'
        + '<span class="inv-impItem" title="' + escH(x.item) + '">' + escH(x.item || "") + '</span>'
        + '<span class="inv-impAmt">' + (x.total != null ? x.total.toFixed(2) : "—") + '</span>'
        + '</div>';
    }).join("") + '</div>';
    h += '<div class="inv-impFoot">合计 <b>' + r.ok.reduce(function(a, b2){ return a + (b2.total || 0); }, 0).toFixed(2)
       + '</b> 元 · ' + r.ok.length + ' 张<button class="inv-impCommit" id="invImpCommit">✓ 写入数据库</button></div>';
  }
  if (r.bad.length) {
    h += '<div class="inv-impBad">' + r.bad.length + ' 个文件不是电子发票或解析失败：'
       + r.bad.slice(0, 5).map(function(x){ return escH(x.file); }).join("、") + '</div>';
  }
  h += '</div>';
  box.innerHTML = h;
  var cls = document.getElementById("invImpClose");
  if (cls) cls.onclick = function(){ invImportResult = null; invShowImportResult(); };
  var cm = document.getElementById("invImpCommit");
  if (cm) cm.onclick = invCommitImport;
}
/* ---- 把解析结果写入思源按月数据库 ---- */
var INV_CAT_RULES = [
  { k: "设备", re: /设备|仪器|电机|驱动器|控制器|传感器|模块|板|芯片|电源|电池|风扇|散热|连接器|接插件|端子|开关|继电器|轴承|丝杆|导轨|联轴器|齿轮|皮带|弹簧|螺丝|螺钉|螺母|垫片|法兰|管|阀|泵|气缸|液压/i, c: "设备费" },
  { k: "材料", re: /材料|钢材|铝|铜|塑料|橡胶|树脂|胶|焊|锡|线缆|电线|电缆|扎带|绝缘|胶带/i, c: "材料费" },
  { k: "耗材", re: /耗材|附件|工具|配件|打印|纸张|笔|墨|胶水/i, c: "耗材费" }
];
function invGuessCat(item, seller) {
  var t = (item || "") + " " + (seller || "");
  for (var i = 0; i < INV_CAT_RULES.length; i++) {
    if (INV_CAT_RULES[i].re.test(t)) return INV_CAT_RULES[i].c;
  }
  return "其他";
}

/* 按开票日期精确找月份文档（11月 / 十一月 / 2026-11），找不到返回 null */
function invFindMonthDoc(dateStr) {
  var mons = (invData.months || []).slice();
  var m = /^(\d{4})-(\d{2})/.exec(dateStr || "");
  if (!m) return mons[0] || null;
  var mm = Number(m[2]);
  var CN = ["", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二"];
  var pats = [new RegExp("^" + mm + "月"), new RegExp("^" + CN[mm] + "月"), new RegExp("^" + m[1] + "-" + m[2])];
  return mons.filter(function(x){
    return pats.some(function(re){ return re.test(x.name); });
  })[0] || null;
}

/* 用现有月份文档作为模板，新建目标月份（保持字段结构一致） */
function invCreateMonthDoc(month) {
  var S = INV_CFG;
  var base = String(INV_CFG.base || "").replace(/\/+$/, "");
  var token = String(INV_CFG.token || "");
  function post(p2, body){
    return fetch(base + p2, {
      method: "POST",
      headers: { "Content-Type": "application/json", "Authorization": "Token " + token },
      body: JSON.stringify(body || {})
    }).then(function(r){ return r.json(); }).then(function(j){
      if (j && j.code !== 0) throw new Error(j.msg || ("code " + j.code));
      return j.data;
    });
  }
  var tpl = (invData.months || [])[0];
  if (!tpl || !tpl.docId) return Promise.reject(new Error("没有可用的模板月份"));
  var newName = month + "月";
  var newPath = INV_ROOT + "/" + newName;
  return post("/api/filetree/createDocWithMd", {
    notebook: tpl.box || "20260315234119-pqudt2b",
    path: newPath,
    markdown: "## 明细表\n\n"
  }).then(function(newId){
    if (!newId) throw new Error("创建月份文档失败");
    /* 在文档里插入一个空数据库块，字段与模板一致 */
    return post("/api/block/appendBlock", {
      parentID: newId,
      dataType: "dom",
      data: '<div data-type="NodeAttributeView" data-av-type="table"></div>'
    }).then(function(){
      /* 取新文档里的 av-id */
      return post("/api/query/sql", { stmt: "SELECT id FROM blocks WHERE type='av' AND root_id='" + newId + "' LIMIT 1" });
    }).then(function(rows){
      var avBlockId = rows && rows[0] && rows[0].id;
      if (!avBlockId) throw new Error("数据库块创建失败");
      /* 沿用模板的列结构：复制三个字段 */
      return post("/api/av/getAttributeView", { id: tpl.avId }).then(function(src){
        var av = src && src.av;
        if (!av) throw new Error("读取模板字段失败");
        var newAvId = null;
        return post("/api/av/getAttributeView", { id: avBlockId }).then(function(nx){
          newAvId = nx && nx.av && nx.av.id;
          if (!newAvId) throw new Error("新数据库读取失败");
          var chain = Promise.resolve();
          (av.keyValues || []).forEach(function(kv){
            var k = kv.key;
            if (!k || !k.name) return;
            chain = chain.then(function(){
              return post("/api/av/addAttributeViewKey", {
                avID: newAvId, keyName: k.name, keyType: k.type || "text",
                previousKeyID: ""
              }).catch(function(){});
            });
          });
          return chain.then(function(){
            return { name: newName, hpath: newPath, docId: newId, avId: newAvId };
          });
        });
      });
    });
  });
}

/* 写一行到「发票总表」 */
function invWriteRow(parsed) {
  var S = INV_CFG;
  var base = String(INV_CFG.base || "").replace(/\/+$/, "");
  var token = String(INV_CFG.token || "");
  function post(path, body){
    return fetch(base + path, {
      method: "POST",
      headers: { "Content-Type": "application/json", "Authorization": "Token " + token },
      body: JSON.stringify(body || {})
    }).then(function(r){ return r.json(); }).then(function(j){
      if (j && j.code !== 0) throw new Error(j.msg || ("code " + j.code));
      return j.data;
    });
  }
  var docId = invData.docId, avId = invData.avId;
  if (!docId || !avId) return Promise.reject(new Error("发票总表未就绪"));
  var keyId = {};
  (invData.cols || []).forEach(function(c){ keyId[c.name] = c.id; });

  /* 1) 追加段落块，链接到 PDF */
  /* 优先用思源上传接口返回的 assetPath —— 那是思源自己认的相对路径，
     本地和远程都适用。parsed.path 只作兜底（老版本解析服务才会给）。
     这里不假设任何本地目录（早先写死过某个本地路径）。 */
  var rel = String(parsed.assetPath || parsed.path || "").replace(/\\/g, "/");
  var ai = rel.toLowerCase().indexOf("/assets/");
  if (ai >= 0) rel = rel.slice(ai + 1);
  if (rel.indexOf("assets/") !== 0) rel = "assets/" + rel.replace(/^\/+/, "");
  var label = parsed.file || "发票.pdf";
  return post("/api/block/appendBlock", {
    parentID: docId, dataType: "markdown",
    data: "[" + label + "](" + rel + ")"
  }).then(function(d){
    var ops = (d && d.doOperations) || (Array.isArray(d) && d[0] && d[0].doOperations);
    var newId = ops && ops[0] && ops[0].id;
    if (!newId) throw new Error("创建行失败");
    /* 2) 挂进数据库 */
    return post("/api/av/addAttributeViewBlocks", {
      avID: avId, blockID: docId, previousID: "",
      srcs: [{ itemID: newId, id: newId, isDetached: false }]
    }).then(function(){ return newId; });
  }).then(function(newId){
    /* 3) 写各字段 */
    var cat = invGuessCat(parsed.item, parsed.seller);
    var fields = [
      ["日期", { type: "text", text: { content: parsed.date || "" } }],
      ["金额", { type: "number", number: { content: parsed.total != null ? parsed.total : 0,
                    isNotEmpty: parsed.total != null, format: "",
                    formattedContent: parsed.total != null ? String(parsed.total) : "" } }],
      ["类别", { type: "text", text: { content: cat } }],
      ["销售方", { type: "text", text: { content: parsed.seller || "" } }],
      ["发票号", { type: "text", text: { content: parsed.invoiceNo || parsed.ticketNo || "" } }],
      ["项目", { type: "text", text: { content: parsed.item || "" } }]
    ];
    var chain = Promise.resolve();
    fields.forEach(function(f){
      var kid = keyId[f[0]];
      if (!kid) return;
      chain = chain.then(function(){
        return post("/api/av/setAttributeViewBlockAttr", {
          avID: avId, keyID: kid, itemID: newId, value: f[1]
        }).catch(function(){});
      });
    });
    return chain.then(function(){ return { id: newId, cat: cat }; });
  });
}

/* 把解析结果写入「发票总表」 */
function invCommitImport(){
  var r = invImportResult;
  if (!r || !r.ok.length) return;
  if (!invData.docId) { invSetStatus("发票总表未就绪，请先刷新", "#c0392b"); return; }
  if (r._running) return;
  r._running = true;
  r._done = 0;
  r._failed = 0;
  var total = r.ok.length;

  function progress(){
    var box = document.getElementById("invImportBox");
    if (!box) return;
    var f = box.querySelector(".inv-impFoot");
    if (f) {
      f.innerHTML = '正在写入数据库 <b>' + r._done + '/' + total + '</b>'
        + (r._failed ? ' · 失败 ' + r._failed : '');
    }
  }
  progress();
  invSetStatus("正在写入 0/" + total + "…", "#1B365D");

  var chain = Promise.resolve();
  r.ok.forEach(function(p){
    chain = chain.then(function(){
      return invWriteRow(p).then(function(){
        r._done++;
        progress();
        invSetStatus("正在写入 " + r._done + "/" + total + "…", "#1B365D");
      }).catch(function(e){
        r._failed++;
        progress();
      });
    });
  });

  return chain.then(function(){
    r._running = false;
    invSetStatus("✓ 已写入发票总表 " + r._done + " 条"
                 + (r._failed ? "，失败 " + r._failed : ""),
                 r._failed ? "#d9a015" : "#3E6B4F");
    /* 保留结果框，只把按钮换成完成状态 */
    var box = document.getElementById("invImportBox");
    if (box) {
      var f = box.querySelector(".inv-impFoot");
      if (f) {
        f.innerHTML = '<span style="color:#3E6B4F">✓ 已写入 ' + r._done + ' 条'
          + (r._failed ? '，失败 ' + r._failed : '') + '</span>';
      }
    }
    /* 刷新列表，但不碰结果框 */
    try { invData.loaded = false; } catch(e){}
    return invLoad(true).catch(function(){});
  });
}


  /* ---------- 对外接口 ---------- */
  root.InvoiceModule = {
    /** 注入连接信息
     *  cfg.base     思源地址（必填）
     *  cfg.token    思源令牌（必填）
     *  cfg.parser   解析服务地址（可选，默认 http://127.0.0.1:3923）
     *  cfg.parserToken 解析服务令牌（可选，服务端设了 INVOICE_TOKEN 才需要）
     */
    init: function (cfg) {
      cfg = cfg || {};
      INV_CFG = {
        base: String(cfg.base || '').replace(/\/+$/, ''),
        token: String(cfg.token || '')
      };
      /* 解析服务单独存：本机可以不填，部署到服务器时填反代地址 */
      try {
        var o = {};
        if (cfg.parser) o.base = String(cfg.parser).trim().replace(/\/+$/, '');
        if (cfg.parserToken) o.parserToken = String(cfg.parserToken).trim();
        if (o.base || o.parserToken) {
          localStorage.setItem('dsh.worktable.invoice.v1', JSON.stringify(o));
        }
      } catch (e) {}
      return this;
    },
    /** 渲染到容器并加载数据 */
    mount: function (el) {
      if (!el) return this;
      el.innerHTML = INVOICE_PANEL_HTML;
      try { invInit(); } catch (e) { console.warn('[invoice] 初始化失败', e); }
      try { invLoad(false); } catch (e2) {}
      return this;
    },
    /** 强制刷新 */
    refresh: function () { try { return invLoad(true); } catch (e) {} },
    getCfg: function () { return INV_CFG; }
  };
})(typeof window !== 'undefined' ? window : this);
