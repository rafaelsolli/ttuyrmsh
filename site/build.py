#!/usr/bin/env python3
"""Builds the site (https://rafaelsolli.github.io/ttuyrmsh/) into a folder:
English at the root, Portuguese in pt/. No dependencies.

    python3 -I site/build.py [out]      # out: site/_site
    python3 -m http.server -d site/_site

pages/<name>.html is a page's body, both languages in one: [[English||Português]].
Its first two lines are the title and the description. Also:
  {{shot name|alt}}  img/name-<lang>.webp (or img/name.webp), with its size
  {{icon name}}      a Phosphor icon, from the app's own icons.svg
  {{dl file}}        the latest release's file
"""
import html, os, re, shutil, struct, sys

HERE = os.path.dirname(os.path.abspath(__file__))
UI = os.path.join(HERE, "..", "crates", "ttuyrmsh-gui")
SITE = "https://rafaelsolli.github.io/ttuyrmsh/"
REPO = "https://github.com/rafaelsolli/ttuyrmsh"
NAV = [("app", "The app", "O app"), ("calls", "Calls", "Chamadas"), ("ai", "Claude and agents", "Claude e agentes"),
       ("terminal", "Terminal", "Terminal"), ("help", "Help", "Ajuda")]
ICONS = dict(re.findall(r'<symbol id="([^"]+)"[^>]*>(.*?)</symbol>', open(f"{UI}/ui/icons.svg").read(), re.S))


def size(path):
    b = open(path, "rb").read(30)
    kind = b[12:16]
    if kind == b"VP8 ":
        w, h = struct.unpack("<HH", b[26:30])
        return w & 0x3FFF, h & 0x3FFF
    if kind == b"VP8L":
        n = int.from_bytes(b[21:25], "little")
        return (n & 0x3FFF) + 1, (n >> 14 & 0x3FFF) + 1
    return int.from_bytes(b[24:27], "little") + 1, int.from_bytes(b[27:30], "little") + 1


