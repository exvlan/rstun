# 按三分区规范整理 docs/issues

## Goal

落实 2026-12-20 全局 AGENTS §2/§2.1 的 `docs/issues/` 三分区规范：把已闭环提案移入
`docs/issues/closed/`（保持文件名不变），补 `docs/issues/README.md` 与
`docs/issues/RENAME.md`，更新模板与活文档引用；历史归档保持原路径，由 `RENAME.md` 解析。

## Requirements

- 用显式路径 `git mv` 将 `docs/issues/feat-turn-udp-cross-instance-return-path.md`
  移至 `docs/issues/closed/feat-turn-udp-cross-instance-return-path.md`，文件名与正文不变。
- 新增 `docs/issues/README.md`：说明本目录范围（本工作区提案；跨工作区提案写目标仓）、
  三分区规则（根目录=open、`active/`=推进中、`closed/`=已闭环、`patches/`=附随补丁）、
  当前提案统计（Open 0 / Active 0 / Closed 1）、相对链接与复核命令。
- 新增 `docs/issues/RENAME.md`：类似 GitHub Issues 的清单（Open/Active/Closed 分区，含类型、
  标题链接、状态摘要、旧→新路径、更新日期与统计）+ 目录约定（分桶规则）+ 查询命令。
- 更新 `docs/issues/TEMPLATE.md`：补命名与目录分区/移动纪律说明，保留原有提案结构。
- 更新 `CHANGELOG.md` `## Unreleased`：记录本次目录整理，并将待发布段中对旧路径的引用改为
  `closed/` 新路径。
- 不改 `docs/book`、`script/ci`、`src/**`、workflow、版本钉死点；归档任务/历史快照中的旧路径保留，
  由 `RENAME.md` 解析；不删除任何历史。

## Acceptance Criteria

- [ ] `docs/issues/closed/feat-turn-udp-cross-instance-return-path.md` 存在且文件名不变；
      仓库根 `docs/issues/` 不再有该提案文件。
- [ ] `docs/issues/README.md`、`docs/issues/RENAME.md` 存在，含 Open/Active/Closed 清单、
      统计、旧→新路径映射与三分区规则；README 相对链接可达。
- [ ] `docs/issues/TEMPLATE.md` 与全局 §2.1 一致。
- [ ] `CHANGELOG.md` `## Unreleased` 新增本次整理条目，活文档中无遗漏旧路径引用
      （归档任务允许保留）。
- [ ] `bash script/ci/check-docs.sh --no-build`、`bash script/ci/check-workflows.sh` 全绿；
      `git diff --check`；`git status` 仅本轮预期文件。
