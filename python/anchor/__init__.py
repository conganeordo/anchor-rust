"""External client. All document changes use the same versioned CLI batch."""
from __future__ import annotations

import base64
import json
import os
from pathlib import Path
import subprocess
from typing import Any

PathLike = str | Path
Result = dict[str, Any]


class AnchorError(RuntimeError):
    def __init__(self, result: Result):
        self.result = result
        self.index = result.get("index")
        super().__init__(str(result.get("error", result.get("errors", result))))


def invoke(command: str, source: PathLike, *, out: PathLike | None = None,
           dry_run: bool = False, **payload: Any) -> Result:
    cmd = [os.environ.get("ANCHOR_CLI", "anchor-runtime"), command, str(source), "--stdin"]
    if out is not None:
        cmd.extend(["--out", str(out)])
    if dry_run:
        cmd.append("--dry-run")
    proc = subprocess.run(cmd, input=json.dumps(payload, allow_nan=False).encode(),
                          capture_output=True)
    try:
        result = json.loads(proc.stdout)
    except ValueError as exc:
        raise AnchorError({"error": proc.stderr.decode(errors="replace")}) from exc
    if proc.returncode or not result.get("ok") or result.get("schema") != 1:
        raise AnchorError(result)
    return result


class Project:
    live = False

    def __init__(self, path: PathLike):
        self.path = Path(path).absolute()
        self.ops: list[Result] = []
        self.info = self.call("inspect")

    def call(self, operation: str, **options: Any) -> Result:
        if self.live:
            options["action"] = operation
            return invoke("session", self.path, **options)
        return invoke(operation, self.path, **options)

    def lookup(self, field: str, name: str) -> Result:
        hits = [obj for obj in self.info[field] if obj["name"] == name]
        if len(hits) != 1:
            raise KeyError(f"Expected one {field} entry named {name!r}")
        return hits[0]

    def pin(self, name: str) -> Result:
        return self.lookup("pins", name)

    def layer(self, name: str) -> Result:
        return self.lookup("layers", name)

    def derive(self, name: str, clip: str, frame: int = 0, **timing: int) -> None:
        self.ops.append(dict(op="derive", name=name, clip=clip, frame=frame, **timing))

    def keyframe(self, clip: str, pin: int, frame: int, x: float, y: float,
                 curve: str | list[float] = "linear") -> None:
        self.ops.append(dict(op="pin", clip=clip, id=pin, frame=frame,
                             position=[x, y], curve=curve))

    def order(self, clip: str, frame: int, layers: list[int]) -> None:
        self.ops.append(dict(op="order", clip=clip, frame=frame, value=layers))

    def apply(self, *, out: PathLike | None = None, dry_run: bool = False) -> Result:
        result = self.call("apply", ops=self.ops, version=self.info["version"],
                           out=out, dry_run=dry_run)
        if self.live and not dry_run:
            self.ops.clear()
            self.info = self.call("inspect")
        return result

    def save_as(self, path: PathLike) -> Project:
        self.apply(out=path)
        return Project(path)

    def validate(self) -> Result:
        return self.call("validate")

    def preview(self, out: PathLike, clip: str, frames: list[int], **options: Any) -> Result:
        return self.call("preview", out=out, clip=clip, frames=frames, **options)


class Session(Project):
    live = True

    def screenshot(self) -> bytes:
        return base64.b64decode(self.call("screenshot")["png"])

    def seek(self, frame: int, clip: str) -> None:
        self.call("seek", frame=frame, clip=clip)
        self.info = self.call("inspect")

    def undo(self) -> None:
        self.call("undo", version=self.info["version"])
        self.info = self.call("inspect")


def connect(directory: PathLike) -> Session:
    return Session(directory)