def page(name, lang, src):
    up = "../" if lang == "pt" else ""
    first = [True]

    def shot(m):
        n, _, alt = m[1].partition("|")
        f = f"{n}-{lang}.webp" if os.path.exists(f"{HERE}/img/{n}-{lang}.webp") else f"{n}.webp"
        w, h = size(f"{HERE}/img/{f}")
        lazy = "" if first[0] else ' loading="lazy"'
        first[0] = False
        return f'<img src="{up}img/{f}" width="{w}" height="{h}" alt="{html.escape(alt, quote=True)}"{lazy}>'

    def said(s):
        s = re.sub(r"\[\[(.*?)\|\|(.*?)\]\]", lambda m: m[2 if lang == "pt" else 1], s, flags=re.S)
        s = re.sub(r"\{\{shot (.*?)\}\}", shot, s, flags=re.S)
        s = re.sub(r"\{\{icon (.*?)\}\}", lambda m: f'<svg class="ico" viewBox="0 0 256 256" aria-hidden="true">{ICONS[m[1]]}</svg>', s)
        s = re.sub(r"\{\{dl (.*?)\}\}", rf"{REPO}/releases/latest/download/\1", s)
        return s.replace("{{repo}}", REPO).replace("{{up}}", up)

    title, desc, body = src.split("\n", 2)
    title, desc = said(title), said(desc)
    here = "" if name == "index" else f"{name}.html"
    links = "".join(f'<a href="{n}.html"{" aria-current=page" if n == name else ""}>{pt if lang == "pt" else en}</a>' for n, en, pt in NAV)
    other = ("pt", "Português") if lang == "en" else ("en", "English")
    other_url = ("pt/" if lang == "en" else "../") + here
    dl = "Baixar" if lang == "pt" else "Download"
    foot = said("""<div><b>ttuyrmsh</b><p>[[Free and open source (MIT). Not made by Microsoft, nor linked to it.||Livre e de código aberto (MIT). Não é feito pela Microsoft nem tem vínculo com ela.]]</p></div>
<nav aria-label="[[All pages||Todas as páginas]]"><a href="download.html">[[Download||Baixar]]</a>""") + links + f'</nav><nav aria-label="GitHub"><a href="{REPO}">GitHub</a><a href="{REPO}/releases">' + said("[[What's new||Novidades]]") + f'</a><a href="{REPO}/issues">' + said("[[Report a problem||Avisar de um problema]]") + "</a></nav>"
    return f"""<!DOCTYPE html>
<html lang="{'pt-BR' if lang == 'pt' else 'en'}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<meta name="description" content="{html.escape(desc, quote=True)}">
<meta property="og:title" content="{html.escape(title, quote=True)}">
<meta property="og:description" content="{html.escape(desc, quote=True)}">
<meta property="og:image" content="{SITE}img/desk-{lang}.webp">
<link rel="canonical" href="{SITE}{'pt/' if lang == 'pt' else ''}{here}">
<link rel="alternate" hreflang="en" href="{SITE}{here}">
<link rel="alternate" hreflang="pt" href="{SITE}pt/{here}">
<link rel="icon" href="{up}logo.svg" type="image/svg+xml">
<link rel="preload" href="{up}fonts/figtree.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="{up}site.css">
<script src="{up}lang.js"></script>
</head>
<body class="p-{name}">
<a class="skip" href="#main">{'Ir para o conteúdo' if lang == 'pt' else 'Skip to content'}</a>
<header class="top"><div class="in">
<a class="brand" href="./"><img src="{up}logo.svg" alt="" width="32" height="32">ttuyrmsh</a>
<nav aria-label="{'Páginas' if lang == 'pt' else 'Pages'}">{links}</nav>
<a class="lang" href="{other_url}" data-lang="{other[0]}" hreflang="{other[0]}">{other[1]}</a>
<a class="btn small" href="download.html">{dl}</a>
</div></header>
<main id="main">
{said(body)}
</main>
<footer><div class="in">{foot}</div></footer>
<script src="{up}site.js"></script>
</body>
</html>
"""


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else f"{HERE}/_site"
    os.makedirs(f"{out}/pt", exist_ok=True)
    for d in ("img", "fonts"):
        shutil.copytree(f"{HERE}/{d}", f"{out}/{d}", dirs_exist_ok=True)
    for f in ("site.css", "site.js", "lang.js"):
        shutil.copy(f"{HERE}/{f}", out)
    shutil.copy(f"{UI}/icons/icon.svg", f"{out}/logo.svg")
    pages = {}
    for f in sorted(os.listdir(f"{HERE}/pages")):
        src = open(f"{HERE}/pages/{f}").read()
        for lang in ("en", "pt"):
            path = ("pt/" if lang == "pt" else "") + f
            pages[path] = page(f[:-5], lang, src)
            open(f"{out}/{path}", "w").write(pages[path])
    # nothing left unsaid, and every link within the site goes somewhere
    bad = []
    for path, text in pages.items():
        bad += [f"{path}: {x}" for x in re.findall(r"\[\[|\]\]|\{\{|\}\}", text)]
        ids = set(re.findall(r'\bid="([^"]+)"', text))
        for u in re.findall(r'(?:href|src)="([^":]*)"', text):
            u, _, at = u.partition("#")
            to = os.path.normpath(os.path.join(os.path.dirname(path), u + "index.html" if u.endswith("/") else u or os.path.basename(path)))
            if not os.path.exists(f"{out}/{to}"):
                bad.append(f"{path}: no {u}")
            elif at and at not in (ids if to == path else set(re.findall(r'\bid="([^"]+)"', pages[to]))):
                bad.append(f"{path}: no #{at} in {to}")
    if bad:
        sys.exit("\n".join(bad))
    print(f"{len(pages)} pages in {out}")


if __name__ == "__main__":
    main()
