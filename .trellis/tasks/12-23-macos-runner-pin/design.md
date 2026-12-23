# 设计：固定 macOS runner 标签与工作流门禁

## 1. 选型结论

**固定 `macos-15`（arm64），不切 `macos-latest`，也不切 Intel。**

依据：

- GitHub 官方文档（2026-12-23）：`macos-latest` = `macos-26` arm64；
  `macos-15` = `macos-15` arm64，仍受支持（弃用公告：2027-08-02 开始，
  2027-11-29 完全停止支持）。
- 仓库现有实现依赖 arm64 macOS：
  - `release.yml` 用 arm64 runner 交叉编译 `x86_64-apple-darwin`（`smoke: none`）；
  - `verify-platforms.yml` 用 arm64 + Rosetta 实跑 x86_64 产物；
  - `ci.yml` 的 macOS 单测/冒烟在 arm64 运行（缓存 key 带 `runner.arch`）。
- 本次取消集中在 `macos-latest` -> `macos-26` arm64 池，而 `macos-15` 是同一架构的
  既有稳定镜像；固定标签同时消除 `-latest` 迁移带来的隐性变更。
- 不选 `macos-15-intel`：会改变测试宿主架构并破坏 verify-platforms 的 Rosetta 验证
  契约，超出本次治理范围。

## 2. 变更边界

| 文件 | 变更 |
| --- | --- |
| `.github/workflows/ci.yml` | `test` / `smoke` / `smoke-ipv6` 三个 matrix `os` 中的 `macos-latest` → `macos-15`；顶部注释补充固定原因 |
| `.github/workflows/release.yml` | build matrix `os: macos-latest` → `macos-15`；注释更新为 `macos-15` arm64 |
| `.github/workflows/verify-platforms.yml` | `runs-on: macos-latest` → `macos-15`；注释更新；两处硬编码 `26.410` 版本线断言改为从 `Cargo.toml` 派生 |
| `script/ci/check-workflows.sh` | 新增第 5 节 macOS runner 固定点检查（`macos-15` 白名单，禁止 `macos-latest`/其它 macOS 标签） |
| `.trellis/spec/backend/quality-gates.md` | 更新取消判据/事件记录、`check-workflows.sh` 契约、断言计数 |
| `.trellis/spec/backend/release-artifacts.md` | 记录 macOS runner 固定点与取消处置、`macos-15` 生命周期提醒 |

## 3. `check-workflows.sh` 校验逻辑

在 PyYAML 解析后的 `parsed` 上遍历每个 workflow 的 jobs：

1. `job.runs-on`：若为字符串且以 `macos-` 开头，必须等于允许标签 `macos-15`；
   若是 `matrix.os` 等表达式则交由 matrix 检查。
2. `strategy.matrix.os`：若为列表，逐项检查 macOS 标签（`macos-*`）必须在白名单内。
3. `strategy.matrix.include`：若为列表，逐项字典里的 `os`（以及若存在的 `runs-on`）
   若为 macOS 标签，必须在白名单内。
4. 汇总至少出现 1 个 macOS runner 固定点，避免检查因字段改名静默失效。
5. 任何 `macos-latest` 或未知 `macos-*` 都会追加 `FAIL` 并带 workflow/job 定位。

白名单集中定义为 `ALLOWED_MACOS_RUNNERS = {"macos-15"}`，未来升级镜像时只改这一处
+ workflow 标签 + 本规格/清单。

## 4. 版本线断言动态化

`verify-platforms.yml` 两处原本：

```bash
printf '%s\n' "$out" | grep -qF "26.410" || { ... }
printf '%s\n' "$out" | grep -qF "${manifest_version}" || { ... }
```

改为从 manifest version 取版本线（`YY.QMM` = 前两段）：

```bash
version_line="$(printf '%s\n' "$manifest_version" | cut -d. -f1-2)"
printf '%s\n' "$out" | grep -qF "${version_line}." \
  || { echo "::error::--version 不含版本线 ${version_line}"; exit 1; }
printf '%s\n' "$out" | grep -qF "${manifest_version}" || { ... }
```

保留完整版本断言，同时检测输出包含 `<version_line>.`，避免把 `26.411` 误配成
`26.41` 之类的前缀问题。

## 5. 风险与回滚

- 风险：`macos-15` 镜像的 Xcode/工具链与 `macos-26` 略有差异；本仓无 Xcode 项目依赖，
  使用 Rust 1.95 + 系统 C 工具链，CI 实际运行验证。
- 回滚：按显式文件清单 `git restore -- <files>` 回退本任务提交；不影响已发布 `26.411.100`。

## 6. 平台取消自动重跑守卫（实测补充）

固定 `macos-15` 后，2026-12-23 CI `51250039667` 仍有 `test (macos-15)` 与
`smoke udp+tcp (macos-15)` 在 15 分钟后被平台取消（`runnerName=null`/`steps=[]`），
同 run `smoke ipv6 (macos-15)` 与 `verify-platforms` 的 macOS 作业成功；说明 macOS
hosted 池本身仍会瞬时排队超时，仅换标签无法根除。

新增 `.github/workflows/platform-rerun-guard.yml`：

- 触发：`workflow_run.completed` 仅监听 `CI` / `Release` / `Verify platforms`，且仅同仓
  `head_repository`（fork 不触发）；支持 `workflow_dispatch(run_id, max_attempts)`。
- 权限：`actions: write` + `contents: read`，不 checkout、无第三方 action。
- 判定（Python 读取 `gh api` 的 run + jobs）：
  1. `conclusion ∈ success/neutral/skipped` → `noop`；
  2. `conclusion` 非成功但没有任何失败作业（如 `startup_failure`）→ `real-failure`（不重跑）；
  3. `run_attempt >= max_attempts`（默认 6）→ `cap`（告警写 summary，不重跑）；
  4. 所有非 success/skipped/neutral 作业均 `conclusion=cancelled`、`steps=[]`、
     `runner_name` 为空 → `rerun`（`gh run rerun <id> --failed`）；
  5. 其它任何失败（步骤失败 / cancelled 但已有步骤）→ `real-failure`，不重跑。
  6. 若同 workflow 同 `head_branch` 已有更新 run（常见于 push 触发 `cancel-in-progress`）
     → `superseded`，不重跑被取代的旧 run（2026-12-23 实测确认此分支必需）。
- 已知残余：人工取消或 `cancel-in-progress` 取消且作业尚未启动、且之后没有更新 run 的
  情况字段与平台取消相同，仍可能被自动重跑（受 max_attempts 限制；Release 重跑分段幂等，
  不掩盖真实失败）。
- concurrency 按 `workflow_run.id || inputs.run_id || github.run_id` 分组，避免不同 run 的
  事件互相挤掉 pending；不取消进行中的守卫。
- 输入非法（`run_id` 非纯数字、`max_attempts` 非正整数）→ exit 2；API 失败 → set -e
  非 0，守卫自身可见。无动作掩盖真实失败。
- 已用 stub `gh` 本地验证：rerun/real/mixed/cap/noop/superseded/非法输入/startup_failure/分页等场景全部符合预期。

## 7. 镜像白名单与文件面

- `.github/workflows/platform-rerun-guard.yml`：新增（工作流数 10 → 11，
  `check-workflows.sh` 断言 422 → 427）。
- `check-workflows.sh` 的 macOS runner 白名单仍只有 `macos-15`。
