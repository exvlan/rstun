#!/usr/bin/env bash
#
# script/ci/check-workflows.sh —— workflow 固定点自检门禁
#
# 为什么需要它：`.github/workflows/*.yml` 里的 action 必须钉 40 位 SHA，mdbook / setup-helm /
# rust toolchain 在多处 workflow 间必须一致；这些约束没有自动检查时，谁改错一处都能静默通过
# （直到某个 workflow 拉未固定 action，或两处工具版本漂移）。
#
# 检查内容（全部断言一次跑完，任一失败 exit 1）：
#   1. 文件与 YAML：`.github/workflows/*.yml`（及 `*.yaml`）至少一个；每个文件
#      `yaml.safe_load` 必须是 mapping；
#   2. actions SHA 固定：全部 job 级与 step 级 `uses:` —— 本地 `./` 放行，其余必须匹配
#      `^[^@\s]+@[0-9a-f]{40}$`（tag / 分支 / 短 SHA / 大写都失败）；
#   3. mdbook 固定点：`ci.yml` 与 `docs.yml` 各恰有一个 name 含 `Install mdbook` 的步骤，
#      从 run 中提取 `version=` 与 `sha256=`（64 位小写 hex），两处完全一致；
#   4. setup-helm 固定点：`azure/setup-helm` 至少出现在 `ci.yml` 与 `release-preflight.yml`，
#      全部出现处的 action SHA 与 `with.version` 必须非空且完全一致；
#   5. rust toolchain 固定点：`rust-toolchain.toml` 的 `channel`；全部
#      `actions-rust-lang/setup-rust-toolchain` 步骤的 `with.toolchain` 必须等于 channel，
#      唯一例外是 `qa-scheduled.yml` 的 `fuzz` job 允许 `nightly`（fuzz 需要 nightly）；
#   6. macOS runner 固定点：job `runs-on` / `matrix.os` / `matrix.include[].os` 中的
#      macOS 标签必须固定为允许列表（当前仅 `macos-15`），禁止浮动 `macos-latest` 或
#      未批准的 `macos-*` 标签，且至少出现 1 处 macOS 固定点（防止检查静默失配）。
#
# 依赖：bash、python3 + PyYAML。缺任一依赖 → 打印安装提示并 exit 2（**不**静默 SKIP）。
# 退出码：全部通过 0（打印断言计数）；断言失败 1（打印每条 FAIL 与总数）；环境缺工具 2。
#
# 用法：
#   bash script/ci/check-workflows.sh
#
# 反证（必须能红）：破坏任一 workflow YAML、把 action 的 `@<sha>` 改成 `@v1`、
# mdbook 的 version / sha256 两处不一致、setup-helm version 不一致、toolchain 偏离
# rust-toolchain.toml 或 qa-scheduled.yml 非 fuzz job 用 nightly、macOS runner 改
# `macos-latest` / 未批准的 `macos-*` 标签或移除全部 macOS 固定点，脚本必须非 0 退出并定位；
# 缺 PyYAML 必须 exit 2。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

case "${1:-}" in
  -h | --help)
    sed -n '2,/^set -euo pipefail$/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  "")
    ;;
  *)
    echo "check-workflows: 未知参数 $1（仅支持 --help）" >&2
    exit 2
    ;;
esac

die_env() {
  echo "check-workflows: $*" >&2
  exit 2
}

command -v python3 >/dev/null 2>&1 ||
  die_env "缺少 python3（需要 python3 + PyYAML：Debian/Ubuntu 安装 python3 python3-yaml）"

python3 -c 'import yaml' >/dev/null 2>&1 ||
  die_env "缺少 PyYAML（Debian/Ubuntu：sudo apt-get install -y python3-yaml）"

WORKFLOW_ROOT="$ROOT" python3 - <<'PY'
import os
import pathlib
import re
import sys

import yaml

ROOT = pathlib.Path(os.environ["WORKFLOW_ROOT"])
WF_DIR = ROOT / ".github/workflows"

checks = 0
failures = []


def check(cond, msg):
    global checks
    checks += 1
    if not cond:
        failures.append(msg)
    return bool(cond)


