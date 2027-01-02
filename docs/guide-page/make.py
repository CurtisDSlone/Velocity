#!/usr/bin/env python3
"""Writes each user guide as HTML pages that look like a CRT terminal, from its Markdown.

    python3 docs/guide-page/make.py           write what is not current
    python3 docs/guide-page/make.py --check   write nothing; fail if something is not current
    python3 docs/guide-page/make.py --draft   write, and only name the links that go nowhere

A guide is a directory with a `guide.toml` that names its pages in order. `README.md` is its
front page and becomes `index.html`; `<page>.md` becomes `<page>.html`. Drawings are SVG files
in its `art/`, used as `![what it shows](art/name.svg)`. `<!-- demo: name -->` puts
`demos/name.html` from this directory in the page. Every link between pages is checked.

Nothing but Python 3.12 is needed.
"""
import html
import json
import re
import sys
import tomllib
from pathlib import Path

sys.dont_write_bytecode = True  # logo.py is beside what is committed
from logo import banner

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
GUIDES = ["docs/guide", "examples/terminal-velocity/docs"]
THEMES = tomllib.loads((HERE / "themes.toml").read_text())["theme"]


def colours(theme):
    ground, lift, ink, hot, dim, line, bad = theme["colours"].split()
    return f"--bg:#{ground};--lift:#{lift};--ink:#{ink};--hot:#{hot};--dim:#{dim};--line:#{line};--glow:#{theme['glow']};--bad:#{bad}"


COLOURS = {theme["name"]: colours(theme) for theme in THEMES}


def chooser(tint):
    """A square for each theme, this guide's own chosen. The page's script shows them and keeps the choice."""
    squares = "".join(
        f'<input type="radio" name="theme" value="{theme["name"]}" aria-label="{theme["name"]}" data-name="{theme["name"]}" style="--is:#{theme["swatch"]}"{" checked" if theme["name"] == tint else ""}>'
        for theme in THEMES
    )
    return f'<div class="themes" role="radiogroup" aria-label="Theme" hidden>{squares}</div>'


def escape(s):
    return html.escape(s, quote=False)


def slug(title):
    return re.sub(r"[^\w\- ]", "", title.lower()).replace(" ", "-")


def plain(s):
    return re.sub(r"[`*]|\]\([^)]*\)|\[", "", s)


def together(code):
    """Keeps `#[` and the dashes of an option with what follows them when a line wraps."""
    return re.sub(r"#!?\[|--\w", r'<span class="nb">\g<0></span>', code)


def hang(line):
    indent = min(len(line) - len(line.lstrip(" ")), 12)
    edge = " edge" if re.match(r" *[╭╰]─", line) else ""  # the top or bottom of a box: cut where the page ends, not wrapped
    return f'<span class="w{edge}"{f' style="--n:{indent}"' if indent else ""}>{line}</span>'


def paint(code, lang):
    if lang == "text":
        code = re.sub(r"(?<!\w)(denied:|rejected:|verification=failed)", r'<span class="no">\1</span>', together(escape(code)))
        # A line of its own each, which hangs when it wraps: the rest is not read as a new line.
        return "".join(map(hang, code.splitlines(True)))
    if lang == "markdown":
        return escape(code)  # its `#` is a heading
    comment = r"//[^\n]*" if lang in ("rust", "json") else r"(?:(?<=\s)|^)#(?!#)[^\n]*"
    string = r'"(?:\\.|[^"\\])*"' + ("" if lang == "rust" else r"|'[^'\n]*'")
    out, at = "", 0
    for m in re.finditer(f"(?P<s>{string})|(?P<c>{comment})", code, re.M):
        out += escape(code[at : m.start()]) + f'<span class="{m.lastgroup}">{escape(m[0])}</span>'
        at = m.end()
    return out + escape(code[at:])


