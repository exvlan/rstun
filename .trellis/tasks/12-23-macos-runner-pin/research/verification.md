# 验证记录：固定 macOS runner 标签并治理平台取消

- 日期：2026-12-23
- 任务：`.trellis/tasks/12-23-macos-runner-pin`
- 基线：`origin/main=8148363`
- worktree：`/tmp/opencode/rstun-macos-runner`（分支 `fix/macos-runner-pin`）
- 提交：`641f497 ci: 固定 macOS runner 标签并加入门禁`；后续 `ci: 增加平台取消自动重跑守卫`（见 §5）

## 1. 事件证据与选型

- CI run `51115210091`（`5886a0c`）：`test (macos-latest)` attempts 1–6 全部 `runnerName=null` / `steps=[]` / 约 15 分钟后 cancelled；attempt 1 另含 `smoke ipv6 (macos-latest)`。其余 16 作业全绿。
- Release run `51136596348`（`rstun-v26.411.100`）：`Build (macos-x86_64)` attempts 1–2 同样被取消，attempt 3 才成功。
- 更早 CI `50856549663` / `50859726072` 亦记录同现象。
- GitHub 官方文档（2026-12-23 fetch）：`macos-latest` 当前为 `macos-26` arm64；`macos-15` 仍为 arm64 受支持镜像；runner-images README 公告：macos-15 自 2027-08-02 开始弃用、2027-11-29 完全停止支持。官方说明高需求期 macOS 作业启动可能延迟。
- 选型：固定 `macos-15`（arm64），保持 `release.yml` 交叉编 `x86_64-apple-darwin` 与 `verify-platforms.yml` arm64+Rosetta 契约；不切 Intel、不保留 `macos-latest`。
- **实测补充**：固定 `macos-15` 后提交 `641f497` 的 CI run `51250039667` 仍有
  `test (macos-15)` / `smoke udp+tcp (macos-15)` 被平台取消（attempt 1，`runnerName=null`/
  `steps=[]`/15 分钟），同 run `smoke ipv6 (macos-15)` 与 verify-platforms 成功。
  说明 macOS hosted 池本身仍会排队超时；因此追加平台取消自动重跑守卫（§5）。

## 2. 改动范围

第一提交 `641f497`（6 个跟踪文件 + 任务目录）：

- `.github/workflows/ci.yml`：test/smoke/smoke-ipv6 matrix `macos-latest` → `macos-15`，顶部注释记录原因。
- `.github/workflows/release.yml`：build matrix macOS `os` → `macos-15`，注释同步。
- `.github/workflows/verify-platforms.yml`：`runs-on` → `macos-15`，注释同步；两处硬编码 `26.410` 版本线改为 `version_line="$(printf '%s\n' "$manifest_version" | cut -d. -f1-2)"` 动态派生并保留完整版本断言。
- `script/ci/check-workflows.sh`：新增 macOS runner 固定点检查（白名单 `macos-15`；覆盖 `runs-on` 字符串/列表、`matrix.os` 字符串/列表、`matrix.include[].os`/`runs-on`；大小写不敏感识别 `macos-` 前缀并拒绝非法大小写；至少 1 处；禁止 `macos-latest`/未批准 `macos-*`）。
- `.trellis/spec/backend/quality-gates.md`：更新取消判据/事件与固定标签决策；`check-workflows` 契约/失败矩阵/反证与断言计数。
- `.trellis/spec/backend/release-artifacts.md`：新增 macOS runner 固定点契约与取消处置行。

后续提交追加：

- `.github/workflows/platform-rerun-guard.yml`：平台取消自动重跑守卫（§5）。
- `.trellis/spec/backend/{quality-gates,release-artifacts}.md`：同步守卫契约与断言计数 427 / 11 workflows。

未改 `src/**`、版本号、已发布 tag/Release、工作流权限/触发/产物语义、历史归档任务。

## 3. 本地验证（第一提交）

```text
$ bash -n script/ci/check-workflows.sh
EXIT 0

$ bash script/ci/check-workflows.sh
✓ check-workflows: 422 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain / macOS runner 固定点）
EXIT 0

$ bash script/ci/check-docs.sh --no-build --bin /data/project/rstun/target/debug/rstun
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、63 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）
EXIT 0

$ git diff --check
EXIT 0
```

反证（`/tmp/opencode/cw-neg*` 临时副本，已清理）：

- `ci.yml` matrix 改 `macos-latest` → exit 1，3 条 FAIL 定位到 `job test/smoke/smoke-ipv6（matrix.os[2]）`
- `ci.yml` matrix 改 `macos-14` → exit 1，3 条 FAIL 同上
- `release.yml` include 改 `macos-15-intel` → exit 1，定位 `job build（matrix.include[4].os）`
- `verify-platforms.yml` runs-on 改 `macos-latest` → exit 1，定位 `job macos-x86_64（runs-on）`
- 移除全部 macOS 固定点（改 ubuntu）→ exit 1，`未找到任何 macOS runner 固定点`
- `matrix.os` 标量 `MacOS-15` → exit 1，定位 `job macos-x86_64（matrix.os）`
- `runs-on: [self-hosted, linux, arm64]` 列表形式不误报 → exit 0

版本线模拟：

```text
manifest=26.411.100 line=26.411 -> PASS
rstun 26.411.100 / 26.411.100+abc123 -> PASS；rstun 26.410.111 -> reject
prerelease 26.412.0-beta.1 -> line=26.412（cut -d. -f1-2）
```

## 4. 独立冷复核