def iter_steps(parsed):
    for wf_name, data in parsed.items():
        jobs = data.get("jobs")
        if not isinstance(jobs, dict):
            continue
        for job_id, job in jobs.items():
            if not isinstance(job, dict):
                continue
            steps = job.get("steps")
            if not isinstance(steps, list):
                continue
            for idx, step in enumerate(steps, 1):
                if isinstance(step, dict):
                    yield wf_name, job_id, idx, step


def step_ctx(wf_name, job_id, idx, step):
    label = step.get("name")
    where = f".github/workflows/{wf_name} job {job_id} step#{idx}"
    return f"{where}（{label}）" if isinstance(label, str) and label else where


# ---- 1. 文件与 YAML --------------------------------------------------------
workflow_files = []
if WF_DIR.is_dir():
    workflow_files = sorted(list(WF_DIR.glob("*.yml")) + list(WF_DIR.glob("*.yaml")))
check(len(workflow_files) > 0, ".github/workflows: 找不到任何 *.yml / *.yaml workflow 文件")

parsed = {}
uses_total = 0
sha_re = re.compile(r"[^@\s]+@[0-9a-f]{40}")


def check_uses(value, ctx):
    if not isinstance(value, str) or not value:
        check(False, f"{ctx}: uses 必须是非空字符串（实际 {value!r}）")
        return
    if value.startswith("./"):
        check(True, "")
        return
    check(
        sha_re.fullmatch(value) is not None,
        f"{ctx}: action 必须钉 40 位小写十六进制 SHA（实际 {value!r}；"
        "tag / 分支 / 短 SHA / 大写都不接受）",
    )


for path in workflow_files:
    wf_name = path.name
    try:
        data = yaml.safe_load(path.read_text(encoding="utf-8"))
    except yaml.YAMLError as exc:
        check(False, f".github/workflows/{wf_name}: YAML 解析失败: {exc}")
        continue
    if not check(
        isinstance(data, dict),
        f".github/workflows/{wf_name}: 顶层必须是 mapping（实际 {type(data).__name__}）",
    ):
        continue
    parsed[wf_name] = data
    jobs = data.get("jobs")
    if not check(isinstance(jobs, dict), f".github/workflows/{wf_name}: 缺少 jobs mapping"):
        continue
    for job_id, job in jobs.items():
        if not check(
            isinstance(job, dict),
            f".github/workflows/{wf_name} job {job_id}: 不是 mapping（实际 {type(job).__name__}）",
        ):
            continue
        if "uses" in job:
            uses_total += 1
            check_uses(
                job.get("uses"), f".github/workflows/{wf_name} job {job_id}（job 级 uses）"
            )
        steps = job.get("steps")
        if steps is None:
            continue
        if not check(
            isinstance(steps, list),
            f".github/workflows/{wf_name} job {job_id}: steps 必须是列表",
        ):
            continue
        for idx, step in enumerate(steps, 1):
            if not check(
                isinstance(step, dict),
                f".github/workflows/{wf_name} job {job_id} step#{idx}: 不是 mapping",
            ):
                continue
            if "uses" in step:
                uses_total += 1
                check_uses(step.get("uses"), step_ctx(wf_name, job_id, idx, step))

# ---- 2. mdbook 固定点 ------------------------------------------------------
def mdbook_pin(wf_name):
    found = [
        (job_id, idx, step)
        for (fn, job_id, idx, step) in iter_steps(parsed)
        if fn == wf_name
        and isinstance(step.get("name"), str)
        and "Install mdbook" in step["name"]
    ]
    if not check(
        len(found) == 1,
        f".github/workflows/{wf_name}: 必须恰有 1 个 name 含 'Install mdbook' 的步骤"
        f"（实际 {len(found)} 个）",
    ):
        return None
    job_id, idx, step = found[0]
    ctx = step_ctx(wf_name, job_id, idx, step)
    run = step.get("run")
    if not check(isinstance(run, str) and bool(run), f"{ctx}: 缺少 run 脚本"):
        run = ""
    vm = re.search(r"(?m)^\s*version=(\S+)\s*$", run)
    sm = re.search(r"(?m)^\s*sha256=([0-9a-f]{64})\s*$", run)
    version = vm.group(1) if vm else None
    sha = sm.group(1) if sm else None
    check(
        version is not None and re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", version) is not None,
        f"{ctx}: run 缺少合法的 version=<semver> 行（实际 {version!r}）",
    )
    check(
        sha is not None,
        f"{ctx}: run 缺少合法的 sha256=<64 位小写十六进制> 行（实际 {sha!r}）",
    )
    return version, sha


