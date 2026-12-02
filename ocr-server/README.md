# OCR 服务端（Pix2Text）· 局域网共享

把文献库/发票用的 OCR 引擎单独跑起来，局域网里其他设备的工作台只填一个地址就能用。

```
ocr-server/
├─ service.py        HTTP 服务：/ocr /layout /invoice /merge /zip /save /doc2docx /health
├─ invoice_parse.py  发票 PDF 解析（pymupdf + cv2），供 /invoice 调用
├─ start-lan.ps1     一键启动：提权 → 放行防火墙 → 监听 0.0.0.0 → 打印地址
├─ requirements.txt
└─ config.example.json
```

---

## 一、部署（二选一）

### 方式 A：用现成的便携包（推荐，自带模型，离线可用）

1. 从工作台机器上把 `OCR-Pix2Text-Portable` 整个目录拷到服务器（约 1.5 GB，模型在里面）；
2. 用本仓库的 `service.py`、`invoice_parse.py` 覆盖包里的同名文件；
3. 在本目录运行：

```powershell
powershell -ExecutionPolicy Bypass -File start-lan.ps1 -PortableDir "D:\OCR-Pix2Text-Portable"
```

### 方式 B：用自己的 Python（体积小，首次要联网装依赖）

```powershell
python -m venv .venv
.venv\Scripts\pip install -r requirements.txt
.venv\Scripts\python service.py --lan
```

> 模型会由 Pix2Text 自己下载到用户目录，第一次启动比较慢。

---

## 二、启动与验证

```powershell
# 本仓库脚本（会自动提权、放行 TCP 8891、后台启动服务）
powershell -ExecutionPolicy Bypass -File start-lan.ps1
```

启动成功会打印：

```
Pix2Text OCR server listening on http://0.0.0.0:8891
  局域网可用：http://192.168.10.230:8891
```

验证（浏览器或 curl）：

```
http://192.168.10.230:8891/health     → {"ok": true, "engine": "pix2text", ...}
```

> 首次启动要加载 ONNX 模型，`/health` 大约 1~2 分钟才通，之后是秒回。

---

## 三、客户端（其他电脑）怎么用

1. 装工作台 exe（不需要 OCR 便携包）；
2. **设置 → OCR 服务 → 服务地址** 填 `http://192.168.10.230:8891`；
3. 点「测试 OCR 引擎」，显示 `✓ OCR 引擎就绪` 即可。

填完后阅读器 OCR、发票解析、Word 导出都走这台服务器；地址只存在本机，不影响别人。

---

## 四、接口

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/health` | 健康检查（会触发模型加载） |
| POST | `/ocr` | `{imageBase64, mode: auto\|text\|formula, options}` → `{items, markdown}` |
| POST | `/layout` | `{imageBase64}` → `{boxes:[{type,score,bbox}]}`（版面分析） |
| POST | `/invoice` | multipart 发票 PDF → 字段 + 二维码 |
| POST | `/merge`、`/zip` | multipart 多个 PDF → 合并 PDF / 打包 zip；`?save=1&name=` 落盘 |
| POST | `/save` | 原始字节 + `?name=` → 写到「下载」 |
| POST | `/doc2docx` | 旧版 .doc → .docx（借本机 Word COM，需要装 Word） |

---

## 五、注意

- **安全**：服务没有鉴权，只建议在可信局域网里开；不要直接映射到公网。
- **防火墙**：`start-lan.ps1` 会加一条 TCP 8891 的入站规则（专用/域网络），需要管理员权限，脚本会自动提权。
- **端口**：默认 8891，改 `config.json` 里的 `port` 或命令行第一个参数。
- **只给本机用**：`service.py` 不带 `--lan`、且 `config.json` 里 `host` 写 `127.0.0.1`。
- `invoice_parse.py` 需要 `pymupdf` 和 `opencv-python`（二维码）；缺 cv2 时只是不返回二维码，不影响字段解析。

---

## 六、打包成 exe（给没有 Python 的机器）

```powershell
# 用便携包的运行时（依赖已装好，最快）
powershell -ExecutionPolicy Bypass -File build-exe.ps1 -PortableDir "C:\...\OCR-Pix2Text-Portable"

# 或者完全从零（会下载 torch，很慢）
powershell -ExecutionPolicy Bypass -File build-exe.ps1
```

产物：

```
dist\OCRServer\OCRServer.exe     # 双击或命令行启动
dist\OCRServer.zip                # 拷到别的机器解压即用
```

实测体积约 **800 MB～1 GB**（Pix2Text 依赖 torch，压不下去）；启动：`OCRServer.exe --lan`。

### 模型怎么处理

模型（`pix2text` / `cnocr` / `cnstd` / `Ultralytics` 四个目录，约 400 MB）**不放进 exe**：

- 服务器能联网：首次运行自动下载到 `%APPDATA%`，等 `/health` 通即可；
- 不能联网：把便携包 `userprofile\AppData\Roaming` 下的这四个目录，拷到目标机器的 `C:\Users\<用户名>\AppData\Roaming\` 即可。

### 打包脚本做了什么

1. 选解释器（便携包运行时 / 自建 venv）；
2. 便携包没有 pip 时自动用 `get-pip.py` 引导（只需一次）；
3. 装 PyInstaller；
4. 按 `ocr-server.spec` 打包（`collect_all` 收集 pix2text/cnocr/cnstd/onnxruntime 的 yaml 与清单）；
5. 压缩成 `dist\OCRServer.zip`。

> `service.py` 里对 `sys.frozen` 做了处理：打包后 `ROOT` 取 exe 所在目录，所以 `config.json`、`userprofile/`（模型）都放在 exe 旁边就行。
