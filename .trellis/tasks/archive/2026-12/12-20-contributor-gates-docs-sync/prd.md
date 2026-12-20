# 第六轮：同步贡献者门禁文档与 check-docs 扫描注释

## Goal

把前几轮新增但未进入贡献者入口的门禁（`check-examples.sh`、`check-workflows.sh`）同步到
`CONTRIBUTING.md` 与 `.github/pull_request_template.md`，并修正 `check-docs.sh` 扫描范围注释、
`quality-gates.md` 预检测试清单中的 `workflows` 遗漏。

## Requirements

- `CONTRIBUTING.md`「改了这些文件还要跑对应脚本」表新增：
  - `contrib/{k8s,docker}/**` 示例 → `bash script/ci/check-examples.sh`（含失败语义提示可简写）；
  - `.github/workflows/**` → `bash script/ci/check-workflows.sh`（action SHA / mdbook /
    setup-helm / rust toolchain 固定点）。
  - 保持 SOURCE 的 Markdown 链接/代码块无误（`check-docs.sh` 扫描本文件）。
- `.github/pull_request_template.md`「按改动面追加」清单补：
  - `bash script/ci/check-version-pins.sh`（版本号 / 镜像示例 / 部署清单）；
  - `bash script/ci/check-examples.sh`（`contrib/{k8s,docker}` 示例）；
  - `bash script/ci/check-workflows.sh`（`.github/workflows` 固定点 / 工具链）。
- `script/ci/check-docs.sh` 扫描范围注释与实现一致：仓库根 `*.md` 实际包含
  `README.md` / `SECURITY.md` / `CONTRIBUTING.md` / `CHANGELOG.md` / `AGENTS.md`（不改扫描逻辑）。
- `.trellis/spec/backend/quality-gates.md` Tests Required 第 7 条中的 preflight 静态门禁列表由
  `docs`/`helm`/`examples` 补齐为 `docs`/`helm`/`examples`/`workflows`（与第 8 条/Summary 一致）。
- 不改 workflow 逻辑、不改 `check-*.sh` 运行逻辑（仅注释）、不改版本钉死点/源码/helm。

## Acceptance Criteria

- [ ] `CONTRIBUTING.md`、PR 模板均出现 `check-examples.sh`、`check-workflows.sh`（PR 模板另含
      `check-version-pins.sh`），格式与既有条目一致。
- [ ] `check-docs.sh` 顶部/扫描范围注释准确描述仓库根 `*.md` 实际范围；脚本行为零变化。
- [ ] `quality-gates.md` 预检静态门禁列表四处一致（docs/helm/examples/workflows）。
- [ ] `bash script/ci/check-docs.sh --no-build`、`bash script/ci/check-workflows.sh`（416 断言）、
      `bash script/ci/check-examples.sh`、`bash script/ci/check-version-pins.sh`、`git diff --check`
      全绿；提交推送后 CI/Docs/归档 CI 全绿。
