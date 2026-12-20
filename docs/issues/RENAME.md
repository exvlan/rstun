# docs/issues Issues 列表与重命名索引（RENAME）

> 日期：2026-12-20（首次目录整理，类似 GitHub Issues 列表展示）｜ 适用：本工作区 `docs/issues/`（`/data/project/rstun`）

> 说明：本文件是 `docs/issues/` 的 **Issues 列表**（按 Open / Active / Closed 分区）兼 **旧路径 → 新路径（RENAME）索引**；旧引用（历史文档 / 归档任务 / 提交记录 / 历史快照）可通过本索引查新位置。

> 同步：本规范已写入全局记忆（`/root/.config/opencode/AGENTS.md` §2/§2.1）与 `docs/issues/TEMPLATE.md`、`docs/issues/README.md`。

## 统计

- 现有提案文档：**1** 篇
- 🟢 **Open（根目录 `docs/issues/*.md`）**：**0** 篇（新增提案 / 待推进；新提案先放这里）
- 🔵 **Active（`docs/issues/active/`）**：**0** 篇（当前推进）
- ⚪ **Closed（`docs/issues/closed/`）**：**1** 篇（已实施 / 已修复 / 已解决 / 不成立 / 撤销 / 归档参考）
- 支撑文件：`README.md`、`TEMPLATE.md`、`RENAME.md`（本列表 / 索引）；附随补丁：`docs/issues/patches/`（根目录 `patches/`，不随提案移动）。

## 🟢 Open（新增提案 / 待推进） · 0

| 状态 | 类型 | 标题 | 状态摘要 | 路径（旧 → 现） | 更新 |
|---|---|---|---|---|---|
| — | — | 无（新提案先落根目录 `docs/issues/`） | — | — | — |

## 🔵 Active（当前推进） · 0

| 状态 | 类型 | 标题 | 状态摘要 | 路径（旧 → 现） | 更新 |
|---|---|---|---|---|---|
| — | — | 无（开始实施 / 验证后移入 `docs/issues/active/`） | — | — | — |

## ⚪ Closed（已闭环） · 1

| 状态 | 类型 | 标题 | 状态摘要 | 路径（旧 → 现） | 更新 |
|---|---|---|---|---|---|
| ⚪ closed | `feat` | [多实例 TURN 明文 UDP 的 owner→client 数据面应经入口回推（PUSH_CLIENT）](closed/feat-turn-udp-cross-instance-return-path.md) | 状态：已实现 · 已随 26.410.109 正式发布（2026-12-18 合入：`3d12c0d` / `876e2fd`；post-release-verify 14/14） | `docs/issues/feat-turn-udp-cross-instance-return-path.md` → `docs/issues/closed/feat-turn-udp-cross-instance-return-path.md` | 2026-12-20 |

## 目录约定（分桶规则）

- **`docs/issues/*.md`（根目录）= 新增提案（open）**：新提案一律先落在根目录，命名 `{bugs,fix,feat,refactor,note,rootcause}-[name].md`，状态行保持单一真源；待分诊 / 待排期 / 待 owner 决策期间保持 open。
- **`docs/issues/active/` = 当前推进**：已有活跃任务 / 当前正在实施、验证或待合并的提案；移入时保持文件名不变，并在此登记映射。
- **`docs/issues/closed/` = 已闭环**：已实施 / 已修复 / 已解决 / 已闭环 / 已完成 / 不成立 / 撤销 / 废止 / 已失效 / 归档参考类提案；移入时保持文件名不变，并在此登记映射；附随补丁统一放根目录 `docs/issues/patches/`（不随提案移动）。
- **移动规则**：状态变化（open → active → closed）时用显式文件路径移动（`git mv`/编辑），禁止删除历史；同步更新本 `RENAME.md`、`README.md` 相对链接与必要的活文档引用；`docs/archive/`、`docs/onboarding/history/`、`.trellis/tasks/archive/` 为历史/归档快照，可保留旧路径并靠本索引解析。
- **不改变**：提案正文与 `**状态**：` 行仍为状态单一真源；跨工作区提案仍按全局约定写入目标工作区 `docs/issues/`（新提案先放目标仓根目录），由目标仓 owner 复核提交。

> 复核命令（只读）：`find docs/issues -maxdepth 2 -type f | sort`；旧路径查询：`rg "<旧文件名>" docs/issues/RENAME.md`。
