#!/usr/bin/env bash
# Draw one diagram of the README and ARCHITECTURE.md again: its HTML from the
# source beside this file, the checks of the diagram-design skill and the fit
# of every text in its box, the PNGs light and dark at 2, and under each the
# terminal of docs/diagrams/<slug>-terminal.png, where screenshots.py drew one.
#
#   scripts/diagrams/render.sh <slug> [scale]
#
# The slug is the name of the source and of the files under docs/diagrams/
# (overview, apply, health, ...). The preview is target/diagrams/out/<slug>.png
# and its dark one. Needs Docker for the browser, and the diagram-design skill
# for its checkers and its exporter: DIAGRAM_DESIGN_SKILL, else
# ~/.claude/skills/diagram-design.
set -euo pipefail

slug=${1:?usage: render.sh <slug> [scale]}
scale=${2:-2}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
skill=${DIAGRAM_DESIGN_SKILL:-$HOME/.claude/skills/diagram-design}
work=$repo/target/diagrams
image=rbm-diagram-render

[[ -f $here/$slug.py ]] || { echo "no source $slug.py in $here" >&2; exit 2; }
[[ -d $skill/scripts ]] || { echo "no diagram-design skill at $skill" >&2; exit 2; }

mkdir -p "$work/out" "$work/skill-scripts"
for script in self_check.py verify_geometry.py export_png.py; do
   cp "$skill/scripts/$script" "$work/skill-scripts/"
done

cd "$repo"
python3 "scripts/diagrams/$slug.py" docs/diagrams
(cd "$skill" && python3 scripts/self_check.py "$repo/docs/diagrams/$slug.html" "$repo/docs/diagrams/$slug-dark.html" && python3 scripts/verify_geometry.py "$repo/docs/diagrams/$slug.html" "$repo/docs/diagrams/$slug-dark.html")

docker build -q -t "$image" -f "$here/Dockerfile.render" "$here" >/dev/null
docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp \
   -v "$repo:/repo" -v "$work:/work" -w /work "$image" sh -c "
python3 /repo/scripts/diagrams/fit_check.py /repo/docs/diagrams/$slug.html /repo/docs/diagrams/$slug-dark.html &&
for variant in $slug $slug-dark; do
   python3 skill-scripts/export_png.py /repo/docs/diagrams/\$variant.html /work/out/\$variant-diagram.png 1 &&
   python3 skill-scripts/export_png.py /repo/docs/diagrams/\$variant.html /work/out/\$variant-diagram.png $scale
done"
python3 scripts/diagrams/pair.py "$slug"
for file in docs/diagrams/"$slug"*; do
   ls -la "$file"
done
