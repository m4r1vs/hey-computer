#!/usr/bin/env python3
"""Puts the labels of labels.py on the screenshots of capture.py: one page to open in a browser.

Fails if a label no longer finds its element, or no longer finds its source.
"""

import html
import json
import re
from pathlib import Path

from labels import ELEMENTS, VIEWS

HERE = Path(__file__).parent
OUT = HERE.parent / "captures" / "design-reference"
SOURCES = HERE.parent / "app/src/main/java"
WIDTH, HEIGHT = 1440 / 3.5, 3120 / 3.5
MARGIN = 40  # Beside the screen, where labels may stand.
BADGE_HEIGHT = 16


class Missing(Exception):
    pass


class Box:
    """An element: a rectangle in dp, and its place in the tree if it has one."""

    def __init__(self, tree, rect, node=None):
        self.tree, self.rect, self.node = tree, rect, node

    def of(self, node):
        return Box(self.tree, node["dp"], node)

    def up(self, levels=1):
        node = self.node
        for _ in range(levels):
            node = self.tree.by_id[node["parent"]]
        return self.of(node)

    def next(self, count=1):
        siblings = self.tree.children(self.node["parent"])
        at = [sibling["id"] for sibling in siblings].index(self.node["id"]) + count
        if at >= len(siblings):
            raise Missing("no such sibling")
        return self.of(siblings[at])

    def child(self):
        return self.of(next(node for node in self.tree.children(self.node["id"]) if node["click"]))

    def button(self):
        node = self.node
        while not node["click"]:
            node = self.tree.by_id[node["parent"]]
        return self.of(node)

    def box(self):
        """The nearest element around it that is clearly larger."""
        node = self.node
        while node["dp"][2] < self.rect[2] + 20:
            node = self.tree.by_id[node["parent"]]
        return self.of(node)

    def inside(self, *labels):
        below = self.tree.below(self.node["id"])
        return self.tree.first(*labels, nodes=below)

    def to(self, other):
        (x, y, w, h), (x2, y2, w2, h2) = self.rect, other.rect
        left, top = min(x, x2), min(y, y2)
        return Box(self.tree, [left, top, max(x + w, x2 + w2) - left, max(y + h, y2 + h2) - top], self.node)

    def widen(self, by):
        x, y, w, h = self.rect
        return Box(self.tree, [x - by, y, w + by, h], self.node)

    def as_card(self, padding):
        """The card around it, which is not reported: as wide as the answer."""
        x, _, w, _ = self.tree("Heading 1").rect
        return Box(self.tree, [x, self.rect[1] - padding, w, self.rect[3] + 2 * padding], self.node)

    # Icons without a description are not reported: their place follows from the text beside them.
    def icon_left(self, size, gap, top=False):
        x, y, _, h = self.rect
        # Beside a title with a status line below it, the icon is centered on both.
        row = self.tree.row(self) if not top else self.rect
        return Box(self.tree, [x - gap - size, y if top else row[1] + (row[3] - size) / 2, size, size])

    def icon_above(self, size, gap):
        x, y, w, _ = self.rect
        return Box(self.tree, [x + (w - size) / 2, y - gap - size, size, size])

    def with_icon(self, size, gap):
        return self.to(self.icon_left(size, gap))


