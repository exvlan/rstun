# 提案模板（docs/issues）

> 跨工作区提案单一真源位于目标仓 `docs/issues/{bugs,fix,feat,refactor,note,rootcause}-<name>.md`。
> 提出方不留副本；对端先独立复核，再按目标仓规范实施。目标仓 owner 负责复核与 git 提交。
>
> **命名与目录分区（2026-12-20 起，规则见 [`RENAME.md`](./RENAME.md) 与全局记忆）**：
> - **新建提案（open）**：先写入根目录 `docs/issues/{bugs,fix,feat,refactor,note,rootcause}-<name>.md`（bug=缺陷 / fix=修复 / feat=功能，`name` 为短横线英文或主题简写）；本目录根下的 `*.md` 即新增提案（open）。
> - **当前推进**：开始实施 / 验证 / 有活跃任务后，移动到 `docs/issues/active/`。
> - **已闭环**：已实施 / 已修复 / 已解决 / 不成立 / 撤销 / 废止 / 失效 / 归档参考后，移动到 `docs/issues/closed/`（附随补丁放 `docs/issues/patches/`，不随提案移动）；不删除历史。
> - **移动纪律**：每次移动保持文件名不变，用显式路径移动（`git mv`/编辑），更新 `docs/issues/RENAME.md`（旧路径→新路径索引）与 `docs/issues/README.md` 链接；`docs/archive/`、`docs/onboarding/history/`、`.trellis/tasks/archive/` 可保留旧路径并通过 `RENAME.md` 解析。
> **使用**：新建提案时复制本模板，保留「头部、问题、根因、方案、验证、涉及文件」结构。

## 头部
- 状态：待复核 / 已确认 / 部分成立 / 不成立 / 已实施
- 范围：后端 / 前端 / 跨工作区
- 关联：提出方工作区 + 提出方跟踪任务路径
- 日期：

## 问题
## 根因
## 方案
## 验证
## 涉及文件