- 复核者：独立 `trellis-check` 只读子代理（不改文件、不做 git 写操作）。
- 第一提交结论：**0 Blocking / 0 Should-fix / 4 Nit**。
  - Nit 1：`check-workflows.sh` 头注释反证清单未提 macOS runner → 已补。
  - Nit 2：`matrix.os` 标量未覆盖、`macos-` 大小写匹配不够收紧 → 已支持标量、大小写不敏感识别并拒绝非法大小写。
  - Nit 3：`${manifest_version%.*}` 预发布时派生错 → 改为 `cut -d. -f1-2`（`YY.QMM` 前两段），设计/实现计划同步。
  - Nit 4：设计文档变量名单复数不一致 → 已改为 `ALLOWED_MACOS_RUNNERS = {"macos-15"}`。
- 修正后 Nit 反证通过；无阻塞项。守卫新增后将再进行一次独立复核。

## 5. 平台取消自动重跑守卫

- 文件：`.github/workflows/platform-rerun-guard.yml`
- 触发：`workflow_run.completed` 监听 `CI` / `Release` / `Verify platforms`，仅同仓
  `head_repository`；支持手动 `workflow_dispatch(run_id, max_attempts)`。
- 判定：所有非 success/skipped/neutral 作业均 `conclusion=cancelled`、`steps=[]`、
  `runner_name` 为空，且同 workflow 同分支没有更新的 run → `gh run rerun <id> --failed`；
  默认 `max_attempts=6`；任一真实/步骤失败、`startup_failure` 或无更新/被取代判定
  （`superseded`）不重跑；输入非法 exit 2；API 失败非 0；无 checkout、无第三方 action。
- 首次真实触发 run `51253064223`（ae47f18 推送取消旧 CI `51250039667` 后）曾把被
  cancel-in-progress 取代的旧 run 误判为平台取消并重跑；已手工取消旧 run 并补
  `superseded` 判定（比较同 workflow/head_branch 的 `created_at` + id），stub 验证通过。
- 本地 stub `gh` 场景验证：

```text
=== rerun        -> CALLED: rerun run rerun 123 --failed
=== real         -> NO RERUN
=== mixed        -> NO RERUN
=== cap (6/6)    -> ::warning::已达到重试上限 6，不再自动重跑 run 123 / NO RERUN
=== noop         -> NO RERUN
=== superseded   -> 同 workflow 同分支已有更新 run，旧 run 123 已被取代，不自动重跑 / NO RERUN
invalid max_attempts=0 -> rc=2
```

- 守卫工作流加入后：`bash -n` 提取的 run 脚本通过；`check-workflows.sh` 输出
  `427 条断言全部通过（11 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain / macOS runner 固定点）`；
  `check-docs` 与 `git diff --check` 全绿。
- 第二次独立冷复核（新守卫）：**0 Blocking / 0 Should-fix / 5 Nit**，已全部处理：
  - 规格失败判定补 `neutral`；release-artifacts 改为“所有失败作业均为平台取消”；
  - 记录人工取消 / `cancel-in-progress` 与平台取消字段相同的残余误判及缓解（max_attempts + 分段幂等）；
  - concurrency group 改为按 `workflow_run.id || inputs.run_id || github.run_id`，避免不同 run 挤掉 pending；
  - `startup_failure` 且无作业时判为 `real-failure` 不重跑、不再显示 `NOOP`；桩测试复验通过。
  - 首次真实触发暴露 concurrency 取消误重跑 → 增加 `superseded` 判定（同 workflow/同 head_branch 的更新 run 存在则不重跑旧 run），已手工取消旧 run `51250039667` 并复验 stub。

## 6. 真实 CI / verify-platforms（提交后）

- `verify-platforms` run `51250072816`（`641f497`）：**success**（`linux-aarch64` + `macos-x86_64 (Rosetta on arm64 runner)`），证明 `macos-15` arm64 + Rosetta + 动态版本线通过。
- CI run `51250039667`（`641f497`）：attempt 1 仅 `test (macos-15)` / `smoke udp+tcp (macos-15)` 平台取消（0 steps/无 runner），其余 16 作业 success；该 run 后续被新推送的 `cancel-in-progress` 取消。
- 守卫首次真实触发 run `51253064223`（`ae47f18`）：把被 `cancel-in-progress` 取代的旧 CI run `51250039667` 误判为平台取消并 `rerun --failed`（导致旧 run 与新 run 同 concurrency group 冲突、新 run `51253055261` 被取消）；已手工取消旧 run，并在 `d6c5f73` 增加 `superseded` 判定（同 workflow/同 `head_branch` 的更新 run 存在则不重跑旧 run）。
- 最终提交 `d6c5f73`：
  - CI run `51253268431`：**success（attempt 1，无取消重跑）**；`test (macos-15)`（15 steps）、`smoke udp+tcp (macos-15)`（11 steps）、`smoke ipv6 (macos-15)`（11 steps）全 success，其余作业全 success。
  - Schedule guard run `51253268424`：success。
  - Platform rerun guard run `51253276016`：success；对旧 run `51250039667`（`cancelled`, attempt 4, failed_jobs=2, newer=2）判定 `superseded`，明确“同 workflow 同分支已有更新 run，旧 run 已被取代，不自动重跑”。
- 结论：固定 `macos-15` 后健康 run 可直接全绿（本次 3 个 macOS 作业均成功）；若再次遇平台供给取消，守卫对真实平台取消会自动重跑，对真实失败、被取代旧 run、达到上限或无失败作业异常均不重跑。

## 7. 范围外

- 未触发任何 release / 版本 bump / tag / crates.io / 镜像发布。
- `docs/interop-matrix.md` 中的 `macos-latest` 为外部私有仓历史记录，不在本仓 workflow 门禁范围，未改。