mdbook_pins = {}
for wf_name in ("ci.yml", "docs.yml"):
    if wf_name not in parsed:
        check(
            False,
            f".github/workflows/{wf_name}: 缺失（mdbook 固定点要求该文件存在且可解析）",
        )
        continue
    pin = mdbook_pin(wf_name)
    if pin is not None:
        mdbook_pins[wf_name] = pin

if len(mdbook_pins) == 2:
    ci_version, ci_sha = mdbook_pins["ci.yml"]
    docs_version, docs_sha = mdbook_pins["docs.yml"]
    if ci_version is not None and docs_version is not None:
        check(
            ci_version == docs_version,
            f"mdbook version 固定点不一致: ci.yml={ci_version} docs.yml={docs_version}",
        )
    if ci_sha is not None and docs_sha is not None:
        check(
            ci_sha == docs_sha,
            f"mdbook sha256 固定点不一致: ci.yml={ci_sha} docs.yml={docs_sha}",
        )

# ---- 3. azure/setup-helm 固定点 -------------------------------------------
helm_refs = []
for wf_name, job_id, idx, step in iter_steps(parsed):
    uses = step.get("uses")
    if not (isinstance(uses, str) and uses.startswith("azure/setup-helm@")):
        continue
    ref = uses.split("@", 1)[1]
    with_ = step.get("with")
    if not isinstance(with_, dict):
        with_ = {}
    version = with_.get("version")
    ctx = step_ctx(wf_name, job_id, idx, step)
    check(bool(ref), f"{ctx}: azure/setup-helm 缺少 @ref")
    check(
        isinstance(version, str) and bool(version),
        f"{ctx}: azure/setup-helm 缺少 with.version（实际 {version!r}）",
    )
    helm_refs.append((wf_name, job_id, idx, ref, version))

helm_files = {item[0] for item in helm_refs}
for required in ("ci.yml", "release-preflight.yml"):
    check(
        required in helm_files,
        f"azure/setup-helm 必须出现在 .github/workflows/{required}"
        f"（当前出现于 {sorted(helm_files)}）",
    )
if helm_refs:
    refs = {item[3] for item in helm_refs}
    versions = {item[4] for item in helm_refs if isinstance(item[4], str) and item[4]}
    check(len(refs) == 1, f"azure/setup-helm 的 action SHA 不一致: {sorted(refs)}")
    check(len(versions) == 1, f"azure/setup-helm 的 with.version 不一致: {sorted(versions)}")

# ---- 4. Rust toolchain 固定点 ---------------------------------------------
toolchain_toml = ROOT / "rust-toolchain.toml"
channel = None
if toolchain_toml.is_file():
    m = re.search(
        r'(?m)^\s*channel\s*=\s*"([^"]+)"\s*$',
        toolchain_toml.read_text(encoding="utf-8"),
    )
    if m:
        channel = m.group(1)
check(
    isinstance(channel, str) and bool(channel),
    f"rust-toolchain.toml: 读不到非空 channel = \"...\"（实际 {channel!r}）",
)