class Page:
    def __init__(self, guide, name):
        self.guide, self.name = guide, name
        self.source = guide.dir / f"{name}.md"
        self.out = "index.html" if name == "README" else f"{name}.html"
        self.anchors, self.sections, self.links = set(), [], []
        lines = self.source.read_text().split("\n")
        self.title = next(l[2:] for l in lines if l.startswith("# "))
        start = lines.index("# " + self.title) + 1
        cut = [i for i, l in enumerate(self.unfenced(lines)) if i >= start and l.startswith("## ")] + [len(lines)]
        self.intro = self.blocks(lines[start : cut[0]])
        for a, b in zip(cut, cut[1:]):
            title = lines[a][3:]
            if title == "Contents":
                continue
            self.sections.append((title, self.anchor(title), self.blocks(lines[a + 1 : b]), lines[a + 1 : b]))

    @staticmethod
    def unfenced(lines):
        """The lines with everything inside a code fence blanked, so `#` there is no heading."""
        inside, out = False, []
        for l in lines:
            fence = l.strip().startswith("```")
            out.append("" if inside or fence else l)
            inside ^= fence
        return out

    def fail(self, why):
        sys.exit(f"{self.source.relative_to(ROOT)}: {why}")

    def anchor(self, title):
        name = slug(plain(title))
        if name in self.anchors:
            self.fail(f"two headings are both #{name}")
        self.anchors.add(name)
        return name

    def href(self, target):
        if re.match(r"[a-z]+:", target):
            return target
        path, _, mark = target.partition("#")
        self.links.append((path, mark, target))
        where = (self.source.parent / path).resolve() if path else self.source
        page = self.guide.names.get(where)
        if path and not page and self.guide.source and not where.is_relative_to(self.guide.dir):
            path = f"{self.guide.source}/{where.relative_to(ROOT)}"
        if page and path:
            path = path[: -len(where.name)] + ("index.html" if page == "README" else page + ".html")
        return path + ("#" + mark if mark else "")

    def inline(self, s):
        codes = []

        def keep(m):
            code = m[2].strip() if len(m[1]) > 1 else m[2]
            short = " class=nb" if len(code) < 15 and " " not in code else ""  # a word, never cut in a narrow column
            codes.append(f"<code{short}>{escape(code) if short else together(escape(code))}</code>")
            return f"\0{len(codes)-1}\0"

        s = escape(re.sub(r"(?<!`)(`+)(?!`)(.+?)(?<!`)\1(?!`)", keep, s))
        s = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", lambda m: f'<a href="{html.escape(self.href(html.unescape(m[2])))}">{m[1]}</a>', s)
        s = re.sub(r"\*\*(.+?)\*\*", r"<b>\1</b>", s)
        s = re.sub(r"(?<!\*)\*([^*]+)\*(?!\*)", r"<em>\1</em>", s)
        return re.sub("\0(\\d+)\0", lambda m: codes[int(m[1])], s)

    def narrow(self, cell):
        """A long name in a table's cell breaks after its `/` and `_`, not in the middle of a word."""
        return re.sub(r"(?<=<code>)[^<\s]{20,}(?=</code>)", lambda m: re.sub(r"(?<=[\w>.~])([/_]+)(?=\w)", r"\1<wbr>", m[0]), cell)

    def figure(self, alt, path, caption):
        file = self.source.parent / path
        if not file.exists():
            self.fail(f"no drawing {path}")
        self.guide.used.add(file)
        art = re.sub(r"<style data-kit>.*?</style>\n?", "", file.read_text(), flags=re.S).strip()
        art = re.sub(r"<\?xml.*?\?>\s*", "", art)
        under = f"<figcaption>{self.inline(caption)}</figcaption>" if caption else ""
        kind = "art cover" if file.name.startswith("cover-") else "art"
        return f'<figure><div class="{kind}" tabindex="0" role="group" aria-label="{html.escape(alt)}">{art}</div>{under}</figure>'

    def blocks(self, lines):
        out, i = [], 0
        while i < len(lines):
            l = lines[i]
            if not l.strip():
                i += 1
            elif m := re.match(r"<!-- demo: ([\w-]+) -->", l):
                demo = HERE / "demos" / f"{m[1]}.html"
                if not demo.exists():
                    self.fail(f"no demo {m[1]}")
                out.append(f'<div class="demo" id="demo-{m[1]}">\n{demo.read_text()}</div>')
                i += 1
            elif l.startswith("<!--"):
                while "-->" not in lines[i]:
                    i += 1
                i += 1
            elif l.startswith("```"):
                lang = l[3:].strip()
                if not lang:
                    self.fail(f"a code block with no language: {lines[i+1]!r}")
                end = next(j for j in range(i + 1, len(lines)) if lines[j].startswith("```"))
                code = "\n".join(lines[i + 1 : end])
                i = end + 1
                name, kind = ("", " class=t") if lang == "text" else (lang, " tabindex=0")
                out.append(f'<div class="code"><div class="bar"><span>{name}</span><button type="button">Copy</button></div><pre{kind}><code>{paint(code, lang)}</code></pre></div>')
            elif l.startswith("|"):
                rows = []
                while i < len(lines) and lines[i].startswith("|"):
                    rows.append([c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", lines[i].strip()[1:-1])])
                    i += 1
                head = rows[0]
                for row in rows:
                    if len(row) != len(head):
                        self.fail(f"a table row with {len(row)} cells under {len(head)} headings: {row}")
                out.append(
                    "<table><thead><tr>" + "".join(f'<th scope="col">{self.inline(c)}</th>' for c in head) + "</tr></thead><tbody>"
                    + "".join("<tr>" + "".join(f'<td data-l="{html.escape(plain(a).rstrip(": "))}">{self.narrow(self.inline(c))}</td>' for a, c in zip(head, row)) + "</tr>" for row in rows[2:])
                    + "</tbody></table>"
                )
            elif l.startswith("### "):
                out.append(f'<h3 id="{self.anchor(l[4:])}">{self.inline(l[4:])}</h3>')
                i += 1
            elif l.startswith("#"):
                self.fail(f"only ##  and ### headings below the title: {l!r}")
            elif l.startswith(">"):
                quote = []
                while i < len(lines) and lines[i].startswith(">"):
                    quote.append(re.sub(r"^> ?", "", lines[i]))
                    i += 1
                kind = re.match(r"\*\*([A-Za-z]+)", quote[0])
                kind = kind[1].lower() if kind else "note"
                out.append(f'<aside class="{kind}">' + "\n".join(self.blocks(quote)) + "</aside>")
            elif m := re.match(r"!\[([^\]]*)\]\(([^)]+\.svg)\)\s*$", l):
                i += 1
                caption = []
                if i < len(lines) and lines[i].startswith("*"):
                    while i < len(lines) and lines[i].strip():
                        caption.append(lines[i])
                        i += 1
                out.append(self.figure(m[1], m[2], " ".join(caption).strip("*")))
            elif m := re.match(r"(- |\d+\. )", l):
                ordered, items = m[1] != "- ", []
                while i < len(lines):
                    m = re.match(r"(\d+\. )" if ordered else r"(- )", lines[i])
                    if m:
                        items.append([lines[i][len(m[1]) :]])
                        i += 1
                    elif lines[i].startswith("  "):
                        items[-1].append(lines[i])
                        i += 1
                    elif not lines[i].strip() and i + 1 < len(lines) and (lines[i + 1].startswith("  ") or re.match(r"\d+\. " if ordered else r"- ", lines[i + 1])):
                        items[-1].append("")
                        i += 1
                    else:
                        break
                made = []
                for first, *rest in items:
                    pad = min((len(x) - len(x.lstrip()) for x in rest if x.strip()), default=0)
                    inner = self.blocks([first] + [x[pad:] for x in rest])
                    if inner and inner[0].startswith("<p>"):
                        inner[0] = inner[0][3:-4]
                    made.append("<li>" + "\n".join(inner) + "</li>")
                tag = "ol" if ordered else "ul"
                out.append(f"<{tag}>" + "".join(made) + f"</{tag}>")
            else:
                p = [l]
                i += 1
                while i < len(lines) and lines[i].strip() and not re.match(r"```|\||#|- |>|<!--|!\[", lines[i]):
                    p.append(lines[i])
                    i += 1
                s = " ".join(x.strip() for x in p)
                more = " class=more" if s.startswith("*More:") else ""
                out.append(f"<p{more}>{self.inline(s)}</p>")
        return out

    def html(self):
        g = self.guide
        front = self.name == "README"
        nav = ""
        for part, pages in g.parts:
            nav += f"<h3>{escape(part)}</h3><ol>"
            for p in pages:
                here = p is self
                nav += f'<li><a href="{p.out}"{" aria-current=page" if here else ""}>{self.inline(p.title)}</a>'
                if here and self.sections:
                    nav += "<ol>" + "".join(f'<li><a href="#{a}">{self.inline(t)}</a></li>' for t, a, _, _ in self.sections) + "</ol>"
                nav += "</li>"
            nav += "</ol>"
        at = g.pages.index(self)
        before = g.pages[at - 1] if at else None
        after = g.pages[at + 1] if at + 1 < len(g.pages) else None
        turn = '<div class="turn">' + (f'<a rel="prev" href="{before.out}"><small>Before</small>{escape(plain(before.title))}</a>' if before else "<span></span>")
        turn += (f'<a rel="next" href="{after.out}"><small>Next</small>{escape(plain(after.title))}</a>' if after else "<span></span>") + "</div>"
        body = "\n".join(f'<section id="{a}">\n<h2>{self.inline(t)}</h2>\n' + "\n".join(c) + "\n</section>" for t, a, c, _ in self.sections)
        if front:
            top = f'<h1 aria-label="{escape(self.title)}">{banner(g.banner)}User guide<i></i></h1>'
        else:
            part = next(name for name, pages in g.parts if self in pages)
            top = f'<a class="home" href="index.html" aria-label="{escape(g.title)}">{banner(g.banner)}</a><p class="part">{escape(part)}</p><h1>{self.inline(self.title)}<i></i></h1>'
        title = escape(plain(self.title)) + ("" if front else " - " + escape(g.title))
        return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title}</title>
<meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="guide.css">
<script>try{{const t=localStorage.getItem('guide-theme');if(t)document.documentElement.dataset.theme=t}}catch{{}}</script>
</head>
<body{' class="front"' if front else ""}>
{chooser(g.tint)}
<div class="wrap">
<header id="top">
{top}
{chr(10).join(self.intro)}
</header>
<div class="cols">
<nav aria-label="Guide"><label>Search<input type="search" placeholder="type / to search" autocomplete="off"></label><div class="found" hidden></div><div class="tree">{nav}</div></nav>
<main>
{body}
{turn}
</main>
</div>
</div>
<div class="glass"></div>
<footer><span id="at">{escape(plain(self.title))}</span><span id="pc"></span><a href="#top">Top</a></footer>
<script src="search.js"></script>
<script src="guide.js"></script>
</body>
</html>
"""

    def words(self):
        """What the search box looks through: each section's title and its text."""
        rows = [[self.out, plain(self.title), "", " ".join(re.sub("<[^>]+>", " ", " ".join(x for x in self.intro if not x.startswith("<figure"))).split())[:400]]]
        for title, anchor, _, lines in self.sections:
            text = " ".join(l for l in lines if not l.startswith(("![", "<!--", "```")))
            rows.append([f"{self.out}#{anchor}", plain(self.title), plain(title), " ".join(plain(text).replace("|", " ").split())])
        return rows


class Guide:
    def __init__(self, directory):
        self.dir = ROOT / directory
        about = tomllib.loads((self.dir / "guide.toml").read_text())
        self.title, self.tint, self.banner = about["title"], about["tint"], about["banner"]
        if self.tint not in COLOURS:
            sys.exit(f"{directory}/guide.toml: no theme {self.tint} in themes.toml")
        self.source = about.get("source")
        names = [name for part in about["part"] for name in part["pages"]]
        self.names = {(self.dir / f"{name}.md").resolve(): name for name in names}
        self.used = set()
        for path in self.dir.glob("*.md"):
            if path.resolve() not in self.names:
                sys.exit(f"{path.relative_to(ROOT)} is in no part of guide.toml")
        self.parts = [(part["name"], [Page(self, name) for name in part["pages"]]) for part in about["part"]]
        self.pages = [page for _, pages in self.parts for page in pages]
        self.check()

    def check(self):
        anchors = {page.source.resolve(): page.anchors for page in self.pages}
        wrong = []
        for page in self.pages:
            for path, mark, target in page.links:
                where = (page.source.parent / path).resolve() if path else page.source.resolve()
                if not where.exists():
                    wrong.append(f"{page.source.relative_to(ROOT)}: nothing at {target}")
                elif mark and where in anchors and mark not in anchors[where]:
                    wrong.append(f"{page.source.relative_to(ROOT)}: no heading for {target}")
        for art in (self.dir / "art").glob("*.svg"):
            if art not in self.used:
                wrong.append(f"{art.relative_to(ROOT)} is in no page")
        if wrong and "--draft" in sys.argv[1:]:
            print("\n".join(wrong))
        elif wrong:
            sys.exit("\n".join(wrong))

    def files(self):
        kit = (HERE / "kit.css").read_text()
        # The guide's own theme first, so a page with no choice made, or no script, has one.
        tints = f":root{{--bez:clamp(8px,1.8vw,24px);color-scheme:dark;--case:#2c2b27;--rim:#0b0b09;--shade:#000a;--scan:#0003;{COLOURS[self.tint]}}}\n"
        for theme in THEMES:
            light = ";color-scheme:light;--case:#d9d3c3;--rim:#a79f8b;--shade:#4a3f2a22;--scan:#00000008;--edge:var(--dim)" if theme.get("light") else ""
            tints += f"[data-theme={theme['name']}]{{{COLOURS[theme['name']]}{light}}}\n"
        yield self.dir / "guide.css", tints + (HERE / "page.css").read_text() + kit
        yield self.dir / "guide.js", (HERE / "page.js").read_text()
        rows = [row for page in self.pages for row in page.words()]
        yield self.dir / "search.js", "window.GUIDE=[\n" + ",\n".join(json.dumps(row, ensure_ascii=False) for row in rows) + "\n];\n"
        for page in self.pages:
            yield self.dir / page.out, page.html()
        # A drawing opened by itself, or shown by a Markdown viewer, brings its own style.
        alone = f"<style data-kit>\nsvg{{{COLOURS[self.tint]};background:var(--bg)}}\n{kit}</style>"
        for art in sorted(self.used):
            text = art.read_text()
            made = re.sub(r"<style data-kit>.*?</style>", lambda _: alone, text, count=1, flags=re.S)
            if "<style data-kit>" not in text:
                sys.exit(f"{art.relative_to(ROOT)} has no <style data-kit></style>")
            yield art, made


if __name__ == "__main__":
    only = [a for a in sys.argv[1:] if not a.startswith("--")]
    stale = []
    for directory in GUIDES:
        if only and directory not in only:
            continue
        if not (ROOT / directory / "guide.toml").exists():
            continue  # the public repository has the first alone
        guide = Guide(directory)
        made = dict(guide.files())
        for target, text in made.items():
            if target.exists() and target.read_text() == text:
                continue
            if "--check" in sys.argv[1:]:
                stale.append(str(target.relative_to(ROOT)))
            else:
                target.write_text(text)
                print("wrote", target.relative_to(ROOT))
        for left in guide.dir.glob("*.html"):
            if left not in made:
                stale.append(f"{left.relative_to(ROOT)} (no page makes it: delete it)")
    if stale:
        sys.exit("not current: " + ", ".join(stale) + ". Run python3 docs/guide-page/make.py")
