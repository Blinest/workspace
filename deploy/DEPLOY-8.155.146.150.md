# 部署到 8.155.146.150（Docker 版）

照这个顺序做。每一步都给了验证命令，出问题能马上知道卡在哪。

---

## 第 0 步：先检查服务器现状

SSH 登上去，一次性跑完：

```bash
echo "=== 系统 ==="; cat /etc/os-release | head -2
echo "=== Docker ==="; docker --version 2>/dev/null || echo "没装 Docker"
echo "=== Compose ==="; docker compose version 2>/dev/null || echo "没装 compose 插件"
echo "=== 3923 是否被占 ==="; (ss -tlnp 2>/dev/null || netstat -tlnp 2>/dev/null) | grep 3923 || echo "3923 空闲"
echo "=== Nginx ==="; nginx -v 2>/dev/null || echo "没装 Nginx"
echo "=== 防火墙 ==="; (ufw status 2>/dev/null || firewall-cmd --state 2>/dev/null) || echo "无 ufw/firewalld"
echo "=== 内存/磁盘 ==="; free -h | head -2; df -h / | tail -1
```

把输出发我，我按你的实际情况调整后面的步骤。

**如果没装 Docker**，先装：

```bash
# Ubuntu / Debian
curl -fsSL https://get.docker.com | sh
sudo systemctl enable --now docker
```

---

## 第 1 步：把代码放到服务器

只需要仓库里的几个文件。在**你的 Windows 电脑上**执行：

```powershell
cd D:\5_database\5_2_privdata\工作台
scp -r deploy scripts\invoice_parser.py scripts\requirements-invoice.txt root@8.155.146.150:/opt/invoice-src/
```

或者打包传过去更省事：

```powershell
cd D:\5_database\5_2_privdata\工作台
tar -czf invoice-deploy.tar.gz deploy scripts/invoice_parser.py scripts/requirements-invoice.txt
scp invoice-deploy.tar.gz root@8.155.146.150:/opt/
```

服务器上解包：

```bash
sudo mkdir -p /opt/invoice-src && cd /opt/invoice-src
sudo tar -xzf /opt/invoice-deploy.tar.gz
ls -R   # 确认看到 deploy/ 和 scripts/
```

---

## 第 2 步：生成令牌并启动

```bash
cd /opt/invoice-src

# 生成一个随机令牌（记下来，客户端要填这个）
export INVOICE_TOKEN=$(openssl rand -hex 24)
echo "你的令牌是: $INVOICE_TOKEN"

# 构建并启动
docker compose -f deploy/docker-compose.yml up -d --build
```

首次构建要几分钟（下载 python 镜像 + 装 pymupdf）。

**验证容器起来了：**

```bash
docker compose -f deploy/docker-compose.yml ps
# 应该是 running，STATUS 里显示 healthy

docker compose -f deploy/docker-compose.yml logs --tail 20
# 应该看到：[invoice] 发票解析服务已启动 http://0.0.0.0:3923
#           [invoice] 已启用 token 鉴权
```

---

## 第 3 步：本机验证服务

在**服务器上**：

```bash
# health 不需要令牌
curl -s http://127.0.0.1:3923/health
# {"ok":true,"port":3923,"auth":true,"ocr":false}

# 不带令牌应该被拒
curl -s -o /dev/null -w "%{http_code}\n" -X POST http://127.0.0.1:3923/upload
# 401

# 带令牌（这里只是验证鉴权，没传文件所以会是 400，不是 401 就对了）
curl -s -X POST http://127.0.0.1:3923/upload -H "X-Token: $INVOICE_TOKEN"
# {"ok":false,"error":"请用 multipart/form-data 上传文件"}
```

---

## 第 4 步：让它能被外面访问

现在服务只绑在 `127.0.0.1:3923`，外网还连不上。两个选择：

### 方案 A：走 Nginx 反向代理（推荐，能上 HTTPS）

先装 Nginx：

