"""Flag changes worth a Forge design review. Advisory only. Run in the target checkout."""
from __future__ import annotations

import argparse
from pathlib import PurePosixPath
import subprocess
import sys


def git(*args: str) -> str:
    result = subprocess.run(["git", *args], capture_output=True, check=True)
    return result.stdout.decode("utf-8", "replace")


def revision(ref: str) -> str:
    return git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}").strip()


def changes(base: str, head: str | None):
    """With no head include staged, working-tree and non-ignored new files."""
    if git("rev-parse", "--show-prefix").strip():
        raise ValueError("Run from the target repository root")
    refs = [revision(base)]
    if head:
        refs.append(revision(head))
    # A working-tree reversal can hide a staged addition from git diff HEAD.
    result = {}
    for options in ([()] if head else [(), ("--cached",)]):
        data = git("diff", *options, "--no-renames", "--no-ext-diff", "--no-textconv", "--diff-filter=AM",
                   "--name-status", "-z", *refs, "--", "src").split("\0")
        for status, name in zip(data[::2], data[1::2]):
            if result.get(name) != "A":
                result[name] = status
    if not head:
        for name in git("ls-files", "-z", "--others", "--exclude-standard", "--", "src").split("\0"):
            if name:
                result[name] = "A"
    return result


def review(files: dict[str, str]) -> list[str]:
    """Use path combinations, never read gameplay, art, scripts or PR descriptions."""
    paths = set()
    for name, status in files.items():
        p = PurePosixPath(name)
        if status not in ("M", "A") or p.suffix not in (".rs", ".wgsl"):
            continue
        if any(part in ("tests", "test") or part.endswith(("_test", "_tests")) for part in (*p.parts[:-1], p.stem)):
            continue
        paths.add(name)
    new = {name for name in paths if files[name] == "A"}
    advice = []
    if any(name.startswith("src/sim/superweapon/") for name in paths):
        if (any(n.startswith("src/sim/superweapon/") for n in new)
                or any(n.startswith(("src/app/presentation/", "src/render/", "src/rules/")) for n in paths)):
            advice.append("超武模拟新增模块或与规则、画面同时修改。请核对发射事件、目标格和项目时间轴能承担哪些部分。")
    if any(n.startswith(("src/sim/combat/", "src/sim/projectile/", "src/sim/attach_effect/")) for n in new):
        advice.append("新增战斗逻辑模块。请检查已有技能、效果、弹头和目标选择接口，明确伤害由哪一层结算。")
    def stems(folder):
        return {PurePosixPath(n).stem for n in new if n.startswith(folder)} - {"mod", "lib", "main"}

    if stems("src/app/presentation/") & stems("src/render/"):
        advice.append("表现和渲染目录出现同名新模块。请区分通用绘制能力与项目专属时序、颜色和素材。")
    return advice


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default="HEAD", help="Baseline revision (default HEAD)")
    parser.add_argument("--head", help="Review a committed revision instead of local edits")
    args = parser.parse_args(argv)
    try:
        notes = review(changes(args.base, args.head))
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.error(f"Cannot inspect diff. Check Git and revisions. {error}")
    if notes:
        print("建议做工坊能力复核。以下仅为路径提示。")
        print("\n".join(f"- {n}" for n in notes))
        print("记录项目尝试、缺口证据、最小公共接口和验收。底层修复写复现和回归即可。")
    else:
        print("未命中当前路径规则。仍需按实际改动检查是否写死玩法。")


if __name__ == "__main__":
    if sys.platform == "win32" and not sys.stdout.isatty():
        sys.stdout.reconfigure(encoding="utf-8")
    main()
