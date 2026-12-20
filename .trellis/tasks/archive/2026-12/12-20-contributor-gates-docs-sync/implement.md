# 执行计划：贡献者门禁文档同步

1. 编辑 `CONTRIBUTING.md`：表中新增 contrib 示例与 workflow 固定点两行（与 helm 行风格一致）。
2. 编辑 `.github/pull_request_template.md`：追问清单补 `check-version-pins.sh`、
   `check-examples.sh`、`check-workflows.sh` 三项。
3. 编辑 `script/ci/check-docs.sh` 注释（不改逻辑）：扫码范围 `仓库根 *.md` 与文件头说明准确列出
   实际根目录 markdown。
4. 编辑 `.trellis/spec/backend/quality-gates.md` Tests Required 第 7 条预检清单补 `workflows`。
5. 验证：`git diff --check`、`bash script/ci/check-docs.sh --no-build`、
   `bash script/ci/check-workflows.sh`、`bash script/ci/check-examples.sh`、
   `bash script/ci/check-version-pins.sh`、`bash -n script/ci/check-docs.sh`；提交推送后等 CI/Docs
   与归档 CI 全绿。
