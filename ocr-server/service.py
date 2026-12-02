#!/usr/bin/env python3
"""Local Pix2Text OCR service for siyuan-pdf-zotero (standalone engine package).

Protocol (same shape as the other local OCR engines):

    GET  /health
    GET  /selftest
    POST /ocr   {"imageBase64": "...", "mode": "auto|formula|text", "options": {...}}

The service is intentionally dependency-light at the HTTP layer. Pix2Text is
initialised lazily so /health can report import/model errors instead of
preventing the process from starting.
"""
from __future__ import annotations

import base64
import io
import json
import os
import sys
import time
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any

# 打包成 exe 后 __file__ 在 _internal 里，配置/模型要跟 exe 同级
ROOT = os.path.dirname(os.path.abspath(sys.executable)) if getattr(sys, "frozen", False) else os.path.dirname(os.path.abspath(__file__))
PORTABLE_HOME = os.path.join(ROOT, "userprofile")
if os.path.isdir(PORTABLE_HOME):
    os.environ["USERPROFILE"] = PORTABLE_HOME
    os.environ["HOME"] = PORTABLE_HOME
    os.environ["APPDATA"] = os.path.join(PORTABLE_HOME, "AppData", "Roaming")
    os.environ["LOCALAPPDATA"] = os.path.join(PORTABLE_HOME, "AppData", "Local")
CONFIG_PATH = os.path.join(ROOT, "config.json")
MAX_BODY = 30 * 1024 * 1024
VERSION = "pix2text-ocr-0.2"
ENGINE = "pix2text"

_p2t: Any = None
_engine_key = ""
_init_error = ""


def load_config() -> dict:
    try:
        with open(CONFIG_PATH, "r", encoding="utf-8") as handle:
            return json.load(handle)
    except Exception:
        return {}


def init_engine(options: dict | None = None) -> Any:
    global _p2t, _engine_key, _init_error
    options = options or {}
    config = load_config()
    device = str(options.get("device") or os.environ.get("PIX2TEXT_DEVICE") or config.get("device") or "cpu")
    if device == "auto":
        device = None
    enable_table = bool(options.get("enableTable", config.get("enableTable", False)))
    enable_spell = bool(options.get("enableSpellChecker", True))
    mfd_model = str(options.get("mfdModel") or "mfd-1.5")
    mfr_model = str(options.get("mfrModel") or "mfr-1.5")
    languages = options.get("languages") or config.get("languages") or ["zh", "en"]
    mapped_languages = [
        {"zh": "ch_sim", "ch": "ch_sim", "ch_sim": "ch_sim", "en": "en"}.get(str(language), str(language))
        for language in languages
    ]
    mfd_config = {"model_name": mfd_model, "model_backend": "onnx"}
    shape = str(options.get("mfdStaticShape") or "").strip()
    if shape:
        if "x" in shape.lower():
            first, second = shape.lower().split("x", 1)
            mfd_config["static_resized_shape"] = [int(first), int(second)]
        else:
            mfd_config["static_resized_shape"] = int(shape)
    formula_config = {"model_name": mfr_model, "model_backend": "onnx"}
    context = str(options.get("mfrContext") or "").strip()
    if context:
        formula_config["context"] = context
    total_configs = {
        "text_formula": {
            "languages": mapped_languages,
            "mfd": mfd_config,
            "formula": formula_config,
        }
    }
    key = json.dumps({"device": device, "table": enable_table, "spell": enable_spell, "configs": total_configs}, ensure_ascii=False, sort_keys=True)
    if _p2t is not None and key == _engine_key:
        return _p2t
    try:
        from pix2text import Pix2Text

        _p2t = Pix2Text.from_config(
            total_configs=total_configs,
            enable_formula=True,
            enable_table=enable_table,
            enable_spell_checker=enable_spell,
            device=device,
        )
        _engine_key = key
        _init_error = ""
        return _p2t
    except Exception as exc:  # noqa: BLE001
        _p2t = None
        _engine_key = ""
        _init_error = f"{type(exc).__name__}: {exc}"
        raise