class Tree:
    """The elements on top: those of the dialog or the card, not of what is below it."""

    def __init__(self, nodes):
        self.by_id = {node["id"]: node for node in nodes}
        self.all = nodes
        roots = self.children(-1)
        top = roots[-1]
        if len(roots) == 1:
            layers = [
                layer
                for child in self.children(top["id"])
                for layer in self.children(child["id"])
                if layer["dp"][2] >= WIDTH - 1 and layer["dp"][3] >= HEIGHT - 1
            ]
            top = layers[-1] if len(layers) > 1 else top
        self.top = top
        self.nodes = self.below(top["id"])

    def children(self, parent):
        return [node for node in self.all if node["parent"] == parent]

    def below(self, node_id):
        found = [self.by_id[node_id]]
        for child in self.children(node_id):
            found += self.below(child["id"])
        return found

    def matching(self, label, nodes=None):
        key = "desc" if label.startswith("@") else "text"
        pattern = re.escape(label.removeprefix("@")).replace(r"\*", ".*")
        return [node for node in nodes or self.nodes if re.fullmatch(pattern, node[key], re.DOTALL)]

    def first(self, *labels, nodes=None):
        for label in labels:
            if found := self.matching(label, nodes):
                return Box(self, found[0]["dp"], found[0])
        raise Missing(" / ".join(labels))

    __call__ = first

    def any(self, *labels):
        """Also outside of what is on top: the input bar belongs to the list and the thread."""
        return self.first(*labels, nodes=self.all)

    def composer(self):
        """The input bar around its button, whatever that does right now."""
        labels = ("@Dictate", "@Send", "@Queue follow-up", "@Send answer", "@Stop", "@Stop dictating", "@Stop listening and send")
        return self.any(*labels).button().up(2)

    def last(self, label):
        found = self.matching(label)
        if not found:
            raise Missing(label)
        return Box(self, found[-1]["dp"], found[-1])

    def span(self, start, end):
        """From the one to the other, which may be missing."""
        found = self.first(start)
        return found.to(self.first(end)) if self.matching(end) else found

    def where(self, test, index=0):
        found = [node for node in self.nodes if test(node)]
        if not found:
            raise Missing("no such element")
        return Box(self, found[index]["dp"], found[index])

    def progress(self):
        return self.where(lambda node: node["progress"])

    def edit(self, index=0):
        return self.where(lambda node: node["edit"], index)

    def last_edit(self):
        return self.edit(-1)

    def root(self):
        return Box(self, self.top["dp"], self.top)

    def handle(self):
        return self.where(lambda node: [round(size) for size in node["dp"][2:]] == [32, 4])

    def card(self):
        return self.handle().up()

    def badge(self):
        """The topmost: others have the same words."""
        labels = ("Connected*", "Connecting*", "Revoked", "Error", "Offline")
        found = [Box(self, node["dp"], node).up() for label in labels for node in self.matching(label)]
        return min((box for box in found if box.rect[3] < 30), key=lambda box: box.rect[1])

    def message(self):
        return self.first(
            "Network error", "Device revoked", "Set up Hey Computer", "Microphone permission*",
            "10-minute timer set", "Couldn't complete action",
        )

    def row(self, box):
        """The text and, if one is right below it, its status line."""
        x, y, w, h = box.rect
        for node in self.nodes:
            nx, ny, _, nh = node["dp"]
            if node["text"] and abs(nx - x) < 1 and 0 <= ny - (y + h) < 3:
                return [x, y, w, ny + nh - y]
        return box.rect

    def drawn(self):
        """What a label should not cover."""
        return [node["dp"] for node in self.nodes if node["text"] or node["desc"] or node["progress"]]


def overlap(a, b):
    width = min(a[0] + a[2], b[0] + b[2]) - max(a[0], b[0])
    height = min(a[1] + a[3], b[1] + b[3]) - max(a[1], b[1])
    return max(width, 0) * max(height, 0)


def place(boxes, drawn, height):
    """A corner for each label where it covers neither text nor another label."""
    placed = {}
    for name, (x, y, w, h) in sorted(boxes.items(), key=lambda item: item[1][2] * item[1][3]):
        bw, bh = 8 + 7 * len(name), BADGE_HEIGHT
        middle = y + (h - bh) / 2
        candidates = [
            (x, y - bh), (x - bw, y), (x + w, y), (x - bw, middle), (x + w, middle), (x + w - bw, y - bh),
            (x, y + h), (x + w - bw, y + h), (x - bw, y + h - bh), (x + w, y + h - bh),
            (x, y), (x + w - bw, y), (x, y + h - bh), (x + w - bw, y + h - bh), (x + (w - bw) / 2, y - bh),
            (x + (w - bw) / 2, y + h),
        ]

        def cost(at):
            rect = (*at[1], bw, bh)
            hidden = sum(overlap(rect, other) for other in drawn)
            clash = sum(overlap((rect[0] - 1, rect[1] - 1, bw + 2, bh + 2), other) for other in placed.values())
            # Another element's outline through a label is only a little worse.
            edges = sum(5 for other in boxes.values() if 0 < overlap(rect, other) < bw * bh)
            outside = rect[0] < -MARGIN or rect[0] + bw > WIDTH + MARGIN or rect[1] < 0 or rect[1] + bh > height
            return hidden + 20 * clash + edges + 10_000 * outside + at[0]

        placed[name] = (*min(enumerate(candidates), key=cost)[1], bw, bh)
    return placed


