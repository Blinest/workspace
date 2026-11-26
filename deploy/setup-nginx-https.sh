#!/usr/bin/env bash
# 一键配置 Nginx 反向代理 + Let's Encrypt HTTPS
#
# 用法（在服务器上，把域名换掉）：
#   sudo bash deploy/setup-nginx-https.sh invoice.blinest.icu your@email.com
#
# 前提：
#   1. 域名 A 记录已经指向 8.155.146.150，且已生效（dig 能查出来）
#   2. 80 / 443 端口在防火墙里放行
#   3. 发票服务容器已经在跑（docker compose up -d）

set -euo pipefail

DOMAIN="${1:-}"
EMAIL="${2:-}"

if [ -z "$DOMAIN" ]; then
  echo "用法: sudo bash $0 <域名> [邮箱]"
  echo "例:   sudo bash $0 invoice.blinest.icu your-email@example.com"
  exit 1
fi

echo "=== 1/6 检查域名解析 ==="
RESOLVED=$(getent hosts "$DOMAIN" | awk '{print $1}' | head -1 || true)
if [ -z "$RESOLVED" ]; then
  echo "✗ 域名 $DOMAIN 解析不出 IP。请先到 DNS 服务商加 A 记录指向本机 IP。"
  exit 1
fi
echo "  $DOMAIN -> $RESOLVED"
SERVER_IP=$(curl -s --max-time 5 https://api.ipify.org || echo "未知")
echo "  本机公网 IP: $SERVER_IP"
if [ "$RESOLVED" != "$SERVER_IP" ]; then
  echo "  ⚠ 解析的 IP 和本机公网 IP 不一致"
  echo "    你现在解析到: $RESOLVED"
  echo "    常见原因：Cloudflare 开了代理（橙色云朵）。"
  echo "    请到 Cloudflare 把这条 A 记录改成「仅限 DNS」（灰色云朵），等几分钟再试。"
  exit 1
fi

echo "=== 2/6 确认服务在跑 ==="
if ! curl -sf --max-time 5 http://127.0.0.1:3923/health > /dev/null; then
  echo "✗ 127.0.0.1:3923 连不上。先启动容器："
  echo "   docker compose -f deploy/docker-compose.yml up -d"
  exit 1
fi
curl -s http://127.0.0.1:3923/health
echo ""

echo "=== 3/6 安装 Nginx ==="
if command -v nginx > /dev/null 2>&1; then
  echo "  已安装，跳过"
else
  if command -v apt > /dev/null 2>&1; then
    apt update -qq && apt install -y nginx
  elif command -v yum > /dev/null 2>&1; then
    yum install -y nginx && systemctl enable --now nginx
  elif command -v dnf > /dev/null 2>&1; then
    dnf install -y nginx && systemctl enable --now nginx
  else
    echo "✗ 认不出包管理器，请手动装 Nginx"
    exit 1
  fi
fi

echo "=== 4/6 写入反代配置（先只用 HTTP，给证书验证用）==="
# certbot --webroot 需要一个能写的验证目录
mkdir -p /var/www/html
# CentOS 系 Nginx 默认没启用 conf.d
if [ -f /etc/nginx/nginx.conf ] && ! grep -q "conf.d/\*.conf" /etc/nginx/nginx.conf; then
  sed -i '/http {/a\    include /etc/nginx/conf.d/*.conf;' /etc/nginx/nginx.conf || true
fi

CONF="/etc/nginx/conf.d/invoice.conf"
cat > "$CONF" <<EOF
server {
    listen 80;
    server_name $DOMAIN;

    # 证书验证路径
    location /.well-known/acme-challenge/ {
        root /var/www/html;
    }

    # 发票 PDF 可能十几 MB
    client_max_body_size 20m;

    location / {
        proxy_pass         http://127.0.0.1:3923;
        proxy_set_header   Host              \$host;
        proxy_set_header   X-Real-IP         \$remote_addr;
        proxy_set_header   X-Forwarded-For   \$proxy_add_x_forwarded_for;
        proxy_set_header   X-Forwarded-Proto \$scheme;
        proxy_read_timeout 180s;    # OCR 慢
        proxy_send_timeout 180s;
    }
}
EOF
nginx -t
systemctl reload nginx || systemctl restart nginx
echo "  HTTP 反代已就绪"

echo "=== 5/6 申请证书 ==="
if ! command -v certbot > /dev/null 2>&1; then
  echo "  安装 certbot…"
  if command -v apt > /dev/null 2>&1; then
    apt install -y certbot
  else
    (command -v snap > /dev/null 2>&1 && snap install --classic certbot) || \
      (yum install -y certbot || dnf install -y certbot)
  fi
fi

# 有邮箱就自动同意条款；没有就用 --register-unsafely-without-email
EXTRA=""
if [ -n "$EMAIL" ]; then
  EXTRA="-m $EMAIL --agree-tos"
else
  EXTRA="--register-unsafely-without-email --agree-tos"
fi

if [ -d "/etc/letsencrypt/live/$DOMAIN" ]; then
  echo "  证书已存在，跳过申请"
else
  certbot certonly --webroot -w /var/www/html -d "$DOMAIN" $EXTRA --non-interactive || {
    echo "  ⚠ 证书申请失败。常见原因："
    echo "    · 80 端口没放行（防火墙/安全组）"
    echo "    · 域名解析还没生效"
    echo "    · /var/www/html 不存在，需要 mkdir -p /var/www/html"
    exit 1
  }
fi

echo "=== 6/6 换成 HTTPS 配置 ==="
cat > "$CONF" <<EOF
# 80 端口：全跳 443（保留 ACME 验证路径）
server {
    listen 80;
    server_name $DOMAIN;

    location /.well-known/acme-challenge/ {
        root /var/www/html;
    }
    location / {
        return 301 https://\$host\$request_uri;
    }
}

server {
    listen 443 ssl;
    http2 on;
    server_name $DOMAIN;

    ssl_certificate     /etc/letsencrypt/live/$DOMAIN/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/$DOMAIN/privkey.pem;
    ssl_protocols       TLSv1.2 TLSv1.3;
    ssl_ciphers         HIGH:!aNULL:!MD5;
    ssl_session_cache   shared:SSL:10m;
    ssl_session_timeout 10m;

    # 发票 PDF 可能十几 MB
    client_max_body_size 20m;

    # 基本安全头
    add_header X-Content-Type-Options nosniff always;
    add_header X-Frame-Options DENY always;
    add_header Referrer-Policy no-referrer always;

    location / {
        proxy_pass         http://127.0.0.1:3923;
        proxy_set_header   Host              \$host;
        proxy_set_header   X-Real-IP         \$remote_addr;
        proxy_set_header   X-Forwarded-For   \$proxy_add_x_forwarded_for;
        proxy_set_header   X-Forwarded-Proto \$scheme;
        proxy_read_timeout 180s;
        proxy_send_timeout 180s;
    }
}
EOF
nginx -t
systemctl reload nginx

echo "=== 自动续期 ==="
systemctl enable --now certbot.timer 2>/dev/null || \
  echo "  请确认 certbot 续期任务已配置（certbot renew --dry-run 可测试）"

echo ""
echo "=========================================="
echo " 完成！"
echo " 服务地址: https://$DOMAIN"
echo ""
echo " 验证:"
echo "   curl https://$DOMAIN/health"
echo ""
echo " 客户端填写:"
echo "   解析服务地址 = https://$DOMAIN"
echo "=========================================="
