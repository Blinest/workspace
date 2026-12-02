# -*- mode: python ; coding: utf-8 -*-
#
# PyInstaller 打包配置：把 service.py 打成 exe（onedir，启动快）
#
# 用法（在 ocr-server 目录）：
#   python -m PyInstaller --noconfirm --clean ocr-server.spec
#
# 说明：
#   * Pix2Text 依赖 torch（公式识别），因此产物大约 800 MB～1 GB，属正常；
#   * 模型不打进 exe：首次运行会下载到用户目录，或把 models 目录放到 exe 同级并写进 config.json；
#   * 想要单文件就加 --onefile，但每次启动要解压 ~1 GB，很慢，不推荐。

import os
import sys

block_cipher = None

# 便携包里如果有 userprofile/（模型），一起带上；没有就跳过
here = os.path.abspath(os.path.dirname(SPEC))
datas = []
binaries = []
for extra in ("config.example.json", "invoice_parse.py"):
    p = os.path.join(here, extra)
    if os.path.exists(p):
        datas.append((p, "."))

binaries = []

hiddenimports = [
    "pix2text",
    "cnocr",
    "cnstd",
    "onnxruntime",
    "pymupdf",
    "cv2",
    "PIL",
    "invoice_parse",
]

# 这些包带 yaml / 模型清单等数据文件，必须整体收集，否则打包后运行时报找不到配置
try:
    from PyInstaller.utils.hooks import collect_all
    for pkg in ("pix2text", "cnocr", "cnstd", "onnxruntime", "rapidocr"):
        try:
            d, b, h = collect_all(pkg)
            datas += d
            binaries += b
            hiddenimports += h
        except Exception:
            pass
except Exception:
    pass

a = Analysis(
    [os.path.join(here, "service.py")],
    pathex=[here],
    binaries=binaries,
    datas=datas,
    hiddenimports=hiddenimports,
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=["tkinter", "matplotlib", "IPython", "notebook", "pytest"],
    win_no_prefer_redirects=False,
    win_private_assemblies=False,
    cipher=block_cipher,
    noarchive=False,
)
pyz = PYZ(a.pure, a.zipped_data, cipher=block_cipher)

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name="OCRServer",
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=False,
    console=True,          # 服务端需要看日志；想要无窗口改成 False
    disable_windowed_traceback=False,
    argv_emulation=False,
    target_arch=None,
    codesign_identity=None,
    entitlements_file=None,
)

coll = COLLECT(
    exe,
    a.binaries,
    a.zipfiles,
    a.datas,
    strip=False,
    upx=False,
    upx_exclude=[],
    name="OCRServer",
)
