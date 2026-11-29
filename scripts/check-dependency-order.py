#!/usr/bin/env python3
"""Fail when workspace crates contain a dependency cycle (ADD-2)."""

import json
import subprocess
import sys

metadata = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"], text=True
    )
)
names = {package["name"] for package in metadata["packages"]}
graph = {name: [] for name in names}
for package in metadata["packages"]:
    graph[package["name"]] = [
        dependency["name"]
        for dependency in package["dependencies"]
        if dependency.get("path")
        and dependency["name"] in names
        and dependency["name"] != package["name"]
    ]

visiting, visited, path = set(), set(), []


def visit(crate):
    if crate in visiting:
        cycle = path[path.index(crate) :] + [crate]
        raise RuntimeError("workspace dependency cycle: " + " -> ".join(cycle))
    if crate in visited:
        return
    visiting.add(crate)
    path.append(crate)
    for dependency in graph[crate]:
        visit(dependency)
    path.pop()
    visiting.remove(crate)
    visited.add(crate)


try:
    for crate in graph:
        visit(crate)
except RuntimeError as error:
    print(error, file=sys.stderr)
    sys.exit(1)

print(f"workspace dependency order: {len(graph)} crates, no cycles")