def source_line(source):
    if source.endswith(".xml"):
        return source
    file, function = source.split(":")
    path = next(SOURCES.rglob(f"{file}.kt"))
    for number, line in enumerate(path.read_text().splitlines(), 1):
        if re.search(rf"fun (\w+\.)?{function}\(", line):
            return f"{path.name}:{number}"
    raise SystemExit(f"{source} is gone")


def boxes_of(view, wanted):
    data = OUT / "shots" / f"{view}.json"
    given = OUT / "shots" / f"{view}.boxes.json"
    if given.exists():
        found = json.loads(given.read_text())
        return found["boxes"], found["drawn"], found["height"]
    nodes = json.loads(data.read_text())
    tree = Tree(nodes)
    boxes = {}
    for item in wanted.split():
        name, _, label = item.partition("=")
        try:
            boxes[name] = (tree(label.replace("_", " ")) if label else ELEMENTS[name][3](tree)).rect
        except (Missing, KeyError, IndexError) as error:
            raise SystemExit(f"{view}: {name} ({ELEMENTS[name][0]}) not found: {error}")
    return boxes, tree.drawn(), max(HEIGHT, max(node["dp"][3] for node in tree.children(-1)))


def style(rect, height):
    x, y, w, h = rect
    x, y, right, bottom = max(x, 0), max(y, 0), min(x + w, WIDTH), min(y + h, height)
    return f"left:{x:.1f}px;top:{y:.1f}px;width:{right - x:.1f}px;height:{bottom - y:.1f}px"


def figure(view, title, note, wanted):
    boxes, drawn, height = boxes_of(view, wanted) if wanted else ({}, [], HEIGHT)
    icons = [rect for rect in boxes.values() if max(rect[2:]) <= 32]
    badges = place(boxes, drawn + icons, height)
    marks = "".join(
        f'<i class="box" data-id="{name}" style="{style(rect, height)}"></i>'
        for name, rect in sorted(boxes.items(), key=lambda item: -item[1][2] * item[1][3])
    ) + "".join(
        f'<b data-id="{name}" style="left:{x:.1f}px;top:{y:.1f}px;width:{w}px">{name}</b>'
        for name, (x, y, w, _) in badges.items()
    )
    rows = "".join(
        f'<li data-id="{name}" tabindex="0"><b>{name}</b><div><strong>{html.escape(ELEMENTS[name][0])}</strong>'
        f"<span>{html.escape(ELEMENTS[name][2])}</span>"
        f"<small>{rect[2]:.0f} × {rect[3]:.0f} dp · {source_line(ELEMENTS[name][1])}</small></div></li>"
        for name, rect in boxes.items()
    )
    images = "".join(
        f'<img class="{mode}" loading="lazy" alt="" src="shots/{view}.{mode}.webp">' for mode in ("light", "dark")
    )
    return (
        f'<section id="{view}"><h3>{html.escape(title)} <code>{view}</code>'
        f' <button class="about">Note on this view</button></h3><p>{html.escape(note)}</p>'
        f'<div class="view"><div class="screen" style="height:{height:.0f}px">{images}{marks}</div>'
        f"<ol>{rows}</ol></div></section>"
    )


def main():
    used = {item.partition("=")[0] for _, views in VIEWS for view in views for item in view[3].split()}
    if unused := set(ELEMENTS) - used:
        print("In no view:", *sorted(unused))
    links = "".join(
        f"<div><strong>{html.escape(group)}</strong>"
        + "".join(f'<a href="#{view[0]}">{html.escape(view[1])}</a>' for view in views)
        + "</div>"
        for group, views in VIEWS
    )
    groups = "".join(
        f"<h2>{html.escape(group)}</h2>" + '<div class="group">' + "".join(figure(*view) for view in views) + "</div>"
        for group, views in VIEWS
    )
    page = (HERE / "page.html").read_text().replace("{{links}}", links).replace("{{groups}}", groups)
    (OUT / "index.html").write_text(page)
    print(OUT / "index.html")


if __name__ == "__main__":
    main()