def bbox_of(position: Any) -> dict | None:
    try:
        xs = [float(point[0]) for point in position]
        ys = [float(point[1]) for point in position]
        if not xs or not ys:
            return None
        return {"x": min(xs), "y": min(ys), "w": max(xs) - min(xs), "h": max(ys) - min(ys)}
    except Exception:
        return None


def item(type_name: str, text: str, score: float, position: Any = None) -> dict:
    is_formula = type_name in ("formula", "isolated", "embedding")
    return {
        "type": "text" if type_name == "text" else "formula",
        "latex": text if is_formula else "",
        "text": text,
        "confidence": float(score or 0),
        "bbox": bbox_of(position) if position is not None else None,
    }


def as_entries(raw: Any) -> list:
    if raw is None:
        return []
    if isinstance(raw, list):
        return raw
    if isinstance(raw, dict):
        return [raw]
    if isinstance(raw, str):
        return [{"text": raw, "score": 1.0}]
    return []


def prepare_image(image: Any) -> Any:
    """Upscale small PDF crops so multi-line formulas keep enough detail."""
    try:
        from PIL import Image

        width, height = image.size
        longest = max(width, height)
        if longest >= 1000 or longest <= 0:
            return image
        scale = min(2.0, 1000.0 / longest)
        if scale <= 1.15:
            return image
        return image.resize((max(1, round(width * scale)), max(1, round(height * scale))), Image.Resampling.LANCZOS)
    except Exception:
        return image


def recognize(image: Any, mode: str, options: dict | None = None) -> dict:
    p2t = init_engine(options)
    image = prepare_image(image)
    started = time.time()
    mode = mode if mode in ("auto", "formula", "text") else "auto"
    items: list[dict] = []
    markdown_parts: list[str] = []
    if mode == "formula":
        raw = p2t.recognize_formula(image, return_text=False)
        for entry in as_entries(raw):
            text = str(entry.get("text", "")).strip()
            if not text:
                continue
            items.append(item("formula", text, entry.get("score", 0), entry.get("position")))
            markdown_parts.append(f"$${text}$$")
        kind = "formula"
    elif mode == "text":
        raw = p2t.recognize_text(image, return_text=False)
        for entry in as_entries(raw):
            text = str(entry.get("text", "")).strip()
            if not text:
                continue
            items.append(item("text", text, entry.get("score", 0), entry.get("position")))
            markdown_parts.append(text)
        kind = "text"
    else:
        # containFormula=False: 跳过 MFD（公式检测）。纯文字页里 MFD 会把 "a"、"e.g" 误判成
        # 公式，并把紧挨着的文字裁掉/切碎 —— 前端检测到垃圾公式过多时会用这个开关重跑一次。
        raw = p2t.recognize_text_formula(
            image,
            return_text=False,
            contain_formula=bool(options.get("containFormula", True)),
        )
        has_text = False
        has_formula = False
        for entry in as_entries(raw):
            type_name = str(entry.get("type", "text"))
            text = str(entry.get("text", "")).strip()
            if not text:
                continue
            if type_name == "text":
                has_text = True
                markdown_parts.append(text)
            elif type_name == "isolated":
                has_formula = True
                markdown_parts.append(f"$${text}$$")
            else:
                has_formula = True
                markdown_parts.append(f"${text}$")
            items.append(item(type_name, text, entry.get("score", 0), entry.get("position")))
        kind = "mixed" if has_text and has_formula else ("formula" if has_formula else "text")
    return {
        "ok": True,
        "kind": kind,
        "markdown": "\n\n".join(markdown_parts).strip(),
        "items": items,
        "elapsedMs": int((time.time() - started) * 1000),
        "engine": ENGINE,
    }


def selftest() -> dict:
    from PIL import Image

    samples_dir = os.path.join(ROOT, "samples")
    candidates = []
    if os.path.isdir(samples_dir):
        candidates = sorted(
            os.path.join(samples_dir, name) for name in os.listdir(samples_dir)
            if name.lower().endswith((".png", ".jpg", ".jpeg", ".webp"))
        )
    if not candidates:
        return {"ok": False, "error": "samples/ 目录为空，无法自检"}
    results = []
    for path in candidates[:3]:
        with Image.open(path) as image:
            payload = recognize(image, "formula")
        results.append({
            "image": os.path.basename(path),
            "markdown": payload["markdown"],
            "elapsedMs": payload["elapsedMs"],
        })
    return {"ok": True, "engine": ENGINE, "version": VERSION, "results": results}



