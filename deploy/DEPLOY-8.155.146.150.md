# 部署到 8.155.146.150（Docker + OCR + HTTPS）

照这个顺序做。每一步都给了验证命令，出问题能马上知道卡在哪。

**本方案：带 OCR（能识别扫描件/拍照）+ HTTPS（Let's Encrypt 免费证书）**

> 你的域名：**blinest.icu**（托管在 Cloudflare）
> 本方案使用子域名 **invoice.blinest.icu**
>
> ⚠ **必须先做这一步**：到 Cloudflare 加一条 A 记录
> ```
> 类型: A    名称: invoice    内容: 8.155.146.150    代理状态: 仅限 DNS（灰色云朵）
> ```
> **代理状态一定要选「仅限 DNS」**。如果开着橙色云朵（Cloudflare 代理），
> Let's Encrypt 验证会失败——它会解析到 Cloudflare 的 IP 而不是你的服务器。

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

## 第 4 步：上 HTTPS（Nginx + Let's Encrypt）

服务现在只绑在 `127.0.0.1:3923`，外网还连不上。用 Nginx 挡一层，顺便签免费证书。

### 4.1 先确认域名解析（在你 Windows 电脑上）

```powershell
nslookup invoice.blinest.icu
# 应该返回 8.155.146.150
```

没生效就先等几分钟，或者在 DNS 后台改好再继续。

### 4.2 放行端口

```bash
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
sudo ufw reload
```

如果是云服务器，**还要去控制台的安全组里放行 80 和 443**——这一步最常被漏掉。

### 4.3 一键配置

服务器上执行（换成你的实际域名和邮箱）：

```bash
cd /opt/invoice-src
sudo bash deploy/setup-nginx-https.sh invoice.blinest.icu 你的邮箱
```

脚本会依次完成：

1. 检查域名是否解析到本机
2. 确认解析服务在跑
3. 装 Nginx
4. 先配 HTTP 反代（给证书验证用）
5. 用 certbot 申请 Let's Encrypt 证书
6. 换成 HTTPS 配置 + 80 自动跳 443
7. 配置证书自动续期

看到这个就成功了：

```
==========================================
 完成！
 服务地址: https://invoice.blinest.icu
==========================================
```

### 4.4 验证

```bash
# 服务活着
curl https://invoice.blinest.icu/health
# {"ok":true,"port":3923,"auth":true,"ocr":true}

# 不带令牌被拒
curl -s -o /dev/null -w "%{http_code}\n" -X POST https://invoice.blinest.icu/upload
# 401

# 证书有效期
echo | openssl s_client -servername invoice.blinest.icu \
      -connect invoice.blinest.icu:443 2>/dev/null | openssl x509 -noout -dates
```

`ocr:true` 说明 OCR 已经就绪。

### 4.5 如果脚本失败

| 报错 | 原因 | 处理 |
|---|---|---|
| 域名解析不出 IP | DNS 没配或没生效 | 回去配 A 记录，等几分钟 |
| certbot 验证失败 | 80 端口没放行 | 检查 ufw **和云控制台安全组** |
| `nginx -t` 失败 | 配置文件语法错 | 看报错行，通常是域名写错 |
| 端口 80 被占 | 已有别的网站占用 | 用 `ss -tlnp | grep :80` 查，改成已有站点的一个子路径 |

手动排查证书问题：

```bash
sudo certbot certificates          # 看现有证书
sudo certbot renew --dry-run       # 测试续期（不会真的续）
```

## 第 5 步：配置客户端

### 工作台（独立页面 invoice-standalone.html）

| 字段 | 填什么 |
|---|---|
| 思源地址 | `http://8.155.146.150:6806` |
| API 令牌 | 你云端思源的令牌 |
| 发票解析服务 | `https://invoice.blinest.icu` |
| 解析服务令牌 | 第 2 步生成的 `INVOICE_TOKEN` |

### 在代码里调

```js
InvoiceModule.init({
  base:   'http://8.155.146.150:6806',
  token:  '云端思源令牌',
  parser: 'https://invoice.blinest.icu',
  parserToken: '第2步生成的令牌'
}).mount(document.getElementById('app'));
```

### 从你的电脑远程测一下

```powershell
curl.exe -s https://invoice.blinest.icu/health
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
→ 本方案默认就带 OCR。如果显示 false，看日志里有没有「OCR 不可用」：

```bash
docker compose -f deploy/docker-compose.yml logs | grep -i ocr
```

首次启动会后台加载模型（十几秒），期间 `ocr` 可能是 false，等一会儿再查。
如果一直 false，说明 rapidocr 没装上，重新构建：

```bash
docker compose -f deploy/docker-compose.yml build --no-cache
docker compose -f deploy/docker-compose.yml up -d
```

**OCR 解析很慢**
→ 正常。一张扫描件首次识别 5～15 秒。模型加载一次后会复用，
服务启动时已经预热过了。Nginx 的超时设的是 180 秒，够用。

**想确认服务重启后还在**
→ compose 里已经写了 `restart: unless-stopped`，Docker 开机自启就够了：

```bash
sudo systemctl enable docker
```
