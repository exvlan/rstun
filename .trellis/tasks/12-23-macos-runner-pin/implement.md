# 实施计划：固定 macOS runner 标签并治理平台取消

## 0. 环境

- 主工作区有其它会话未提交改动 → 使用独立 worktree
  `/tmp/opencode/rstun-macos-runner`（分支 `fix/macos-runner-pin`，基线 `origin/main=8148363`）。
- 约束：不改 `src/**`、版本号、已发布 tag/Release；所有提交只加显式文件清单。

## 1. 工作流标签固定

- [x] `.github/workflows/ci.yml`：三处 matrix `os` 的 `macos-latest` → `macos-15`，补充注释说明固定原因与 `macos-latest` 供给取消问题。
- [x] `.github/workflows/release.yml`：build matrix 的 `os` → `macos-15`，更新 arm64 注释。
- [x] `.github/workflows/verify-platforms.yml`：`runs-on` → `macos-15`，更新注释中的标签说明。

## 2. 版本线断言动态化

- [x] `verify-platforms.yml` linux-aarch64 与 macos-x86_64 两处 `--version` 检查：从 Cargo.toml 当前版本取前两段派生版本线（`cut -d. -f1-2`）并断言 `${version_line}.`，移除硬编码 `26.410`。
- [x] 本地用当前版本 `26.411.100` 模拟验证断言可过。

## 3. check-workflows 门禁

- [x] `script/ci/check-workflows.sh` 增加第 5 节：白名单 `macos-15`，检查 job `runs-on`、`matrix.os`、`matrix.include[].os`；禁止 `macos-latest` 或其它 `macos-*` 标签；至少 1 个 macOS 固定点。
- [x] 更新脚本头注释与成功输出说明。
- [x] 正向运行 `bash script/ci/check-workflows.sh`；在 `/tmp/opencode` 副本上反证（改 `macos-latest`、改未知 `macos-14`）均 exit 1 且定位到 workflow/job。

## 4. 规格与清单同步

- [x] `.trellis/spec/backend/quality-gates.md`：更新取消判据事件证据、`check-workflows.sh` 契约与断言计数（全文所有旧计数）。
- [x] `.trellis/spec/backend/release-artifacts.md`：增加 macOS runner 固定点、取消处置与 `macos-15` 生命周期提醒。
- [x] `bash script/ci/check-docs.sh --no-build`（若路径必要）与 `git diff --check` 通过。

## 4b. 平台取消自动重跑守卫

- [x] 新增 `.github/workflows/platform-rerun-guard.yml`：`workflow_run`（CI/Release/Verify platforms, completed, 同仓）+ `workflow_dispatch(run_id, max_attempts)`；`actions: write`；仅当所有失败作业均 `cancelled` + `steps=[]` + `runner_name=null` 时 `gh run rerun --failed`；默认上限 6；真实失败不重跑；fork 不触发；无 checkout / 无第三方 action。
- [x] 规格 `quality-gates.md` §4 与 `release-artifacts.md` 同步守卫契约/失败判定，断言计数更新为 427（11 workflows）。
- [x] stub `gh` 本地测试覆盖 rerun / real-failure / mixed / cap / noop / 非法输入（exit 2）。
- [x] `check-workflows.sh`、`check-docs.sh`、`git diff --check` 复跑全绿。

## 5. 复核、提交与真实 CI 验证

- [x] 独立冷复核（只审不改）要求 `0 Blocking / 0 Should-fix`。
- [ ] 显式文件清单提交并推送 main（`git push origin HEAD:main` 或等价），工作区干净。
- [ ] 等待新提交 CI 全绿：确认 macOS 作业实际跑在 `macos-15`；若平台取消，确认 `platform-rerun-guard.yml` 自动重跑并恢复，最终全绿。
- [ ] 手动 dispatch `verify-platforms.yml` 并等待成功（验证 `macos-15` arm64 + Rosetta 与动态版本线）。
- [ ] 写 `research/verification.md` 记录证据；更新任务勾选；归档任务并推送。
- [ ] 不重跑 release / 不发布任何新版本。
