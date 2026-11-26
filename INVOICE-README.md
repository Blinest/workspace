# 发票管家

从「思源科研工作台」拆出来的独立模块，用于管理发票：导入 PDF、自动解析票面信息、归档到思源的数据库里。

## 这个分支有什么

```
frontend/
  invoice.js                 发票模块（约 750 行，零依赖）
  invoice-standalone.html    独立运行页面
scripts/
  invoice_parser.py          PDF 解析服务（OCR + 票面字段提取）
```

`main` 分支里的发票代码已经全部移到这里，主程序不再包含发票功能。

---

## 快速开始

### 1. 打开界面

直接用浏览器打开 `frontend/invoice-standalone.html`，填三样东西：

| 项 | 说明 |
|---|---|
| 思源地址 | 一般是 `http://127.0.0.1:6806` |
| API 令牌 | 思源 → 设置 → 关于 → API 令牌 |
| 解析服务 | 一般是 `http://127.0.0.1:3923`（下一步启动） |

数据存在思源笔记本 `/生活工具/发票管家` 里，不依赖本地数据库，换台电脑填同样的地址和令牌就能看到同一批发票。

### 2. 启动解析服务（可选）

只有导入 PDF 时才需要。不装也能手动录入。

```bash
pip install -r requirements.txt
python scripts/invoice_parser.py
```

默认监听 `127.0.0.1:3923`，提供两个接口：

```
POST /parse    接收 PDF/图片，返回解析出的票面字段
GET  /health   {"ok": true}
```

依赖 `pymupdf`（解析 PDF）和 `rapidocr-onnxruntime`（图片文字识别）。体积比较大，所以没打进安装包。

---

## 在别的页面里用这个模块

```html
<script src="invoice.js"></script>
<script>
  InvoiceModule
    .init({ base: 'http://127.0.0.1:6806', token: '你的令牌' })
    .mount(document.getElementById('容器'));
</script>
```

对外接口：

| 方法 | 作用 |
|---|---|
| `init({ base, token, parser, parserToken })` | 注入连接信息 |
| `mount(el)` | 渲染面板并加载数据 |
| `refresh()` | 重新拉取 |
| `getCfg()` | 读当前配置 |

模块只依赖两样外部东西：`INV_CFG`（通过 `init` 注入）和 `window.__TAURI_INTERNALS__`（可选，浏览器里没有也能跑）。

---

## 解析服务：本地和服务器用同一套接口

以前本地版走 `POST /parse`，传**服务器本地路径** ——
这只有「解析服务和浏览器在同一台机器」才行，服务一放到服务器上就用不了。

现在两边都走 `POST /upload`，传**文件内容**：

```
浏览器 / 工作台  --(multipart 上传 PDF)-->  解析服务  -->  返回字段
```

所以配置只要改一个地址：

| 场景 | 解析服务地址 |
|---|---|
| 本机 | `http://127.0.0.1:3923`（默认，不用填） |
| 自己的服务器 | `https://invoice.你的域名.com` |

服务器端设了 `INVOICE_TOKEN` 时，客户端要同步填「解析服务令牌」。
部署步骤见 [DEPLOY-INVOICE.md](DEPLOY-INVOICE.md)。

---

## 数据存在哪

所有发票信息都在思源的数据库里：

```
笔记本：个人
  └─ /生活工具/发票管家
       ├─ 发票总表            ← 所有发票作为数据库行
       └─ assets/             ← 原始 PDF
```

这样做的好处是：思源负责存储和搜索，这个工具只负责录入和展示。发票原件跟着笔记走，不会被锁在某个软件里。

---

## 和主分支的关系

这个分支是在 `main` 的基础上把发票功能剥离出来的。如果你只想要完整的工作台（不需要发票），用 `main`；只想要发票管理，用这个分支。
