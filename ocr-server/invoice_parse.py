# -*- coding: utf-8 -*-
"""发票 PDF 解析（给 8891 的 Pix2Text 服务内部用，不再单独起 3923 服务）。

service.py 把 OCR_FN 注入进来（同一个 Pix2Text 引擎），所以文字版和图片版发票
都走文献库那一套识别，整个应用只有一个后台服务。
"""
import base64
import io
import os
import re

import pymupdf

# service.py 注入：png_bytes -> 纯文本
OCR_FN = None


# 判定「这张图是不是发票方向」用的关键词
_OCR_KEYS = ("发票", "价税合计", "发票号码", "行程单", "电子客票", "税额")


def _score(txt):
    t = txt or ""
    return sum(1 for k in _OCR_KEYS if k in t) * 100 + len(t) // 100


def ocr_pdf_pages(doc, max_pages=4):
    """把 PDF 每页渲染成图后交给 Pix2Text（注入的 OCR_FN），返回纯文本。

    有些行程单/扫描件整页是旋转 90° 的图片，直接 OCR 出来全是横躺的乱码，
    这里再转 90°/270° 各试一次，取「发票关键词最多」的那一版。
    """
    if OCR_FN is None:
        raise RuntimeError("没有注入 OCR 引擎（应该由 service.py 设置 OCR_FN）")
    texts = []
    for i, page in enumerate(doc):
        if i >= max_pages:
            break
        png = page.get_pixmap(dpi=200).tobytes("png")
        best = OCR_FN(png) or ""
        if _score(best) < 200:
            try:
                from PIL import Image
                im = Image.open(io.BytesIO(png))
                for ang in (90, 270, 180):
                    alt = OCR_FN(im.rotate(ang, expand=True).tobytes("png")) or ""
                    if _score(alt) > _score(best):
                        best = alt
                    if _score(best) >= 200:
                        break
            except Exception:
                pass
        if best.strip():
            texts.append(best)
    return "\n".join(texts)


def s(v):
    return "" if v is None else str(v)


def _qr_on_page(det, page, dpi):
    """在一页的某个分辨率上找二维码，返回 (base64 PNG, 文本) 或 (None, "")。"""
    import cv2
    import numpy as np
    try:
        pix = page.get_pixmap(dpi=dpi)
        arr = np.frombuffer(pix.samples, dtype=np.uint8).reshape(pix.height, pix.width, pix.n)
        if pix.n == 4:
            img = cv2.cvtColor(arr, cv2.COLOR_RGBA2BGR)
        elif pix.n == 1:
            img = cv2.cvtColor(arr, cv2.COLOR_GRAY2BGR)
        else:
            img = cv2.cvtColor(arr, cv2.COLOR_RGB2BGR)
    except Exception:
        return None, ""
    try:
        txt, pts, _ = det.detectAndDecode(img)
    except Exception:
        return None, ""
    if pts is None or len(pts) == 0:
        return None, ""
    try:
        xs = [float(pt[0]) for pt in pts[0]]
        ys = [float(pt[1]) for pt in pts[0]]
    except Exception:
        return None, ""
    pad = 14
    x0 = int(max(0, min(xs) - pad)); x1 = int(min(img.shape[1], max(xs) + pad))
    y0 = int(max(0, min(ys) - pad)); y1 = int(min(img.shape[0], max(ys) + pad))
    if x1 - x0 < 20 or y1 - y0 < 20:
        return None, ""
    crop = img[y0:y1, x0:x1]
    ok, buf = cv2.imencode(".png", crop)
    if not ok:
        return None, ""
    return base64.b64encode(buf.tobytes()).decode("ascii"), (txt or "").strip()


def extract_qr(doc, max_pages=2):
    """第一页找二维码，返回 (base64 PNG, 解码文本)。多试几个分辨率，小码也能抓到。"""
    try:
        import cv2
    except Exception:
        return None, ""
    det = cv2.QRCodeDetector()
    for i, page in enumerate(doc):
        if i >= max_pages:
            break
        for dpi in (220, 300, 160):
            png, txt = _qr_on_page(det, page, dpi)
            if png:
                return png, txt
    return None, ""


