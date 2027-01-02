#!/usr/bin/env python3
"""Looks at the guide pages and drawings in a headless Chromium. For people who change them.

    python3 docs/guide-page/shot.py lint [file.svg|page.html ...]      find text that overflows or overlaps
    python3 docs/guide-page/shot.py png <file.svg|page.html> <out.png> [--width=1280] [--theme=paper]

`lint` with no file looks at every drawing and page. `--theme` shows a page in one of the themes. A page taller than 2400 pixels is written
as out-1.png, out-2.png and so on. Set CHROME to the browser when it is not found.
"""
import html
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
FOUND = sorted(Path.home().glob(".cache/ms-playwright/chromium_headless_shell-*/*/chrome-headless-shell"))
CHROME = os.environ.get("CHROME") or (str(FOUND[-1]) if FOUND else "chromium")
LINT = """<script>addEventListener('load',()=>{setTimeout(()=>{const out=[];
const say=(w,t)=>out.push(w+': '+JSON.stringify(t.trim().replace(/\\s+/g,' ').slice(0,60)));
for(const svg of document.querySelectorAll('.art svg,body>svg,#alone svg')){
 const name=svg.getAttribute('aria-label')?.slice(0,40)||'drawing',V=svg.getBoundingClientRect(),k=V.width/(svg.viewBox.baseVal.width||V.width);
 const texts=[...svg.querySelectorAll('text')].filter(t=>t.textContent.trim()&&!t.closest('[data-over]')).map(t=>[t,t.getBoundingClientRect()]);
 const boxes=[...svg.querySelectorAll('rect.box,rect.hot,rect.fill,rect.dash,rect.fillbad')].map(r=>r.getBoundingClientRect());
 for(const[t,b]of texts){const s=t.textContent;
  if(b.left<V.left||b.right>V.right||b.top<V.top||b.bottom>V.bottom)say(name+' | outside the drawing',s);
  const cx=(b.left+b.right)/2,cy=(b.top+b.bottom)/2;
  const own=boxes.filter(r=>cx>r.left&&cx<r.right&&cy>r.top&&cy<r.bottom).sort((a,b)=>a.width*a.height-b.width*b.height)[0];
  if(own&&(b.left<own.left+3*k||b.right>own.right-3*k||b.top<own.top-1||b.bottom>own.bottom+1))say(name+' | wider or taller than its box',s);
  for(const r of boxes)if(r!==own&&b.left<r.right-2&&b.right>r.left+2&&b.top<r.bottom-2&&b.bottom>r.top+2&&!(r.left<=b.left&&r.right>=b.right&&r.top<=b.top+2&&r.bottom>=b.bottom-2))say(name+' | crosses the edge of a box',s);
 }
 for(let i=0;i<texts.length;i++)for(let j=i+1;j<texts.length;j++){const a=texts[i][1],b=texts[j][1];
  if(Math.min(a.right,b.right)-Math.max(a.left,b.left)>2*k&&Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top)>4*k)say(name+' | two texts overlap',texts[i][0].textContent+' / '+texts[j][0].textContent)}
}
const d=document.documentElement;if(!document.getElementById('alone')){const w=innerWidth;for(const e of document.querySelectorAll('main *,header *')){if(e.closest('.art,pre,svg'))continue;const r=e.getBoundingClientRect();if(r.width&&r.right>w+1){say('page | wider than the window',e.tagName+' '+e.textContent);break}}}
const p=document.createElement('pre');p.id='LINT';p.textContent=JSON.stringify({h:d.scrollHeight,out});document.body.append(p)},400)})</script>"""


def chrome(*args):
    return subprocess.run(
        [CHROME, "--headless", "--no-sandbox", "--disable-gpu", "--hide-scrollbars", "--allow-file-access-from-files", *args],
        capture_output=True, text=True, timeout=120,
    ).stdout


def framed(file, extra=""):
    """A copy of the page beside it (a drawing gets a page), with `extra` in its body."""
    text = file.read_text()
    if file.suffix == ".svg":
        text = f'<!DOCTYPE html><meta charset=utf-8><body style="margin:0"><div id="alone">{text}</div></body>'
    theme = next((a[8:] for a in sys.argv if a.startswith("--theme=")), None)
    if theme:
        text = text.replace('<html lang="en">', f'<html lang="en" data-theme="{theme}">')
    made = tempfile.NamedTemporaryFile("w", suffix=".html", prefix=".shot-", dir=file.parent, delete=False)
    made.write(text.replace("</body>", extra + "</body>"))
    made.close()
    return Path(made.name)


def look(file, width):
    copy = framed(file, LINT)
    try:
        dom = chrome(f"--window-size={width},1000", "--virtual-time-budget=3000", "--dump-dom", copy.as_uri())
    finally:
        copy.unlink()
    found = re.search(r'<pre id="LINT">(.*?)</pre>', dom, re.S)
    if not found:
        sys.exit(f"{file}: the browser said nothing. Is {CHROME} there?")
    import json
    return json.loads(html.unescape(found[1]))


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    width = next((int(a[8:]) for a in sys.argv if a.startswith("--width=")), None)
    if args[:1] == ["lint"]:
        files = [Path(a).resolve() for a in args[1:]]
        if not files:
            for guide in ("docs/guide", "examples/terminal-velocity/docs"):
                files += sorted((ROOT / guide).glob("art/*.svg")) + sorted((ROOT / guide).glob("*.html"))
        bad = 0
        for file in files:
            for w in [960] if file.suffix == ".svg" else [1280, 390]:
                for line in look(file, w)["out"]:
                    bad += 1
                    print(f"{file.relative_to(ROOT)} @{w}: {line}")
        print(f"{len(files)} looked at, {bad} found")
        sys.exit(bool(bad))
    if args[:1] == ["png"] and len(args) == 3:
        from PIL import Image

        file, out = Path(args[1]).resolve(), Path(args[2]).resolve()
        width = width or (960 if file.suffix == ".svg" else 1280)
        height = look(file, width)["h"]
        # The housing is fixed to the window, so a tall window shows it once around everything.
        copy = framed(file)
        try:
            chrome(f"--window-size={width},{height}", "--virtual-time-budget=3000", f"--screenshot={out}", copy.as_uri())
        finally:
            copy.unlink()
        if height > 2400:
            whole = Image.open(out)
            for n, top in enumerate(range(0, height, 2300), 1):
                part = out.with_name(f"{out.stem}-{n}.png")
                whole.crop((0, top, whole.width, min(top + 2400, height))).save(part)
                print(part)
            out.unlink()
        else:
            print(out)
        return
    sys.exit(__doc__)


main()