```bash
sudo apt install -y nginx          # Debian/Ubuntu
# 或 sudo yum install -y nginx     # CentOS
```

新建配置：

```bash
sudo tee /etc/nginx/conf.d/invoice.conf > /dev/null <<'EOF'
server {
    listen 80;
    server_name 8.155.146.150;

    # 发票 PDF 可能十几 MB
    client_max_body_size 20m;

    location / {
        proxy_pass         http://127.0.0.1:3923;
        proxy_set_header   Host              $host;
        proxy_set_header   X-Real-IP         $remote_addr;
        proxy_set_header   X-Forwarded-For   $proxy_add_x_forwarded_for;
        proxy_set_header   X-Forwarded-Proto $scheme;
        proxy_read_timeout 120s;     # OCR 慢，别用默认 60s
    }
}
EOF

sudo nginx -t && sudo systemctl reload nginx
```

放行 80 端口：

```bash
sudo ufw allow 80/tcp          # 有 ufw 时
# 或 sudo firewall-cmd --add-service=http --permanent && sudo firewall-cmd --reload
```

### 方案 B：直接开放 3923（简单，但不加密）

改 `deploy/docker-compose.yml` 里的端口映射：

```yaml
ports:
  - "3923:3923"
```

重启：

```bash
docker compose -f deploy/docker-compose.yml up -d
```

**然后一定要限制来源 IP**，否则谁拿到令牌都能用：

```bash
sudo ufw allow from 你的家庭宽带IP to any port 3923
sudo ufw deny 3923
```

---

## 第 5 步：配置客户端

### 工作台（独立页面 invoice-standalone.html）

| 字段 | 填什么 |
|---|---|
| 思源地址 | `http://8.155.146.150:6806` |
| API 令牌 | 你云端思源的令牌 |
| 发票解析服务 | 方案 A：`http://8.155.146.150`　方案 B：`http://8.155.146.150:3923` |
| 解析服务令牌 | 第 2 步生成的 `INVOICE_TOKEN` |

### 在代码里调

```js
InvoiceModule.init({
  base:   'http://8.155.146.150:6806',
  token:  '云端思源令牌',
  parser: 'http://8.155.146.150',      // 方案 B 则加 :3923
  parserToken: '第2步生成的令牌'
}).mount(document.getElementById('app'));
```

### 从你的电脑远程测一下

```powershell
# 方案 A
curl.exe -s http://8.155.146.150/health

# 方案 B
curl.exe -s http://8.155.146.150:3923/health
```

返回 `{"ok":true,...}` 就通了。

---

## 第 6 步：以后要更新代码

```bash
cd /opt/invoice-src
# 重新传 invoice_parser.py 覆盖 scripts/
docker compose -f deploy/docker-compose.yml up -d --build
```

---

## 常见问题

**构建卡在 pip install**
→ 服务器访问 PyPI 慢。可以加国内源：

```bash
# 改 deploy/Dockerfile，把 pip install 换成：
RUN pip install --no-cache-dir -r requirements-invoice.txt -i https://pypi.tuna.tsinghua.edu.cn/simple
```

**`docker compose` 报 command not found**
→ 装的是老版本。用 `docker-compose`（中间有横线）试试，或者升级 Docker。

**容器起来但 healthcheck 一直 unhealthy**
→ `docker compose logs` 看报错。常见是端口被占（第 0 步查过没）。

**上传大文件返回 413**
→ 两处都要改：Nginx 的 `client_max_body_size`、环境变量 `INVOICE_MAX_UPLOAD`。

**`ocr:false`，扫描件解析不出来**
→ 重新构建时带上 OCR：

```bash
docker compose -f deploy/docker-compose.yml build --build-arg WITH_OCR=1
docker compose -f deploy/docker-compose.yml up -d
```

**想确认服务重启后还在**
→ compose 里已经写了 `restart: unless-stopped`，Docker 开机自启就够了：

```bash
sudo systemctl enable docker
```
