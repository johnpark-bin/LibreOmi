#!/usr/bin/env python3
"""Lucide 아이콘을 새 Android 앱의 VectorDrawable이나 서버의 웹 관리 화면으로 넣는다.

사용법: python3 scripts/lucide_icon.py <이름>...            예: python3 scripts/lucide_icon.py mic trash
        python3 scripts/lucide_icon.py --mirror <이름>...   방향이 있어 RTL에서 뒤집을 아이콘
        python3 scripts/lucide_icon.py --web <이름>...      admin.html의 아이콘을 이것들로 모두 바꾼다

고정한 버전의 공식 저장소에서 받는다. 규칙은 docs/11-ui-guide.md §7에 있고 웹은 docs/14-server-ui-guide.md §6에 있다.
"""
import re
import sys
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

VERSION = "1.96.0"
COMMIT = "92e9f3192b35c5ef10375626234e68bf29afde52"
SOURCE = "https://raw.githubusercontent.com/lucide-icons/lucide/{}/icons/{}.svg"
DRAWABLE = Path(__file__).resolve().parent.parent / "apps/android/app/src/main/res/drawable"
ADMIN = Path(__file__).resolve().parent.parent / "crates/server/web/admin.html"
# SVG는 믿지 않는 자료다. 도형의 값에 쓰이는 글자만 받는다.
SAFE = re.compile(r"[MmZzLlHhVvCcSsQqTtAa0-9eE.,\s+-]+")


def path_data(node):
    tag, a = node.tag.split("}")[-1], node.attrib
    n = lambda key, default="0": float(a.get(key, default))
    if tag == "path":
        return a["d"]
    if tag in ("circle", "ellipse"):
        rx, ry = (n("r"), n("r")) if tag == "circle" else (n("rx"), n("ry"))
        return f"M{n('cx') - rx:g} {n('cy'):g}a{rx:g} {ry:g} 0 1 0 {2 * rx:g} 0a{rx:g} {ry:g} 0 1 0 {-2 * rx:g} 0z"
    if tag == "line":
        return f"M{n('x1'):g} {n('y1'):g}L{n('x2'):g} {n('y2'):g}"
    if tag in ("polyline", "polygon"):
        return "M" + a["points"].strip() + ("z" if tag == "polygon" else "")
    if tag == "rect":
        x, y, w, h = n("x"), n("y"), n("width"), n("height")
        r = min(float(a.get("rx", a.get("ry", "0"))), w / 2, h / 2)
        arc = f"a{r:g} {r:g} 0 0 1"
        return (f"M{x + r:g} {y:g}h{w - 2 * r:g}{arc} {r:g} {r:g}v{h - 2 * r:g}{arc} {-r:g} {r:g}"
                f"h{2 * r - w:g}{arc} {-r:g} {-r:g}v{2 * r - h:g}{arc} {r:g} {-r:g}z")
    raise ValueError(f"모르는 도형: {tag}")


def shapes(name, svg):
    root = ET.fromstring(svg)
    if root.get("viewBox") != "0 0 24 24":
        raise ValueError(f"{name}: 24×24가 아니다")
    paths = [path_data(node) for node in root]
    if not paths or not all(SAFE.fullmatch(p) for p in paths):
        raise ValueError(f"{name}: 읽을 수 없는 도형")
    return paths


def convert(name, svg, mirror):
    paths = shapes(name, svg)
    body = "".join(
        f"""    <path
        android:pathData="{p}"
        android:strokeWidth="@dimen/icon_stroke"
        android:strokeColor="#FFFFFFFF"
        android:strokeLineCap="round"
        android:strokeLineJoin="round" />
""" for p in paths)
    return f"""<?xml version="1.0" encoding="utf-8"?>
<!-- Lucide {VERSION} "{name}". scripts/lucide_icon.py가 만든다. 라이선스: assets/licenses/lucide.txt -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp"
    android:height="24dp"
{'    android:autoMirrored="true"' + chr(10) if mirror else ''}    android:viewportWidth="24"
    android:viewportHeight="24">
{body}</vector>
"""


def fetch(name):
    with urllib.request.urlopen(SOURCE.format(COMMIT, name), timeout=30) as response:
        return response.read(65536)


def web(names):
    symbols = "\n".join(
        f'  <symbol id="i-{n}" viewBox="0 0 24 24">{"".join(f'<path d="{d}"/>' for d in shapes(n, fetch(n)))}</symbol>' for n in names)
    page = ADMIN.read_text(encoding="utf-8")
    page, found = re.subn(r"(<!-- Lucide )[^>]*(-->\n).*?(\n</svg>)",
                          lambda m: f"{m[1]}{VERSION}. ISC, © Lucide Icons and Contributors, https://lucide.dev/license. scripts/lucide_icon.py --web가 만든다. {m[2]}{symbols}{m[3]}",
                          page, count=1, flags=re.S)
    if not found:
        raise ValueError("admin.html에 아이콘 자리가 없다")
    ADMIN.write_text(page, encoding="utf-8")


def main(args):
    mirror = "--mirror" in args
    names = [a for a in args if a not in ("--mirror", "--web")]
    if not names or not all(re.fullmatch(r"[a-z0-9-]+", n) for n in names):
        sys.exit(__doc__)
    if "--web" in args:
        return web(names)
    for name in names:
        svg = fetch(name)
        target = DRAWABLE / f"ic_{name.replace('-', '_')}.xml"
        target.write_text(convert(name, svg, mirror), encoding="utf-8")
        print(target)


if __name__ == "__main__":
    main(sys.argv[1:])
