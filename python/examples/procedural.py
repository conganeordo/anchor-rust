"""Generate editable cyclic motion from a single sampled pose."""
from math import cos, sin, tau
from pathlib import Path
import sys

from anchor import Project


def generate(source: Path, dest: Path, spider: bool) -> None:
    p = Project(source)
    p.info = p.call("inspect", clip="idle", frame=0)
    name = "stride" if spider else "breathing"
    p.derive(name, "idle", length=48, fps=24)
    names = [f"{s}{i} tip" for s in "LR" for i in range(1, 5)] if spider else ["身体"]
    for n, label in enumerate(names):
        pin = p.pin(label)
        x, y = pin["position"]
        for t in range(0, 49, 3):
            phase = tau * ((t % 48) / 48 + n / len(names))
            dx = 7 * cos(phase) if spider else 0
            dy = -6 * max(0, sin(phase)) if spider else 3 * sin(phase)
            p.keyframe(name, pin["id"], t, x + dx, y + dy)
    p.apply(dry_run=True)
    saved = p.save_as(dest)
    print(saved.validate()["loop_differences"])


if __name__ == "__main__":
    generate(Path(sys.argv[1]), Path(sys.argv[2]), "--spider" in sys.argv)
