# Writing the guides

Two guides use this directory: [Velocity](../guide/README.md)'s, and Terminal Velocity's where that
is checked out at `examples/terminal-velocity/`. Each is a directory of Markdown pages, read on their own or as the HTML that `make.py` writes beside them.

```sh
python3 docs/guide-page/make.py          # write the HTML
python3 docs/guide-page/make.py --check  # is it current, and does every link go somewhere?
python3 docs/guide-page/shot.py lint     # does any text overflow or overlap? needs Chromium
python3 docs/guide-page/shot.py png docs/guide/monitor.html /tmp/monitor.png
```

## Pages

- `guide.toml` lists the pages in order. A page not listed there is an error.
- `source` in it is where the repository can be read on the web. A link to a file that is not a page of
  the guide goes there in the HTML, so that it works wherever the HTML is served from. In the Markdown
  it stays relative.
- One `# title`, then `##` and `###`. Every code block names its language; use `text` for
  program output, `sh` for commands.
- Lists may hold paragraphs, code and lists, indented as GitHub wants them (three spaces under
  `1.`, two under `-`). Tables, quotes, `**bold**`, `*em*`, `code` and links are read. Other
  Markdown is not.
- A quote that starts with `**Warning:**`, `**Note:**`, `**Try it:**` or `**Agent:**` is set
  apart. Use one where missing it costs the reader something.
- A page's last line may be `*More: [..](..)*`.
- The name at the top of each page is `banner` in `guide.toml`, drawn by `logo.py`. Terminal
  Velocity's logo is the same drawing: after a change to `logo.py` also run
  its `src/logo/make.py`, before `make.py`.

## Themes

`themes.toml` holds the themes, each colour by what it is for. `tint` in a `guide.toml` names the one
that guide has until a reader picks another from the squares at the top right, which stay there as the
page scrolls. `swatch` is a theme's square. The browser keeps the choice, for both guides where it lets
files share one.

Terminal Velocity has the same list in its `src/themes.rs`, and its tests fail when the two differ. So add or change a theme in both, keep every text at 4.5:1 or more against its
ground, and look at a page and a drawing in it:

```sh
python3 docs/guide-page/shot.py png docs/guide/monitor.html /tmp/monitor.png --theme=paper
```

## Words

- Write for a reader who has not seen the code or its history. Say what a thing is for before
  how it works, and define a term where it first appears.
- Show a real command and what it really printed. Run it; do not write output from memory.
- Plain words, short sentences, present tense, "you". No selling, no "simply" or "just".
- Say what is not covered. A pass does not prove a production binding works; Terminal Velocity
  is not a sandbox.
- Link to another page rather than say its content again. One page owns each fact.

## Drawings

An SVG in the guide's `art/`, used as:

```text
![What the drawing shows, in a sentence](art/name.svg)
*A caption that says what to notice.*
```

- Start with `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 H" role="img"
  aria-label="...">` and a `<style data-kit></style>`, which `make.py` fills from `kit.css`.
  Use the kit's classes and the variables `--bg --lift --ink --hot --dim --line --bad --glow`,
  never a fixed colour, so a drawing fits every theme, the light ones too.
- Prefix every `id` with the drawing's name: several drawings share a page. A `<style>` of the
  drawing's own goes second and only names such ids or prefixed classes.
- Text is 15 px monospace, 9.03 px a character (13 px and 7.83 with class `s`). Nothing under 13.
- The still picture must make sense by itself. Motion shows order or flow, and stops for a
  reader who asked for less motion (`animateMotion`, and the classes `flow` and `blink`, do).
- `shot.py lint` must be clean, and look at the picture too: it does not see a line through text.

## Demos

`<!-- demo: name -->` puts `demos/name.html` in the page: markup, a `<style>` and a `<script>`
that touch only `#demo-name`. It must work from a file with no network, by keyboard, and the
text around it must be complete without it, because a Markdown viewer shows nothing there.