def parse_invoice_pdf(path):
    """解析一张电子发票 PDF，返回结构化字段。"""
    if not os.path.isfile(path):
        raise FileNotFoundError(path)

    doc = pymupdf.open(path)
    text = ""
    for page in doc:
        text += page.get_text()
    used_ocr = False
    if not text.strip():
        # 图片型 PDF（如手机 APP 出的行程单）：走 OCR
        text = ocr_pdf_pages(doc)
        used_ocr = True
    # 二维码单独裁出来（验真用），失败不影响别的字段
    try:
        qr_png, qr_text = extract_qr(doc)
    except Exception:
        qr_png, qr_text = None, ""
    doc.close()

    if not text.strip():
        raise ValueError("PDF 里没有可提取的文本，OCR 也未能识别（可能 OCR 引擎未安装）")

    lines = [l.strip() for l in text.splitlines() if l.strip()]
    _USED_OCR = used_ocr

    # 识别是否真的是发票：普通发票 / 航空行程单 / 火车票都算
    is_air = "客票行程单" in text or ("航空运输电子客票" in text)
    is_invoice = is_air or ("发票" in text and "价税合计" in text) or "发票号码" in text
    if not is_invoice:
        raise ValueError("不是电子发票：没找到「发票 / 价税合计 / 发票号码」任一特征")

    out = {
        "ok": True,
        "ocr": _USED_OCR,
        "file": os.path.basename(path),
        "path": path,
        "invoiceNo": "",
        "date": "",
        "buyer": "",
        "buyerTaxId": "",
        "seller": "",
        "sellerTaxId": "",
        "amount": None,
        "tax": None,
        "total": None,
        "taxRate": "",
        "item": "",
        "itemName": "",
        "qrcode": qr_png,
        "qrText": qr_text,
        "drawer": "",
        "ticketNo": "",
        
        "raw": text[:2000],
    }

    # 发票号码：20 位纯数字
    for l in lines:
        if re.fullmatch(r"\d{20}", l):
            out["invoiceNo"] = l
            break
    if not out["invoiceNo"]:
        # 有的版式是「发票号码：」下一行才给号码，或者号码只有 8 位（电子普票）
        m = re.search(r"发票号码[:：]\s*([0-9]{8,25})", text)
        if m:
            out["invoiceNo"] = m.group(1)

    # 开票日期：YYYY年MM月DD日
    m = re.search(r"(\d{4})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日", text)
    if m:
        out["date"] = "%s-%02d-%02d" % (m.group(1), int(m.group(2)), int(m.group(3)))

    # ---- 航空运输电子客票行程单（字段名与普通发票不同）----
    if is_air:
        # 发票号码：OCR 后可能带空格
        m = re.search(r"发票号码[:：]\s*([0-9]{10,25})", text.replace(" ", ""))
        if m:
            out["invoiceNo"] = m.group(1)
        # 填开日期（行程单用「填开日期」而非「开票日期」）
        m = re.search(r"填开日期[:：]?\s*(\d{4})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日", text)
        if not m:
            m = re.search(r"(\d{4})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日", text)
        if m:
            out["date"] = "%s-%02d-%02d" % (m.group(1), int(m.group(2)), int(m.group(3)))
        # 销售方 = 填开单位
        m = re.search(r"填开单位[:：]?\s*([^\n]+)", text)
        if m:
            v = m.group(1).strip()
            v = v.replace("（APP渠道)", "（APP渠道）")
            out["seller"] = v
        # 购买方名称
        m = re.search(r"购买方名称[:：]?\s*([^\n]+)", text)
        if m:
            v = m.group(1).strip()
            out["buyer"] = re.sub(r"^购买方名称[:：]?\s*", "", v)
        # 合计金额：行程单有「合计」栏，金额形如 CNY 1560.00
        totals = re.findall(r"CNY\s*([0-9]+(?:\.[0-9]{1,2})?)", text)
        if totals:
            vals = [float(x) for x in totals]
            out["total"] = max(vals)
            # 票价作为不含税金额
            m = re.search(r"票价[^\n]*?CNY\s*([0-9]+(?:\.[0-9]{1,2})?)", text)
            if not m:
                m = re.search(r"CNY\s*([0-9]+(?:\.[0-9]{1,2})?)", text)
            if m:
                out["amount"] = float(m.group(1))
            m = re.search(r"增值税税额?\s*CNY\s*([0-9]+(?:\.[0-9]{1,2})?)", text)
            if m:
                out["tax"] = float(m.group(1))
            elif out["amount"] is not None:
                out["tax"] = round(out["total"] - out["amount"], 2)
            m = re.search(r"增值税税率\s*([0-9]+(?:\.[0-9]+)?)\s*%", text)
            if m:
                out["taxRate"] = m.group(1) + "%"
        # 项目：航线 + 航班号
        route = re.findall(r"[自至][:：]\s*([\u4e00-\u9fa5]{2,8})", text)
        flight = re.search(r"\b([A-Z]{2}\d{3,4})\b", text)
        parts = []
        if len(route) >= 2:
            parts.append("%s-%s" % (route[0], route[1]))
        elif route:
            parts.append(route[0])
        if flight:
            parts.append(flight.group(1))
        if parts:
            out["item"] = "航空客票 " + " ".join(parts)
        else:
            out["item"] = "航空客票"
        # 客票号
        m = re.search(r"电子客票号码[:：]\s*([0-9]{10,20})", text)
        if m:
            out["ticketNo"] = m.group(1)

    # 统一社会信用代码（18 位，字母数字）
    tids = re.findall(r"\b([0-9A-Z]{18})\b", text)
    tids = [t for t in tids if re.search(r"\d", t)]
    if tids:
        out["buyerTaxId"] = tids[0]
        if len(tids) > 1:
            out["sellerTaxId"] = tids[1]
    else:
        # 少数是 15/17/20 位
        tids = re.findall(r"\b([0-9A-Z]{15,20})\b", text)
        tids = [t for t in tids if re.search(r"\d", t) and not re.fullmatch(r"\d{20}", t)]
        if tids:
            out["buyerTaxId"] = tids[0]
            if len(tids) > 1:
                out["sellerTaxId"] = tids[1]

    # 名称：买家名称固定是南京航空航天大学这类，按「名称：」后的顺序取
    # 文本里名称值出现在标签块之后，这里用排除法：出现两次的「名称」标签，
    # 真实值按 buyer/seller 的固定顺序排在税额块之前
    # 名称：发票模板有「购买方在前」也有「销售方在前」，OCR 行序还不可靠，
    # 所以按「标签上下文 + 税号首位」判定，最后才退回位置顺序。
    if not is_air:
        def _name_like(l):
            # 单位名称可能带括号后缀，如「武汉市…经营部（个体工商户）」，不能只看结尾
            if l.startswith(("名称", "项目名称", "统一社会信用代码", "纳税人识别号")):
                return False
            if "识别号" in l or "信用代码" in l:
                return False
            if re.search(r"(公司|个体工商户|经营部|合作社|商行|门市部|销售部|服务部)", l):
                return True
            return l.endswith(("厂", "店", "部", "社", "行", "中心", "大学", "学院", "研究所", "公司", "商行"))

        idx_name = [i for i, l in enumerate(lines) if _name_like(l)]
        idx_tid = [i for i, l in enumerate(lines) if re.fullmatch(r"[0-9A-Z]{18}", l)]

        def _clean(t):
            return re.sub(r"^名称[:：]\s*", "", t).strip()

        def _label_for(ni):
            """看这个名字前面 8 行里最近的「购买方 / 销售方」标签（兼容单字竖排）。"""
            ctx = "".join(lines[max(0, ni - 8):ni])
            b = ctx.rfind("购买方")
            s2 = ctx.rfind("销售方")
            if b < 0 and s2 < 0:
                b = ctx.rfind("购")
                s2 = ctx.rfind("销")
            if b > s2:
                return "buyer"
            if s2 > b:
                return "seller"
            return ""

        # 名字可能在税号前，也可能在后（不同模板），两种都试，取「两个税号配到不同名字」的那个
        def _mk(direction):
            tids = idx_tid[:2]
            if direction == "before":
                got = []
                for ti in tids:
                    cand = [ni for ni in idx_name if ni < ti]
                    if not cand:
                        return []
                    got.append(cand[-1])
            else:
                # 有的模板是「两个税号排在一起，两个名字跟在后面」，
                # 这种情况要按顺序各配一个，不能都取最近的
                after = [ni for ni in idx_name if ni > tids[0]]
                if len(after) < 2:
                    return []
                got = after[:2]
            return [(_clean(lines[ni]), _label_for(ni), lines[tids[k]][0])
                    for k, ni in enumerate(got)]

        pairs = _mk("before")
        if len(pairs) < 2 or pairs[0][0] == pairs[1][0]:
            alt = _mk("after")
            if len(alt) == 2 and alt[0][0] != alt[1][0]:
                pairs = alt if not pairs or pairs[0][0] == pairs[1][0] else pairs

        if len(pairs) >= 2:
            (n1, l1, c1), (n2, l2, c2) = pairs[0], pairs[1]
            labels = {l1, l2}
            if labels == {"buyer", "seller"}:
                # 标签能区分就按标签
                buyer, seller = (n1, n2) if l1 == "buyer" else (n2, n1)
            elif (c1 == "9") != (c2 == "9"):
                # 标签不可靠（常两块都算「购买方」）：用统一社会信用代码首位
                # 9 = 工商登记（企业，多为销售方），1/5/Y 多为机关/事业（购买方）
                buyer, seller = (n1, n2) if c1 != "9" else (n2, n1)
            else:
                buyer, seller = n1, n2
            if buyer:
                out["buyer"] = buyer
            if seller:
                out["seller"] = seller
        elif len(pairs) == 1:
            n1, l1, c1 = pairs[0]
            if l1 == "seller":
                out["seller"] = n1
            elif l1 == "buyer":
                out["buyer"] = n1
            elif not out["seller"]:
                out["seller"] = n1
        else:
            nm = [_clean(lines[i]) for i in idx_name]
            if nm and not out["buyer"]:
                out["buyer"] = nm[0]
            if len(nm) > 1 and not out["seller"]:
                out["seller"] = nm[1]

    # ---- 金额 ----
    # 各厂商排版顺序不同，不能按出现顺序取。
    # 策略：收集所有「小数位≤2 的货币数字」，用「金额 + 税额 = 价税合计」的关系反推。
    digits_with_cur = []
    # ¥ 与数字可能跨行：¥\n0.86 或 ¥86.40 都视为一个金额
    for m in re.finditer(r"[¥￥]\s*\n?\s*([0-9]+(?:\.[0-9]{1,2})?)(?![0-9.])", text):
        v = m.group(1)
        if len(v.replace(".", "")) > 12:
            continue
        digits_with_cur.append(float(v))
    # 也收集光秃秃的金额行（部分发票不带 ¥）
    bare = [float(x) for x in re.findall(r"(?m)^([0-9]+(?:\.[0-9]{1,2})?)$", text)
            if len(x.replace(".", "")) <= 12]

    cands = list(dict.fromkeys(digits_with_cur + bare))

    # 用「大写金额」交叉校验：捌拾陆圆肆角整 → 86.40
    cn_num = {"零":0,"壹":1,"贰":2,"叁":3,"肆":4,"伍":5,"陆":6,"柒":7,"捌":8,"玖":9}
    cn_unit = {"拾":10,"佰":100,"仟":1000}
    def cn_to_num(t):
        m = re.search(r"([零壹贰叁肆伍陆柒捌玖拾佰仟万亿圆元角分整]{3,})", t)
        if not m:
            return None
        s2 = m.group(1)
        if ("圆" not in s2 and "元" not in s2) or len(s2) < 3:
            return None
        # 必须至少含一个中文数字
        if not any(c in cn_num for c in s2):
            return None
        int_part, _, frac_part = re.split(r"([圆元])", s2, maxsplit=1)[1:] + [""] if False else (None, None, None)
        # 简单解析：整数部分 + 角分
        head, sep, tail = re.split(r"([圆元])", s2, maxsplit=1) + ["", ""] if False else (s2, "", "")
        mm = re.match(r"(.*?)[圆元](.*)", s2)
        if not mm:
            return None
        ip, fp = mm.group(1), mm.group(2)
        total = 0
        cur = 0
        for ch in ip:
            if ch in cn_num:
                cur = cn_num[ch]
            elif ch in cn_unit:
                total += (cur or 1) * cn_unit[ch]
                cur = 0
        total += cur
        jiao = re.search(r"([零壹贰叁肆伍陆柒捌玖])角", fp)
        fen = re.search(r"([零壹贰叁肆伍陆柒捌玖])分", fp)
        val = total
        if jiao:
            val += cn_num[jiao.group(1)] / 10
        if fen:
            val += cn_num[fen.group(1)] / 100
        return round(val, 2)

    upper = cn_to_num(text)

    best = None
    # 1) 大写金额精确匹配（最可靠，多页发票也只认最终合计）
    if upper is not None:
        for c in cands:
            if abs(c - upper) < 0.005:
                best = c
                break
    # 2) 大写没匹配上：找 a + b = c 的组合
    if best is None:
        for c in sorted(cands, reverse=True):
            hit = None
            for a in cands:
                if a >= c:
                    continue
                for b in cands:
                    if abs((a + b) - c) < 0.02:
                        hit = (a, b, c)
                        break
                if hit:
                    break
            if hit:
                out["amount"], out["tax"], out["total"] = hit
                best = hit[2]
                break
    # 3) 兜底：取最大金额
    if best is None and cands:
        best = max(cands)
    if best is None and upper is not None:
        best = upper      # 图片型发票常没有 ¥ 符号，大字金额是唯一可靠来源
    # 大字金额是「价税合计」的权威值：和候选对不上就以它为准（OCR 常丢 ¥ 和小数点）
    if upper is not None and (out["total"] is None or abs(float(out["total"]) - upper) > 0.005):
        out["total"] = upper
        smaller = [c for c in cands if c < upper - 0.001]
        out["amount"] = max(smaller) if smaller else upper
        out["tax"] = round(upper - out["amount"], 2)
    if out["total"] is None and best is not None:
        out["total"] = best
    if out["total"] is not None and out["amount"] is None:
        smaller = [c for c in cands if c < out["total"] - 0.001]
        if smaller:
            out["amount"] = max(smaller)
            out["tax"] = round(out["total"] - out["amount"], 2)
        else:
            out["amount"] = out["total"]
            out["tax"] = 0.0
    # 税率
    m = re.search(r"(\d+(?:\.\d+)?)\s*%", text)
    if m:
        out["taxRate"] = m.group(1) + "%"
    elif "免税" in text:
        out["taxRate"] = "免税"

    # 项目名称：形如 *金属制品*步进电机麦轮
    # itemName 是「零件名」——发票命名用（企业—零件—金额），取规格前面的那几个字
    m = re.search(r"\*([^*\n]+)\*\s*([^\n]*)", text)
    if m:
        cat = m.group(1).strip()
        rest = m.group(2).strip()
        part = re.split(r"[\s（(，,]", rest)[0] if rest else ""
        out["item"] = (cat + " " + rest).strip() if rest else cat
        out["itemName"] = (part or cat)[:20]
    else:
        for l in lines:
            if l.startswith("*"):
                out["item"] = l.replace("*", " ").strip()
                out["itemName"] = out["item"][:20]
                break

    # 开票人
    for i, l in enumerate(lines):
        if l.startswith("开票人"):
            if i + 1 < len(lines):
                nxt = lines[i + 1]
                if nxt and not re.match(r"^[¥￥\d]", nxt) and len(nxt) <= 10:
                    out["drawer"] = nxt
            break
    if not out["drawer"]:
        cand = [l for l in lines if 2 <= len(l) <= 4 and re.fullmatch(r"[\u4e00-\u9fa5]{2,4}", l)]
        if cand:
            out["drawer"] = cand[-1]

    # 兜底：如果金额没解析出来，从文件名推断
    if out["total"] is None:
        m = re.search(r"([0-9]+(?:\.[0-9]{1,2})?)\s*元", out["file"])
        if m:
            out["total"] = float(m.group(1))
            out["amount"] = out["total"]
    if not out["date"]:
        m = re.search(r"(\d{4})\.(\d{2})\.(\d{2})", out["file"])
        if m:
            out["date"] = "%s-%s-%s" % (m.group(1), m.group(2), m.group(3))

    return out
