# 问题提案索引（本工作区 rstun）

> 本目录存放**本工作区**（`rstun`）的问题提案（`bugs` / `fix` / `feat` / `refactor` / `note` / `rootcause`）。
> **跨工作区提案**写入**对应工作区**的 `docs/issues/`（新提案先放目标仓根目录），不在本目录留存。
> 模板见 [`TEMPLATE.md`](./TEMPLATE.md)。
>
> **目录分区（2026-12-20 起，规则见 [`RENAME.md`](./RENAME.md) 与全局记忆）**：
> - **根目录 `docs/issues/*.md` = 新增提案（open）**：新提案先放这里；待分诊 / 待排期 / 待 owner 决策期间保持 open。
> - **`active/` = 当前推进**：有活跃任务 / 正在实施、验证或待合并的提案。
> - **`closed/` = 已闭环**：已实施 / 已修复 / 已解决 / 已闭环 / 已完成 / 不成立 / 撤销 / 废止 / 失效 / 归档参考类提案。
> - **附随补丁**：统一放 `docs/issues/patches/`（根目录 `patches/`，不随提案移动）。
> - 旧路径 → 新路径映射见 [`RENAME.md`](./RENAME.md)（历史快照中的旧路径按此索引解析）；移动文件时同步更新本 README 链接与 `RENAME.md`。
>
> **状态**以各文件头部 `**状态**：` 行为单一真源，目录分区仅为工作流分区；移动时保持文件名不变，用显式路径移动（`git mv`/编辑），不删除历史。

## 当前提案

- 统计（2026-12-20）：**1** 篇 — Open **0** · Active **0** · Closed **1**
- 支撑文件：[`README.md`](./README.md)（本文件）、[`TEMPLATE.md`](./TEMPLATE.md)、[`RENAME.md`](./RENAME.md)（Issues 列表 + 旧→新路径索引）

### 🟢 Open（新增提案 / 待推进）

无。新提案先落根目录 `docs/issues/{bugs,fix,feat,refactor,note,rootcause}-[name].md`。

### 🔵 Active（当前推进）

无。开始实施 / 验证或有活跃任务后移入 `docs/issues/active/`（保持文件名不变并登记到 `RENAME.md`）。

### ⚪ Closed（已闭环）

| 类型 | 标题 | 状态摘要 | 路径（旧 → 现） | 更新 |
|---|---|---|---|---|
| `feat` | [多实例 TURN 明文 UDP 的 owner→client 数据面应经入口回推（PUSH_CLIENT）](./closed/feat-turn-udp-cross-instance-return-path.md) | 已实现 · 已随 26.410.109 正式发布（2026-12-18 合入：`3d12c0d` / `876e2fd`；post-release-verify 14/14） | `docs/issues/feat-turn-udp-cross-instance-return-path.md` → `docs/issues/closed/feat-turn-udp-cross-instance-return-path.md` | 2026-12-20 |

## 复核命令（只读）

```bash
find docs/issues -maxdepth 2 -type f | sort
rg "feat-turn-udp-cross-instance-return-path" docs/issues/RENAME.md
```