# ---------------- 版式分析（Doclayout-YOLO） ----------------
_layout_parser = None


def get_layout_parser(device: str = "cpu"):
    global _layout_parser
    if _layout_parser is None:
        from pix2text.doc_yolo_layout_parser import DocYoloLayoutParser

        _layout_parser = DocYoloLayoutParser.from_config({}, device=device)
    return _layout_parser


def layout_of(image):
    parser = get_layout_parser()
    res = parser.parse(image)
    blocks = res[0] if isinstance(res, tuple) else res
    out = []
    for b in blocks or []:
        try:
            pos = b.get("position")
            if pos is None:
                continue
            xs = [float(p[0]) for p in pos]
            ys = [float(p[1]) for p in pos]
            out.append({
                "type": str(b.get("type") or b.get("label") or ""),
                "score": float(b.get("score") or 0),
                "bbox": {"x": min(xs), "y": min(ys),
                         "w": max(xs) - min(xs), "h": max(ys) - min(ys)},
            })
        except Exception:
            continue
    return {"ok": True, "width": image.size[0], "height": image.size[1], "boxes": out}


def _invoice_ocr(png_bytes: bytes) -> str:
    """发票页 OCR：只做文字识别（不谈公式），按 y/x 排成行。"""
    from PIL import Image

    image = Image.open(io.BytesIO(png_bytes)).convert("RGB")
    res = recognize(image, "text", {})
    rows = []
    for it in res.get("items") or []:
        text = str(it.get("text") or "").strip()
        if not text:
            continue
        bb = it.get("bbox") or {}
        rows.append((float(bb.get("y") or 0), float(bb.get("x") or 0), text))
    rows.sort(key=lambda r: (round(r[0] / 12), r[1]))
    return "\n".join(r[2] for r in rows)


