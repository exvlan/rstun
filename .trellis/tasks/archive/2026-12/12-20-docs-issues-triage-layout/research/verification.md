# 验证证据：docs/issues 三分区整理

日期：2026-12-20

## 改动

- `git mv docs/issues/feat-turn-udp-cross-instance-return-path.md` →
  `docs/issues/closed/feat-turn-udp-cross-instance-return-path.md`（文件名与正文不变；git 识别为
  rename，历史保留）。
- 新增 `docs/issues/README.md`（目录范围、三分区规则、当前统计 Open 0 / Active 0 / Closed 1、
  Closed 相对链接、复核命令）。
- 新增 `docs/issues/RENAME.md`（Issues 列表 Open/Active/Closed + 统计 + 旧→新路径映射 +
  目录约定/分桶规则 + 查询命令）。
- 更新 `docs/issues/TEMPLATE.md`（命名与三分区 / 移动纪律，保留原有提案头部结构）。
- 更新 `CHANGELOG.md` `## Unreleased`（新增 `docs/issues 三分区整理` 条目；待发布段内旧路径引用
  改为 `closed/` 新路径）。归档任务中的旧路径保留，由 `RENAME.md` 解析。

## 本地验证

```text
$ find docs/issues -maxdepth 2 -print | sort
docs/issues
docs/issues/closed
docs/issues/closed/feat-turn-udp-cross-instance-return-path.md
docs/issues/README.md
docs/issues/RENAME.md
docs/issues/TEMPLATE.md

$ 相对链接检查（README/RENAME/TEMPLATE）
BAD_LINKS: []

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-workflows.sh
✓ check-workflows: 416 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain 固定点）

$ git diff --check
（exit 0）
```

旧路径残留检查（排除 `.trellis/tasks/archive/`）：仅出现在 `docs/issues/README.md`/`RENAME.md`
的旧→新映射登记、本任务 PRD/implement 与 CHANGELOG 本次整理说明；无活文档悬空引用。

## 远端 CI（提交 `35be843`）

- CI run `50578121537`（https://github.com/exvlan/rstun/actions/runs/50578121537）：success（含 `workflow pins`、`docs` 等全部作业）。
- Docs run `50578121546`（https://github.com/exvlan/rstun/actions/runs/50578121546）：success。
- Schedule guard run `50578121530`：success。
