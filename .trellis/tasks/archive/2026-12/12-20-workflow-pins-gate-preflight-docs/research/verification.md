# 验证证据：第五轮 workflow 固定点门禁与预检/docs 契约同步

日期：2026-12-20

## 本地关键命令（主会话与冷复核分别重跑）

```text
$ bash script/ci/check-workflows.sh
✓ check-workflows: 416 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain 固定点）

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）

$ bash -n script/ci/check-workflows.sh
exit 0

$ PyYAML 解析 ci.yml / release-preflight.yml
workflow yaml ok

$ git diff --check
（无输出，exit 0）
```

## H1 docs.yml 触发契约

- `.trellis/spec/backend/distribution.md:32` 移除 `README.md` 必须出现在 `docs.yml` paths 的要求，
  明确 `docs/book` 不 include README（仅外链 GitHub README 锚点）；保留 `docs/book/**`、
  `CHANGELOG.md`、`.github/workflows/docs.yml` 及发版显式 dispatch 例外。未改 `docs.yml`。

## H2 预检描述同步

- `README.md:116-119` 发版预检链路补「静态门禁（文档漂移 / Helm chart / contrib 示例 / workflow 固定点）」。
- `.trellis/spec/backend/release-artifacts.md:59` 与 §3.1 流程图补
  `静态门禁 docs+helm+examples+workflows`。
- `.trellis/spec/backend/distribution.md:51` 的 CI/preflight 错误矩阵同步为
  `docs`/`helm`/`examples`/`workflows`；冷复核全仓 grep 确认无遗漏旧描述。

## H3 check-workflows 门禁与 CI/preflight 接入

- 新增可执行 `script/ci/check-workflows.sh`（755）：校验 10 个 workflow YAML 可解析为 mapping、
  全部 job 级/step 级 `uses:` 固定 40 位小写 SHA（本地 `./` 放行）、`ci.yml`/`docs.yml` 各恰一个
  mdbook 安装步骤且 `version=`/`sha256=` 合法且一致、`azure/setup-helm` 在
  `ci.yml`/`release-preflight.yml` 的 SHA 与 `with.version` 一致、`setup-rust-toolchain` 的
  `with.toolchain` 等于 `rust-toolchain.toml` channel（仅 `qa-scheduled.yml` 的 `fuzz` job 允许
  `nightly`）；缺 `python3`/PyYAML exit 2、断言失败汇总 exit 1、成功打印断言计数（416）。
- `ci.yml` 顶部「六条」→「七条」，新增独立必需 `workflows` job（ubuntu-24.04，checkout 固定 SHA →
  `Ensure python3-yaml` → `check-workflows.sh`）。
- `release-preflight.yml` 段 2b 新增 `Workflow pins (check-workflows)`（id=`workflows`、
  `continue-on-error: true`、自备 PyYAML）；Summary env 增加 `WORKFLOWS`，verdict 循环与表格纳入，
  静态门禁注释/说明同步为四步。
- `.trellis/spec/backend/quality-gates.md` 增加 §5.6、Signatures/错误矩阵/Tests Required（416 条断言、
  10 workflow / 78 uses）；`CHANGELOG.md` `## Unreleased` 增加 H1–H3 条目。

## 反证（冷复核 `/tmp/opencode` 临时副本，已清理）

- 正例 exit 0；坏 YAML、顶层非 mapping、缺 jobs、action `@v7` / 大写 SHA / 短 SHA、job 级 uses
  未钉 SHA、step/job 级 `uses: null` → 均 exit 1 并定位；
- mdbook version 不一致 / sha 不一致 / sha 缺失 / version 非法、setup-helm version 或 SHA 不一致 /
  缺失文件 / with.version 空或类型错 → exit 1；
- `ci.yml` toolchain 改 `1.94`、`rust-toolchain.toml` 缺 channel/文件缺失、`qa-scheduled.yml` 非
  fuzz job 用 `nightly` → exit 1；`qa-scheduled.yml` fuzz job `nightly` 正例放行；
- 缺 `python3` / 缺 PyYAML → exit 2；未知参数 → exit 2；`--help` 正常。

## 冷上下文复核（trellis-check）

- 第一轮：0 Blocking / 1 Should-fix / 1 Nit（`distribution.md:51` 漏 `workflows`；脚本对显式
  `uses: null` 跳过）。
- 第二轮复验：**0 Blocking / 0 Should-fix / 0 剩余 Nit**；修复后正例仍 416 assertions，
  `uses: null` 反证 exit 1 并定位。

## 改动范围

- 修改 7 个文件：`.github/workflows/ci.yml`、`.github/workflows/release-preflight.yml`、
  `.trellis/spec/backend/{distribution,quality-gates,release-artifacts}.md`、`CHANGELOG.md`、`README.md`；
  新增 1 个可执行文件 `script/ci/check-workflows.sh`。
- 未改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock`、6 处版本钉死点、`docs.yml`、
  `rust-toolchain.toml`；未执行预检/预演/发布动作。

## 远端 CI（提交 `224ac81`）

- CI run `50574389885`（https://github.com/exvlan/rstun/actions/runs/50574389885）：success；
  新增 `workflow pins (actions SHA + tool pins)` job success，`docs`、`contrib examples`、
  `helm chart`、`version pins`、`test` 矩阵、`packaging`、`deny` 等全部 success。
- Docs run `50574390017`（https://github.com/exvlan/rstun/actions/runs/50574390017）：success。
- Schedule guard run `50574389925`：success。
- 注：`release-preflight.yml` 的新 `workflows` 步骤未在本次推送运行（preflight 为手动只读 dispatch）；
  其 YAML 解析与 Summary WORKFLOWS 接线已本地/冷复核验证，待下次只读 preflight 实跑。
