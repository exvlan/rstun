# 第五轮 workflow 固定点门禁与预检/docs 契约同步

## Goal

完成第五轮盘点的 H1–H3：修正 `docs.yml` 触发契约与现实的矛盾；同步 README / release-artifacts
spec 中发版预检描述（纳入 docs/helm/examples/workflows 静态门禁）；新增
`script/ci/check-workflows.sh` 固定点自检门禁并接入 CI 与 release-preflight。

## Requirements

- **H2 同步预检描述（优先）**
  - `README.md` 发版预检链路描述补上静态门禁（文档漂移/Helm/contrib 示例/workflow 固定点），
    与实际 `release-preflight.yml` 段 2b 一致。
  - `.trellis/spec/backend/release-artifacts.md` 的「发版前预检」行与 §3.1 流程图同步补静态门禁。
  - 不改预检行为（除 H3 新增门禁本身）。

- **H1 修正 `docs.yml` 触发契约**
  - `.trellis/spec/backend/distribution.md:32` 要求 `docs.yml` 的 `paths` 必须含 `README.md`，
    但实际 `docs.yml` 只触发 `docs/book/**`、`CHANGELOG.md`、自身；`docs/book` 不 include README
    （仅外链 GitHub README 锚点），README 编辑不影响文档站构建。
  - 以真实依赖为准修正 spec：移除 README.md 必须触发的要求，明确 README 仅外链；保留
    `docs/book/**`、`CHANGELOG.md`、`docs.yml` 及「发版必须显式 dispatch docs.yml」例外。
  - 不改 `docs.yml`（不增加无意义的 Pages 重建触发）。

- **H3 新增 workflow 固定点自检门禁**
  - 新增 `script/ci/check-workflows.sh`（可执行；bash 调 python3，依赖 PyYAML）：
    - 缺 `python3` / PyYAML → 明确报错 **exit 2**（不静默 SKIP）。
    - 校验 `.github/workflows/*.yml`（及 `*.yaml` 若存在）全部可被 `yaml.safe_load` 解析；
      无 workflow 文件 → fail。
    - 校验所有 `uses:`（job 级与 step 级）：本地 `./` 允许，其余必须 `@<40 位小写 hex SHA>`；
      tag/分支/短 SHA → fail。
    - 校验 mdbook 固定点：`ci.yml` 与 `docs.yml` 各有且仅有一个 mdbook 安装步骤（name 含
      `Install mdbook`），其 `version=` 与 `sha256=` 必须存在、格式合法且两处完全一致。
    - 校验 `azure/setup-helm` 固定点：全部使用处（至少 `ci.yml` 与 `release-preflight.yml`）
      SHA 与 `with.version` 完全一致。
    - 校验 rust toolchain：读取 `rust-toolchain.toml` 的 `channel`；所有
      `actions-rust-lang/setup-rust-toolchain` 步骤的 `with.toolchain` 必须存在且等于 channel，
      唯一例外是 `qa-scheduled.yml` 的 `fuzz` job 允许 `nightly`（fuzz 需要 nightly）。
    - 断言全部收集，失败逐条打印并 **exit 1**；成功打印断言计数。
  - 接入 `.github/workflows/ci.yml`：新增独立必需 `workflows` job（ubuntu-24.04，准备
    `python3-yaml`，运行 `bash script/ci/check-workflows.sh`）；更新顶部「另有六条」→
    「另有七条」与作业说明。
  - 接入 `.github/workflows/release-preflight.yml`：静态门禁新增 `workflows` 步骤
    （`continue-on-error: true`，id=`workflows`，准备 PyYAML 后运行脚本），纳入 Summary
    env / verdict / 表格；更新静态门禁注释。
  - 同步 `.trellis/spec/backend/quality-gates.md`（Scope/Trigger、Signatures、错误矩阵、
    Tests Required 与断言计数）与 `CHANGELOG.md` `## Unreleased` 条目。

## Out of Scope

- 不修改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock`、6 处版本钉死点取值。
- 不改 `docs.yml` 触发路径、不改任何 workflow 的运行逻辑/内容（除 H3 接入与本轮描述）。
- 不执行预检/预演/正式发布动作；不放宽既有 check-docs/examples/helm 校验。

## Acceptance Criteria

- [ ] README、`release-artifacts.md` 的预检描述与 `release-preflight.yml` 实际段一致（含
      docs/helm/examples/workflows）。
- [ ] `distribution.md` 的 `docs.yml` 触发契约不再要求 `README.md`，与实际 paths 一致，
      保留 `CHANGELOG.md` 与显式 dispatch 例外说明。
- [ ] `check-workflows.sh` 正例 exit 0 并打印断言计数；反证（坏 YAML、未钉 SHA action、
      mdbook version/sha 不一致或缺失、setup-helm 不一致、toolchain 偏离、`qa-scheduled.yml`
      非 fuzz job 用 nightly）均 exit 1 且可定位；缺 PyYAML exit 2。
- [ ] CI 新增 `workflows` job；preflight Summary 含 WORKFLOWS 并纳入 verdict；YAML 可解析、
      action 仍全 40 位 SHA。
- [ ] `check-docs.sh --no-build`、`check-examples.sh`、`check-version-pins.sh`、`check-helm.sh`、
      `check-workflows.sh` 本地全绿；`git diff --check`；冷复核 0 Blocking/Should-fix；
      提交推送后 CI/Docs 全绿并归档。