class Handler(BaseHTTPRequestHandler):
    server_version = "SiYuanPix2TextOCR/0.2"

    def log_message(self, fmt: str, *args: Any) -> None:
        sys.stderr.write("[pix2text] " + (fmt % args) + "\n")

    def _files_from_multipart(self, raw: bytes, ctype: Any):
        """把所有带 filename 的部分抠出来，返回 [(bytes, filename), ...]。"""
        import re as _re

        m = _re.search(r'boundary="?([^";]+)"?', ctype or "")
        if not m:
            raise ValueError("缺少 multipart boundary")
        boundary = ("--" + m.group(1)).encode()
        out = []
        for part in raw.split(boundary):
            if b"\r\n\r\n" not in part:
                continue
            head, body = part.split(b"\r\n\r\n", 1)
            if b"filename=" not in head:
                continue
            body = body.rstrip(b"\r\n")
            if body.endswith(b"--"):
                body = body[:-2].rstrip(b"\r\n")
            fm = _re.search(rb'filename="?([^";\r\n]+)"?', head)
            name = fm.group(1).decode("utf-8", "ignore") if fm else ""
            out.append((body, name))
        if not out:
            raise ValueError("没有找到文件字段")
        return out

    def _file_from_multipart(self, raw: bytes, ctype: Any):
        """从 multipart/form-data 里抠出第一个带 filename 的部分。"""
        body, name = self._files_from_multipart(raw, ctype)[0]
        return body, name

    def send_bytes(self, status: int, data: bytes, ctype: str, filename: str = "") -> None:
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        if filename:
            self.send_header("Content-Disposition", 'attachment; filename="%s"' % filename)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.end_headers()
        self.wfile.write(data)

    def _save_and_report(self, data: bytes, out_dir: str, name: str) -> None:
        """把结果写到磁盘（默认「下载」目录），返回落盘路径。"""
        try:
            d = out_dir
            if not d:
                # ⚠ 本服务为了模型自包含，改写过 USERPROFILE/HOME，
                # 所以只能用 HOMEDRIVE+HOMEPATH 拿真实用户目录
                home = ""
                hd, hp = os.environ.get("HOMEDRIVE"), os.environ.get("HOMEPATH")
                if hd and hp:
                    home = hd + hp
                if not home or not os.path.isdir(home):
                    home = os.path.expanduser("~")
                d = os.path.join(home, "Downloads")
                if not os.path.isdir(d):
                    d = os.path.join(home, "Desktop")
                if not os.path.isdir(d):
                    d = home
            os.makedirs(d, exist_ok=True)
            safe = "".join(ch for ch in name if ch not in '\\/:*?"<>|').strip() or "export.bin"
            path = os.path.join(d, safe)
            base, ext = os.path.splitext(path)
            k = 1
            while os.path.exists(path):
                path = "%s-%d%s" % (base, k, ext)
                k += 1
            # 先写临时文件再原子改名：避免杀毒软件/Word 抢到「还没写完」的文件
            tmp_path = path + ".part%d" % os.getpid()
            with open(tmp_path, "wb") as f:
                f.write(data)
                f.flush()
                os.fsync(f.fileno())
            os.replace(tmp_path, path)
            self.send_json(200, {"ok": True, "path": path, "bytes": len(data)})
        except Exception as exc:  # noqa: BLE001
            self.send_json(200, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})

    def send_json(self, status: int, payload: dict) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.end_headers()
        self.wfile.write(body)

    def do_OPTIONS(self) -> None:  # noqa: N802
        self.send_response(204)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.end_headers()

    def do_GET(self) -> None:  # noqa: N802
        route = self.path.split("?")[0]
        if route == "/health":
            config = load_config()
            ready = False
            error = ""
            try:
                if _p2t is None:
                    init_engine()
                ready = True
            except Exception as exc:  # noqa: BLE001
                error = str(exc)
            self.send_json(200, {
                "ok": ready,
                "engine": ENGINE,
                "engines": [ENGINE],
                "version": VERSION,
                "capabilities": {"formula": True, "text": True, "mixed": True},
                "modelReady": ready,
                "models": config.get("modelDir", os.path.join(PORTABLE_HOME, "AppData", "Roaming")),
                "pid": os.getpid(),
                "error": error,
            })
            return
        if route == "/selftest":
            try:
                self.send_json(200, selftest())
            except Exception as exc:  # noqa: BLE001
                traceback.print_exc()
                self.send_json(500, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})
            return
        self.send_json(404, {"ok": False, "error": "not found"})

    def do_POST(self) -> None:  # noqa: N802
        route = self.path.split("?")[0]
        if route == "/doc2docx":
            # 旧版 .doc 模板 → .docx（借本机 Word 的 COM，模板只用一次，慢点没关系）
            try:
                length = int(self.headers.get("Content-Length", "0"))
                raw = self.rfile.read(length) if length else b""
                if not raw:
                    raise ValueError("空文件")
                import base64 as _b64
                import os as _os
                import subprocess
                import tempfile
                work = tempfile.mkdtemp(prefix="doc2docx_")
                src = _os.path.join(work, "in.doc")
                dst = _os.path.join(work, "out.docx")
                with open(src, "wb") as f:
                    f.write(raw)
                ps = _os.path.join(work, "conv.ps1")
                with open(ps, "w", encoding="utf-8") as f:
                    f.write(
                        "$ErrorActionPreference='Stop'\n"
                        "$w = $null\n"
                        "try {\n"
                        "  $w = New-Object -ComObject Word.Application\n"
                        "  $w.Visible = $false\n"
                        "  $w.DisplayAlerts = 0\n"
                        "  $doc = $w.Documents.Open('%s', $false, $true)\n"
                        "  $doc.SaveAs2('%s', 16)\n"
                        "  $doc.Close(0)\n"
                        "} finally {\n"
                        "  if ($w) { $w.Quit() }\n"
                        "}\n" % (src.replace("'", "''"), dst.replace("'", "''"))
                    )
                # Word COM 需要真实的用户配置目录（本服务把 APPDATA 等改到了包内，必须还原）
                env = dict(os.environ)
                hd, hp = os.environ.get("HOMEDRIVE"), os.environ.get("HOMEPATH")
                if hd and hp:
                    home = hd + hp
                    env["USERPROFILE"] = home
                    env["HOME"] = home
                    env["APPDATA"] = os.path.join(home, "AppData", "Roaming")
                    env["LOCALAPPDATA"] = os.path.join(home, "AppData", "Local")
                cp = subprocess.run(
                    ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", ps],
                    capture_output=True, timeout=240, env=env,
                )
                if not _os.path.exists(dst):
                    tail = (cp.stderr or b"")[-400:].decode("utf-8", "ignore") or (cp.stdout or b"")[-200:].decode("utf-8", "ignore")
                    raise RuntimeError("Word 转换失败 rc=%s %s" % (cp.returncode, tail.replace("\n", " ")[:300]))
                with open(dst, "rb") as f:
                    data = f.read()
                self.send_json(200, {"ok": True, "docx": _b64.b64encode(data).decode("ascii")})
            except Exception as exc:  # noqa: BLE001
                traceback.print_exc()
                self.send_json(200, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})
            return
        if route == "/save":
            # 把前端生成的任意文件（比如 .docx）写到「下载」目录，返回落盘路径
            try:
                from urllib.parse import urlparse, parse_qs
                q = parse_qs(urlparse(self.path).query)
                name = (q.get("name", ["export.bin"])[0] or "export.bin")
                out_dir = (q.get("dir", [""])[0] or "").strip()
                length = int(self.headers.get("Content-Length", "0"))
                data = self.rfile.read(length) if length else b""
                if not data:
                    raise ValueError("空文件")
                self._save_and_report(data, out_dir, name)
            except Exception as exc:  # noqa: BLE001
                traceback.print_exc()
                self.send_json(200, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})
            return
        if route in ("/merge", "/zip"):
            # 发票批量导出：合并成一个 PDF / 打包成 zip（纯本地，不需要 OCR）
            # ?save=1&dir=...&name=... 时直接落盘并返回路径，否则回二进制
            try:
                from urllib.parse import urlparse, parse_qs
                q = parse_qs(urlparse(self.path).query)
                want_save = (q.get("save", ["0"])[0] == "1")
                out_dir = (q.get("dir", [""])[0] or "").strip()
                out_name = (q.get("name", [""])[0] or "").strip()
                length = int(self.headers.get("Content-Length", "0"))
                if length <= 0 or length > MAX_BODY * 4:
                    raise ValueError("请求体为空或过大")
                raw = self.rfile.read(length)
                files = self._files_from_multipart(raw, self.headers.get("Content-Type"))
                if route == "/merge":
                    import pymupdf
                    out = pymupdf.open()
                    for data, _name in files:
                        try:
                            src = pymupdf.open(stream=data, filetype="pdf")
                            out.insert_pdf(src)
                            src.close()
                        except Exception:
                            continue
                    if out.page_count == 0:
                        raise ValueError("没有可合并的 PDF")
                    data = out.tobytes(garbage=3, deflate=True)
                    out.close()
                    if want_save:
                        self._save_and_report(data, out_dir, out_name or "发票-合并.pdf")
                    else:
                        self.send_bytes(200, data, "application/pdf", "merged.pdf")
                else:
                    import io as _io
                    import zipfile
                    buf = _io.BytesIO()
                    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as zf:
                        used = set()
                        for data, name in files:
                            nm = name or "file.pdf"
                            base, dot, ext = nm.rpartition(".")
                            k = 1
                            while nm in used:
                                nm = "%s-%d.%s" % (base, k, ext) if dot else "%s-%d" % (nm, k)
                                k += 1
                            used.add(nm)
                            zf.writestr(nm, data)
                    if want_save:
                        self._save_and_report(buf.getvalue(), out_dir, out_name or "发票.zip")
                    else:
                        self.send_bytes(200, buf.getvalue(), "application/zip", "invoices.zip")
            except Exception as exc:  # noqa: BLE001
                traceback.print_exc()
                self.send_json(200, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})
            return
        if route == "/invoice":
            # 发票解析：和阅读器共用同一个 Pix2Text 引擎，不再单独跑 3923 服务
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if length <= 0 or length > MAX_BODY:
                    raise ValueError("请求体为空或过大")
                raw = self.rfile.read(length)
                data, fname = self._file_from_multipart(raw, self.headers.get("Content-Type"))
                import tempfile
                import time as _t
                import invoice_parse
                tmp = os.path.join(tempfile.gettempdir(), "inv_%d_%d.pdf" % (os.getpid(), int(_t.time() * 1000)))
                with open(tmp, "wb") as f:
                    f.write(data)
                invoice_parse.OCR_FN = _invoice_ocr
                try:
                    res = invoice_parse.parse_invoice_pdf(tmp)
                    res["file"] = fname or res.get("file") or "invoice.pdf"
                    res["path"] = ""
                finally:
                    try:
                        os.remove(tmp)
                    except Exception:
                        pass
                self.send_json(200, res)
            except Exception as exc:  # noqa: BLE001
                traceback.print_exc()
                self.send_json(200, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})
            return
        if route == "/layout":
            try:
                length = int(self.headers.get("Content-Length", "0"))
                payload = json.loads(self.rfile.read(length).decode("utf-8")) if length else {}
                b64 = str(payload.get("imageBase64", ""))
                if not b64:
                    raise ValueError("missing imageBase64")
                from PIL import Image
                img = Image.open(io.BytesIO(base64.b64decode(b64))).convert("RGB")
                self.send_json(200, layout_of(img))
            except Exception as exc:
                traceback.print_exc()
                self.send_json(500, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})
            return
        if route != "/ocr":
            self.send_json(404, {"ok": False, "error": "not found"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if length <= 0 or length > MAX_BODY:
                raise ValueError("请求体为空或过大")
            payload = json.loads(self.rfile.read(length).decode("utf-8"))
            image_base64 = str(payload.get("imageBase64", ""))
            if not image_base64:
                raise ValueError("缺少 imageBase64")
            from PIL import Image

            image = Image.open(io.BytesIO(base64.b64decode(image_base64))).convert("RGB")
            options = payload.get("options") if isinstance(payload.get("options"), dict) else {}
            if options.get("engine") and str(options.get("engine")) != ENGINE:
                raise ValueError(f"该服务只提供 Pix2Text 引擎，收到 engine={options.get('engine')}")
            result = recognize(image, str(payload.get("mode", "auto")), options)
            self.send_json(200, result)
        except Exception as exc:  # noqa: BLE001
            traceback.print_exc()
            self.send_json(500, {"ok": False, "error": f"{type(exc).__name__}: {exc}", "detail": _init_error})


def lan_ips() -> list:
    """列出本机局域网 IPv4，用来告诉用户该填哪个地址。"""
    import socket
    ips = set()
    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            ips.add(info[4][0])
    except Exception:
        pass
    try:
        t = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        t.connect(("8.8.8.8", 80))
        ips.add(t.getsockname()[0])
        t.close()
    except Exception:
        pass
    return sorted(i for i in ips if not i.startswith("127."))


def main() -> int:
    if "--selftest" in sys.argv:
        try:
            print(json.dumps(selftest(), ensure_ascii=False, indent=2))
            return 0
        except Exception as exc:  # noqa: BLE001
            print(f"selftest FAILED: {type(exc).__name__}: {exc}", file=sys.stderr)
            return 1
    config = load_config()
    port = int(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1].isdigit() else int(config.get("port", 8891))
    # --lan / --host 0.0.0.0：局域网里其他设备也能用
    host = str(config.get("host", "0.0.0.0"))
    argv = sys.argv[1:]
    if "--lan" in argv:
        host = "0.0.0.0"
    if "--host" in argv:
        try:
            host = str(argv[argv.index("--host") + 1])
        except Exception:
            pass
    if os.environ.get("OCR_HOST"):
        host = os.environ["OCR_HOST"]
    server = ThreadingHTTPServer((host, port), Handler)
    print(f"Pix2Text OCR server listening on http://{host}:{port}", flush=True)
    if host in ("0.0.0.0", "::"):
        for ip in lan_ips():
            print(f"  局域网可用：http://{ip}:{port}", flush=True)
        print("  提示：Windows 防火墙需要放行 TCP " + str(port) + "；公网/不可信网络别这么开", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
