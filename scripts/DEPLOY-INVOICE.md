# 发票解析服务 · 部署到服务器

把 `invoice_parser.py` 跑在服务器上，工作台和网页版都能通过它解析 PDF 发票。

服务本身很轻：一个 Python 进程、零第三方 Web 框架（`http.server`），只有 PDF 解析依赖 pymupdf。

---

## 一、服务器上要做什么

### 1. 装依赖

```bash
# 建议 Python 3.9+
python3 -m venv /opt/invoice/venv
/opt/invoice/venv/bin/pip install -r requirements-invoice.txt
```

只装 `pymupdf` 就能解析文字版电子发票（绝大多数）。

**只有需要识别扫描件/图片时才装 OCR**，它会让镜像大 300MB 左右：

```bash
/opt/invoice/venv/bin/pip install rapidocr-onnxruntime
```

### 2. 传文件

```bash
# 只需要一个文件
scp scripts/invoice_parser.py root@你的服务器:/opt/invoice/
```

### 3. 设置环境变量

| 变量 | 默认 | 说明 |
|---|---|---|
| `INVOICE_PORT` | `3923` | 监听端口 |
| `INVOICE_HOST` | `127.0.0.1` | 监听地址。**对外提供服务要设 `0.0.0.0`** |
| `INVOICE_TOKEN` | 空 | 设为非空就要求请求带令牌（强烈建议公网部署时设置） |
| `INVOICE_MAX_UPLOAD` | `20971520` | 上传上限（字节），默认 20MB |

### 4. 启动

先手动跑一下确认没问题：

```bash
cd /opt/invoice
INVOICE_HOST=0.0.0.0 INVOICE_TOKEN=你的随机令牌 ./venv/bin/python invoice_parser.py
```

看到这两行就对了：

```
[invoice] 发票解析服务已启动 http://0.0.0.0:3923
[invoice] 已启用 token 鉴权
```

验证：

```bash
curl http://127.0.0.1:3923/health
# {"ok":true,"port":3923,"auth":true,"ocr":false}
```

`ocr:false` 表示没装 OCR，只能解析文字版 PDF。

---

## 二、做成开机自启（systemd）

把 `deploy/invoice-parser.service` 复制过去：

```bash
sudo cp deploy/invoice-parser.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now invoice-parser
sudo systemctl status invoice-parser
```

看日志：

```bash
journalctl -u invoice-parser -f
```

### 那份 service 文件里要改的地方

```ini
User=root                          # 改成实际运行用户
WorkingDirectory=/opt/invoice
Environment=INVOICE_HOST=0.0.0.0
Environment=INVOICE_TOKEN=换成你自己的随机串
ExecStart=/opt/invoice/venv/bin/python /opt/invoice/invoice_parser.py
```

生成一个随机令牌：

```bash
python3 -c "import secrets; print(secrets.token_urlsafe(32))"
```

---

## 三、对外开放（反向代理 + HTTPS）

**不要直接把 3923 暴露到公网。** 用 Nginx 挡一层，顺便加上 HTTPS。

```nginx
server {
    listen 443 ssl http2;
    server_name invoice.你的域名.com;

    ssl_certificate     /etc/letsencrypt/live/invoice.你的域名.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/invoice.你的域名.com/privkey.pem;

    # 发票 PDF 可能十几 MB，别用默认的 1M
    client_max_body_size 20m;

    location / {
        proxy_pass         http://127.0.0.1:3923;
        proxy_set_header   Host              $host;
        proxy_set_header   X-Real-IP         $remote_addr;
        proxy_set_header   X-Forwarded-For   $proxy_add_x_forwarded_for;
        proxy_set_header   X-Forwarded-Proto $scheme;
        proxy_read_timeout 120s;      # OCR 比较慢
    }
}
```

配好之后，服务本身可以只监听 `127.0.0.1`（更安全）：

```ini
Environment=INVOICE_HOST=127.0.0.1
```

防火墙只放 443：

```bash
sudo ufw allow 443/tcp
sudo ufw deny 3923/tcp
```

---

## 四、客户端怎么填

服务地址填反向代理的地址即可，例如 `https://invoice.你的域名.com`。

如果设了 `INVOICE_TOKEN`，请求要带上它：

```bash
# 上传解析
curl -X POST https://invoice.你的域名.com/upload \
     -H "X-Token: 你的令牌" \
     -F "file=@发票.pdf"

# 也接受 Authorization 头
curl -X POST https://invoice.你的域名.com/upload \
     -H "Authorization: Bearer 你的令牌" \
     -F "file=@发票.pdf"
```

返回：

```json
{
  "ok": true,
  "file": "发票.pdf",
  "invoiceNo": "24312000000123456789",
  "date": "2026-11-20",
  "seller": "某某科技有限公司",
  "total": 1280.00,
  "tax": 72.45,
  "item": "技术服务费",
  "ocr": false
}
```

---

## 五、接口一览

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/health` | 健康检查，**不需要令牌** |
| POST | `/upload` | 上传 PDF/图片解析（`multipart/form-data`，字段名任意） |
| POST | `/parse` | 按服务器本地路径解析（服务端自己也在这台机器上时用） |
| POST | `/scan` | 批量扫描服务器上某个目录的 PDF |

`/upload` 是给浏览器和工作台用的；`/parse`、`/scan` 只在文件本来就在服务器上时才有意义。

---

## 六、常见问题

**`ocr:false`，扫描件解析失败**
→ 没装 OCR。执行 `pip install rapidocr-onnxruntime` 后重启服务。

**上传大文件报 413**
→ Nginx 的 `client_max_body_size` 或 `INVOICE_MAX_UPLOAD` 设小了，两处都要够。

**报「未授权」**
→ 服务端设了 `INVOICE_TOKEN`，请求没带或带错了。`/health` 不受影响，可以用它先确认服务活着。

**中文乱码**
→ 服务返回的是 UTF-8 + `ensure_ascii=False`。如果是终端显示问题，不影响接口。

**解析出来字段是空的**
→ 不是标准电子发票（缺发票号码/价税合计）会直接报错。OCR 结果差的话先确认 PDF 是不是纯图片。
