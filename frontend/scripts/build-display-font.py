#!/usr/bin/env python3
"""重切纸张页展示字体子集(PJ Display / PJ Serif)。

为什么要有这个脚本:static/fonts 下的 woff2 是**按文案裁的子集**(2026-10-03 起按页内
展示文案收字形)。改 landing / docs / assistant / login 的展示文案后必须重跑,否则新字
回退系统字体 —— 展示大字会粗细不一,一眼假。

两套展示字体:
  · PJ Display = Noto Sans SC 700/900 —— 黑体,做标题;
  · PJ Serif   = Noto Serif SC 900   —— 宋体,做**印刷感的大字**。
    宋体只在 macOS 叫 Songti SC,Windows 的 SimSun 放大后基本不可用,所以必须自带,
    不能指望系统字体。

用法:
    python3 scripts/build-display-font.py        # 从页面源码收集文案并重切全部字族

依赖:pip install fonttools brotli(woff2 压缩要 brotli)。
网络:需要访问 fonts.googleapis.com / fonts.gstatic.com 下载源文件;
     子集化在本地完成,产物进 static/fonts/,运行时零外部依赖。

收集范围:四页源码里 <h1>/<h2>/<h3> 的文本(去掉内联标签与 Svelte 表达式),
加上全部可见 ASCII 与中文标点 —— 展示文字里混的「AGENT」「/」这类拉丁字符
也要由同一套字体出,粗细才一致。正文走系统字体,不占子集,不用管。

来自数组的动态标题(`{#each xs as x}<h3>{x.title}</h3>`)在 <script> 里,
上面的规则看不见 —— 用页面里的标记显式补:
    <!-- display-text: 标题一 / 标题二 / ... -->
"""

from __future__ import annotations

import html
import re
import sys
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAGES = [
    ROOT / "src" / "routes" / "landing" / "+page.svelte",
    ROOT / "src" / "routes" / "docs" / "+page.svelte",
    ROOT / "src" / "routes" / "assistant" / "+page.svelte",
    ROOT / "src" / "routes" / "(auth)" / "login" / "+page.svelte",
]
OUT_DIR = ROOT / "static" / "fonts"

# 一个字族 = 一份源 + 若干字重。files 的 key 是字重,value 是产物文件名。
FAMILIES = [
    {
        "name": "PJ Display",
        "source": "Noto Sans SC",
        "css": "https://fonts.googleapis.com/css2?family=Noto+Sans+SC:wght@700;900&display=swap",
        "files": {700: "pj-display-700.woff2", 900: "pj-display-900.woff2"},
    },
    {
        "name": "PJ Serif",
        "source": "Noto Serif SC",
        "css": "https://fonts.googleapis.com/css2?family=Noto+Serif+SC:wght@900&display=swap",
        "files": {900: "pj-serif-900.woff2"},
    },
]

# ⚠️ 不能带浏览器 UA:带了对 CJK 字体 Google 会返回**上百个 unicode-range 分片**,
#    正则只会抓到第一片(几十个字)。裸请求(无浏览器 UA)才返回完整的 ttf,
#    一次到位 —— 子集化在本地做,源文件大一点无所谓。
UA = "build-display-font/1.0"


def strip_svelte_noise(src: str) -> str:
    """去掉 HTML 注释、<script>、<style> —— 三者里都是代码与批注,不是文案。"""
    src = re.sub(r"<!--.*?-->", "", src, flags=re.S)
    src = re.sub(r"<script.*?</script>", "", src, flags=re.S)
    src = re.sub(r"<style.*?</style>", "", src, flags=re.S)
    return src


MARKER_RE = re.compile(r"<!--\s*display-text:\s*(.*?)\s*-->", flags=re.S)


