# 发票解析服务 · 容器化部署
#
# 构建：
#   docker build -f deploy/Dockerfile -t invoice-parser .
#
# 运行：
#   docker run -d --name invoice \
#     -p 127.0.0.1:3923:3923 \
#     -e INVOICE_TOKEN=你的令牌 \
#     invoice-parser
#
# 想带 OCR（体积大 300MB 左右）：
#   把下面安装 rapidocr 那行注释取消掉

FROM python:3.11-slim

WORKDIR /app

# pymupdf 是纯 wheel，不需要编译工具链
COPY scripts/requirements-invoice.txt .
RUN pip install --no-cache-dir -r requirements-invoice.txt

# OCR 可选：取消注释可识别扫描件/图片，但镜像会大 300MB 左右
# RUN pip install --no-cache-dir rapidocr-onnxruntime

COPY scripts/invoice_parser.py .

# 容器内必须监听 0.0.0.0，否则外面连不上
ENV INVOICE_HOST=0.0.0.0 \
    INVOICE_PORT=3923 \
    INVOICE_MAX_UPLOAD=20971520

EXPOSE 3923

# 用非 root 跑
RUN useradd -m -u 10001 appuser
USER appuser

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s \
  CMD python -c "import urllib.request,sys; sys.exit(0 if urllib.request.urlopen('http://127.0.0.1:3923/health',timeout=4).status==200 else 1)"

CMD ["python", "invoice_parser.py"]
