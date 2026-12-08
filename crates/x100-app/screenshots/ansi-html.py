"""Turns the escape sequences tmux's capture-pane -e prints into a page of coloured text, for a
headless browser to photograph. Usage: ansi-html.py INPUT OUTPUT"""
import html
import re
import sys

BASIC = ["#1d1f21", "#cc6666", "#b5bd68", "#f0c674", "#81a2be", "#b294bb", "#8abeb7", "#c5c8c6",
         "#969896", "#d54e53", "#b9ca4a", "#e7c547", "#7aa6da", "#c397d8", "#70c0b1", "#eaeaea"]


def palette(n):
    if n < 16:
        return BASIC[n]
    if n < 232:
        n -= 16
        steps = [0, 95, 135, 175, 215, 255]
        return "#%02x%02x%02x" % (steps[n // 36], steps[n // 6 % 6], steps[n % 6])
    v = 8 + (n - 232) * 10
    return "#%02x%02x%02x" % (v, v, v)


def style(state):
    fg, bg = state["fg"], state["bg"]
    if state["reverse"]:
        fg, bg = bg or "#1d1f21", fg or "#c5c8c6"
    css = []
    if fg:
        css.append(f"color:{fg}")
    if bg:
        css.append(f"background:{bg}")
    if state["bold"]:
        css.append("font-weight:bold")
    if state["dim"]:
        css.append("opacity:.6")
    if state["italic"]:
        css.append("font-style:italic")
    if state["underline"]:
        css.append("text-decoration:underline")
    return ";".join(css)


def sgr(state, params):
    i = 0
    params = params or [0]
    while i < len(params):
        p = params[i]
        if p == 0:
            state.update(fg=None, bg=None, bold=False, dim=False, italic=False, underline=False, reverse=False)
        elif p == 1:
            state["bold"] = True
        elif p == 2:
            state["dim"] = True
        elif p == 3:
            state["italic"] = True
        elif p == 4:
            state["underline"] = True
        elif p == 7:
            state["reverse"] = True
        elif p in (22,):
            state["bold"] = state["dim"] = False
        elif p == 27:
            state["reverse"] = False
        elif 30 <= p <= 37:
            state["fg"] = palette(p - 30)
        elif 90 <= p <= 97:
            state["fg"] = palette(p - 90 + 8)
        elif 40 <= p <= 47:
            state["bg"] = palette(p - 40)
        elif 100 <= p <= 107:
            state["bg"] = palette(p - 100 + 8)
        elif p == 39:
            state["fg"] = None
        elif p == 49:
            state["bg"] = None
        elif p in (38, 48) and i + 1 < len(params):
            key = "fg" if p == 38 else "bg"
            if params[i + 1] == 5 and i + 2 < len(params):
                state[key] = palette(params[i + 2])
                i += 2
            elif params[i + 1] == 2 and i + 4 < len(params):
                state[key] = "#%02x%02x%02x" % tuple(params[i + 2 : i + 5])
                i += 4
        i += 1


def main():
    text = open(sys.argv[1], encoding="utf-8").read()
    state = dict(fg=None, bg=None, bold=False, dim=False, italic=False, underline=False, reverse=False)
    out = []
    for piece in re.split(r"(\x1b\[[0-9;:]*m)", text):
        m = re.fullmatch(r"\x1b\[([0-9;:]*)m", piece)
        if m:
            sgr(state, [int(x) for x in re.split(r"[;:]", m.group(1)) if x] )
            continue
        if piece:
            css = style(state)
            out.append(f'<span style="{css}">{html.escape(piece)}</span>' if css else html.escape(piece))
    page = (
        '<!doctype html><meta charset="utf-8"><body style="margin:0;background:#1d1f21">'
        '<pre style="margin:0;padding:12px;color:#c5c8c6;font:15px/1.25 \'DejaVu Sans Mono\',monospace">'
        + "".join(out)
        + "</pre>"
    )
    open(sys.argv[2], "w", encoding="utf-8").write(page)


main()