def collect_display_text() -> str:
    """收四页 h1/h2/h3 的可见文本 + 显式标记的展示文案。

    h3 标题常来自 `<script>` 里的数组(如 `{#each proofs as p}<h3>{p.title}</h3>`),
    strip_svelte_noise 会把 script 整段丢掉,那些字就收不到。页面上用
      <!-- display-text: 标题一 / 标题二 / ... -->
    把这类**动态展示文案**显式列出来,这里在剥注释**之前**先读走。
    """
    parts: list[str] = []
    for page in PAGES:
        if not page.exists():
            print(f"  ! 跳过(不存在): {page.relative_to(ROOT)}", file=sys.stderr)
            continue
        raw = page.read_text(encoding="utf-8")
        # 显式标记只含展示文案,原样收起(连标点一起,免得手写清单漏标点)。
        for m in MARKER_RE.finditer(raw):
            parts.append(re.sub(r"\s+", "", m.group(1)))
        body = strip_svelte_noise(raw)
        for m in re.finditer(r"<h([123])\b[^>]*>(.*?)</h\1>", body, flags=re.S):
            text = re.sub(r"<[^>]+>", "", m.group(2))  # 内联 span/stencil 标签
            text = re.sub(r"\{[^}]*\}", "", text)  # Svelte 表达式
            text = html.unescape(text)
            parts.append(re.sub(r"\s+", "", text))
    return "".join(parts)


def build_charset(text: str) -> str:
    """展示文案 + 全量可见 ASCII + 常用中文标点。去重后排序。"""
    extra = (
        "、。「」『』（）：；，！？——…·—～￥%°×→"
        "\u00a0\u3000"
    )
    chars = set(text) | set(chr(c) for c in range(0x20, 0x7F)) | set(extra)
    return "".join(sorted(chars))


def download_font_urls(css_url: str) -> dict[int, str]:
    """从 css2 API 拿该字族各字重的源文件地址。"""
    req = urllib.request.Request(css_url, headers={"User-Agent": UA})
    css = urllib.request.urlopen(req, timeout=30).read().decode("utf-8")
    urls: dict[int, str] = {}
    for m in re.finditer(
        r"font-weight:\s*(\d+);.*?src:\s*url\((https://[^)]+)\)", css, flags=re.S
    ):
        urls[int(m.group(1))] = m.group(2)
    return urls


def main() -> None:
    from fontTools.ttLib import TTFont  # noqa: F401  提前 import,缺依赖时 fail fast
    try:
        import brotli  # noqa: F401
    except ImportError as e:  # pragma: no cover
        raise SystemExit("缺 brotli:pip install fonttools brotli") from e

    from fontTools import subset

    text = collect_display_text()
    if not text:
        raise SystemExit("没收集到任何展示文案,检查 PAGES 路径")
    charset = build_charset(text)
    cjk = sum(1 for c in charset if ord(c) > 0x2E00)
    print(f"展示字符集:{len(charset)} 字形(其中 CJK {cjk})")

    OUT_DIR.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory() as td:
        tmp = Path(td)
        for fam in FAMILIES:
            print(f"\n[{fam['name']}] {fam['source']}")
            urls = download_font_urls(fam["css"])
            missing = set(fam["files"]) - set(urls)
            if missing:
                raise SystemExit(
                    f"{fam['source']} 的 css2 响应里没有字重 {sorted(missing)},"
                    "Google Fonts 结构变了?"
                )

            for weight, out_name in fam["files"].items():
                src = tmp / f"{fam['source'].replace(' ', '-')}-{weight}.ttf"
                print(f"  下载 {weight}: {urls[weight]}")
                req = urllib.request.Request(urls[weight], headers={"User-Agent": UA})
                src.write_bytes(urllib.request.urlopen(req, timeout=120).read())

                out = OUT_DIR / out_name
                subset.main(
                    [
                        str(src),
                        f"--text={charset}",
                        "--flavor=woff2",
                        f"--output-file={out}",
                        "--layout-features=*",
                        "--no-hinting",
                        "--desubroutinize",
                        "--drop-tables+=DSIG",
                    ]
                )
                # 校验:子集必须真的覆盖全部文案,缺一个字就是页面上一行「假字」。
                covered = set()
                for t in TTFont(out)["cmap"].tables:
                    covered |= set(t.cmap.keys())
                lack = [c for c in charset if ord(c) not in covered]
                if lack:
                    raise SystemExit(f"{out_name} 缺字形:{lack!r}")
                kb = out.stat().st_size / 1024
                print(f"  → {out.relative_to(ROOT)}({kb:.0f} KB,全部字形已覆盖)")

    print("\n完成。@font-face 与 preload 的文件名没变,无需改动。")


if __name__ == "__main__":
    main()
