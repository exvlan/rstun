# 执行计划：docs/issues 三分区整理

1. `mkdir -p docs/issues/closed`，`git mv docs/issues/feat-turn-udp-cross-instance-return-path.md docs/issues/closed/`。
2. 新增 `docs/issues/README.md`（索引 + 分区说明 + 相对链接 + 复核命令）。
3. 新增 `docs/issues/RENAME.md`（Issues 列表 + 旧→新路径映射 + 目录约定）。
4. 更新 `docs/issues/TEMPLATE.md`（命名与三分区/移动纪律）。
5. 更新 `CHANGELOG.md` `## Unreleased`：新增条目，并把待发布段旧路径引用改为 `closed/` 新路径。
6. 验证：`grep` 确认活文档无旧路径遗漏、README 相对链接存在、
   `bash script/ci/check-docs.sh --no-build`、`bash script/ci/check-workflows.sh`、
   `git diff --check`、`git status --short`；提交/推送后归档任务。
