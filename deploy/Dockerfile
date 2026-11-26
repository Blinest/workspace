# 发票解析服务 · 容器镜像
#
# 构建（默认带 OCR，能识别扫描件/图片，镜像约 550MB）：
#   docker build -f deploy/Dockerfile -t invoice-parser .
#
# 构建（不带 OCR，只解析文字版 PDF，镜像约 200MB）：
#   docker build -f deploy/Dockerfile --build-arg WITH_OCR=0 -t invoice-parser .
#
# 运行：
#   docker run -d --name invoice \
#     -p 127.0.0.1:3923:3923 \
#     -e INVOICE_TOKEN=你的令牌 \
#     --restart unless-stopped \
#     invoice-parser

FROM python:3.11-slim

WORKDIR /app

# 构建参数：默认 1 = 带 OCR（扫描件/拍照都能识别）
ARG WITH_OCR=1

# pymupdf 是纯 wheel，不需要编译工具链
COPY scripts/requirements-invoice.txt .
RUN pip install --no-cache-dir -r requirements-invoice.txt \
 && if [ "$WITH_OCR" = "1" ]; then \
      pip install --no-cache-dir rapidocr-onnxruntime; \
    fi

COPY scripts/invoice_parser.py .

# 容器内必须监听 0.0.0.0，否则映射到宿主机也连不上
ENV INVOICE_HOST=0.0.0.0 \
    INVOICE_PORT=3923 \
    INVOICE_MAX_UPLOAD=20971520

EXPOSE 3923

# 用非 root 跑
RUN useradd -m -u 10001 appuser
USER appuser

HEALTHCHECK --interval=30s --timeout=5s --start-period=40s \
  CMD python -c "import urllib.request,sys; sys.exit(0 if urllib.request.urlopen('http://127.0.0.1:3923/health',timeout=4).status==200 else 1)"

CMD ["python", "invoice_parser.py"]