toolchain_steps = 0
for wf_name, job_id, idx, step in iter_steps(parsed):
    uses = step.get("uses")
    if not (
        isinstance(uses, str) and uses.startswith("actions-rust-lang/setup-rust-toolchain@")
    ):
        continue
    toolchain_steps += 1
    ctx = step_ctx(wf_name, job_id, idx, step)
    with_ = step.get("with")
    if not isinstance(with_, dict):
        with_ = {}
    tool = with_.get("toolchain")
    # YAML 里 `toolchain: 1.95`（不带引号）会被 safe_load 解析成 float；等价按字符串比较。
    if isinstance(tool, str):
        tool_str = tool
    elif isinstance(tool, (int, float)) and not isinstance(tool, bool):
        tool_str = str(tool)
    else:
        tool_str = None
    if not check(
        tool_str is not None and bool(tool_str),
        f"{ctx}: setup-rust-toolchain 缺少 with.toolchain（实际 {tool!r}）",
    ):
        continue
    if channel and tool_str == channel:
        check(True, "")
    elif wf_name == "qa-scheduled.yml" and job_id == "fuzz" and tool_str == "nightly":
        check(True, "")
    else:
        check(
            False,
            f"{ctx}: with.toolchain={tool!r} 偏离 rust-toolchain.toml channel={channel!r}"
            "（唯一例外：qa-scheduled.yml 的 fuzz job 允许 nightly）",
        )
check(toolchain_steps > 0, "没有任何 actions-rust-lang/setup-rust-toolchain 步骤")

# ---- 5. macOS runner 固定点 ------------------------------------------------
# macOS hosted runner 在 `macos-latest`（2026-12-22 当时指向 `macos-26` arm64）上多次被
# 平台供给取消（runner 为空、steps 为 0）；固定受支持的同一架构镜像 `macos-15`（arm64），
# 也避免 `-latest` 迁移带来的隐性变化。升级镜像时同步改此处 + workflow + 规格。
ALLOWED_MACOS_RUNNERS = {"macos-15"}
macos_refs = 0


def check_macos_label(value, ctx):
    global macos_refs
    if not (isinstance(value, str) and value.lower().startswith("macos-")):
        return
    macos_refs += 1
    check(
        value in ALLOWED_MACOS_RUNNERS,
        f"{ctx}: macOS runner 必须固定为 {sorted(ALLOWED_MACOS_RUNNERS)}"
        f"（实际 {value!r}；禁止 macos-latest / 未批准的 macos-* 标签）",
    )


for wf_name, data in parsed.items():
    jobs = data.get("jobs")
    if not isinstance(jobs, dict):
        continue
    for job_id, job in jobs.items():
        if not isinstance(job, dict):
            continue
        ctx = f".github/workflows/{wf_name} job {job_id}"
        runs_on = job.get("runs-on")
        if isinstance(runs_on, str):
            check_macos_label(runs_on, f"{ctx}（runs-on）")
        elif isinstance(runs_on, list):
            for idx, item in enumerate(runs_on, 1):
                if isinstance(item, str):
                    check_macos_label(item, f"{ctx}（runs-on[{idx}]）")
        strategy = job.get("strategy")
        matrix = strategy.get("matrix") if isinstance(strategy, dict) else None
        if isinstance(matrix, dict):
            oses = matrix.get("os")
            if isinstance(oses, str):
                check_macos_label(oses, f"{ctx}（matrix.os）")
            elif isinstance(oses, list):
                for idx, item in enumerate(oses, 1):
                    if isinstance(item, str):
                        check_macos_label(item, f"{ctx}（matrix.os[{idx}]）")
            include = matrix.get("include")
            if isinstance(include, list):
                for idx, item in enumerate(include, 1):
                    if not isinstance(item, dict):
                        continue
                    for key in ("os", "runs-on"):
                        if isinstance(item.get(key), str):
                            check_macos_label(item[key], f"{ctx}（matrix.include[{idx}].{key}）")

check(
    macos_refs > 0,
    "未找到任何 macOS runner 固定点（check-workflows 可能已与 workflow 结构失配）",
)

if failures:
    print(
        f"\n✗ check-workflows: {len(failures)} 项失败 / {checks} 条断言：",
        file=sys.stderr,
    )
    for item in failures:
        print(f"  FAIL {item}", file=sys.stderr)
    sys.exit(1)

print(
    f"✓ check-workflows: {checks} 条断言全部通过（{len(workflow_files)} 个 workflow / "
    f"{uses_total} 个 uses / mdbook / setup-helm / toolchain / macOS runner 固定点）"
)
PY
