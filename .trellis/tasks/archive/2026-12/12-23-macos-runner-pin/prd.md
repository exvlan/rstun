# PRD：固定 macOS runner 标签并治理平台取消

## 背景

2026-12-22 发布 `26.411.100` 期间，GitHub hosted runner 供给取消集中出现在 macOS 作业：

- CI run `51115210091`（提交 `5886a0c`）：`test (macos-latest)` 在 attempt 1–6 均出现
  `runnerName=null`、`steps=[]`、约 15 分钟后 `cancelled`；attempt 1 另含
  `smoke ipv6 (macos-latest)` 被取消。同提交其余 16 个作业全绿。
- Release run `51136596348`（tag `rstun-v26.411.100`）：
  `Build (macos-x86_64)` 在 attempt 1–2 被同样取消，attempt 3 才通过。
- 更早的 `50856549663` / `50859726072`（发布准备与发布期间）也记录过
  `test/smoke (macos-latest)` 的同样取消。

GitHub 官方 runner 映射（2026-12-23 查证）：`macos-latest` 当前指向
`macos-26` arm64（镜像 `macos-26-arm64`）；`macos-15` 仍为受支持 arm64 镜像
（官方公告：macos-15 自 2027-08-02 起弃用，2027-11-29 完全停止支持）。
现有仓库注释明确依赖 macOS runner 为 arm64（`release.yml` 仅交叉编译
`x86_64-apple-darwin`；`verify-platforms.yml` 依赖 arm64 + Rosetta 实跑）。

同时发现 `.github/workflows/verify-platforms.yml` 两处硬编码版本线 `26.410`：
发布后 `Cargo.toml` 已是 `26.411.100`，下一次定时/手动运行必然因字面量过期而红灯。

## 需求

- **R1 pin runner 标签**：`.github/workflows/ci.yml`、`release.yml`、
  `verify-platforms.yml` 的 macOS 作业不再使用浮动 `macos-latest`，统一固定为
  `macos-15`（arm64），保持既有架构假设、构建目标、产物命名与发布语义不变。
- **R2 防漂移门禁**：`script/ci/check-workflows.sh` 新增 macOS runner 固定点检查：
  所有 `runs-on` / `matrix.os` / `matrix.include[].os` 中的 macOS 标签必须等于允许的
  显式标签（当前 `macos-15`），出现 `macos-latest` 或其它 macOS 标签即失败并定位。
- **R3 版本线断言自维护**：`verify-platforms.yml` 的 `--version` 检查从 `Cargo.toml`
  当前版本动态派生版本线（去掉最后一段 patch），不再硬编码 `26.410`；保留“输出必须
  包含完整 manifest 版本”的断言。
- **R4 文档同步**：更新 `.trellis/spec/backend/quality-gates.md`（判据/事件证据、
  `check-workflows.sh` 契约与断言计数）与 `.trellis/spec/backend/release-artifacts.md`
  （发布流程使用固定 macOS 标签与取消处置，以及未来 `macos-15` 生命周期提醒）。
- **R6 平台取消自动重跑守卫**：实测仅固定 `macos-15` 后 CI `51250039667` 仍出现 2 个
  macOS 作业平台取消（`steps=[]`/无 runner）；新增 `platform-rerun-guard.yml`，对
  CI / Release / Verify platforms 的 completed run 严格判定：仅当所有失败作业均为
  平台取消（`cancelled` + `steps=[]` + `runner_name=null`）才自动 `gh run rerun --failed`，
  默认上限 6 次；存在真实/非平台失败不重跑；fork PR 不同仓不触发；API/输入错误使守卫可见。
- **R5 不改范围外内容**：不改 `src/**`、版本号、已发布 tag/Release、发布产物、
  归档任务；不回退/移动 `macos-15` 架构假设（仍 arm64，不切 Intel，`macos-15-intel`
  不在白名单）。

## 验收标准

- [ ] 3 个 workflow 中不存在 `macos-latest`；macOS 作业均为 `macos-15`，作业名中的
      `matrix.os` 显示为 `macos-15`（CI job 名称随之变化属预期）。
- [ ] `bash script/ci/check-workflows.sh` 正向 exit 0，打印新的断言计数；反证（改成
      `macos-latest` / 改成未知 `macos-14`）复制副本中 exit 1 并定位到 workflow/job。
- [ ] `verify-platforms.yml` 两处版本线都能在 `26.411.100` 下通过本地模拟检查
      （用 `target/debug/rstun --version` 或等价串验证动态版本线逻辑）。
- [ ] `bash script/ci/check-docs.sh --no-build`、`git diff --check` 全绿。
- [ ] 冷复核 `0 Blocking / 0 Should-fix`。
- [ ] 推送 main 后新 CI run 的 macOS 作业使用 `macos-15`；若平台仍供给取消，
      `platform-rerun-guard.yml` 能自动重跑，最终 CI 全绿。
- [ ] `verify-platforms` 手动 dispatch 成功（验证 macos-15 arm64 + Rosetta 与动态版本线）。
- [ ] `platform-rerun-guard.yml` 本地桩测试覆盖 rerun / real-failure / mixed / cap / noop /
      非法输入，行为符合“仅平台取消才重跑”。
