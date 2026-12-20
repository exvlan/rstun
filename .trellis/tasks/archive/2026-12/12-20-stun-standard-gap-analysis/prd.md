# 对比标准 STUN server 盘点缺口（RFC 5389/8489 + RFC 5780 + coturn 分层）

## Goal

以标准 STUN 协议与 coturn 的 STUN 能力为基准，对当前 `rstun` 的 STUN 侧实现、文档与测试
做一次**只读、可溯源**的差距盘点：明确哪些已经支持、哪些只是部分支持、哪些是刻意不做、
哪些是真正缺口，并给出优先级建议，供后续是否开实现任务决策。

## Requirements

- **基准分层**（用户已确认「都做」）：
  1. **RFC 5389 / RFC 8489（STUN 协议标准）**：message 编解码、Binding 请求/响应、属性与
     顺序、错误码、短期/长期认证、`MESSAGE-INTEGRITY-SHA256` / `PASSWORD-ALGORITHM(S)` /
     `USERHASH`、nonce/security features、FINGERPRINT、TCP 分帧与行为；逐项对照当前
     `docs/book/src/protocol.md`、`auth.md`、`README.md`、`src/**` 与测试。
  2. **RFC 5780（NAT 行为发现）**：四地址布局、`CHANGE-REQUEST`、`RESPONSE-ORIGIN`、
     `OTHER-ADDRESS`、`RESPONSE-PORT`、`PADDING`、攻击面/限速、集群 `--alt-peer` 联邦与
     已知限制。
  3. **coturn STUN 侧能力**：以 coturn 官方文档/README 为对照，覆盖 STUN 相关监听/协议/
     认证/安全/运维配置能力；TURN/多租户等非 STUN 能力只做边界标注，不算 STUN 缺口。
- **产出文档**：写入任务 `research/` 下的研究文档，至少包含：
  - 执行摘要（Top 缺口 / 是否值得做 / 建议优先级）；
  - 分层对照表：每行含「标准/条款或 coturn 能力」、「当前状态」（已支持 / 部分支持 /
    未实现（刻意不做）/ 未实现（缺口）/ 待验证）、「证据」（`file:line`、测试名、命令输出
    或 RFC/coturn 章节）、「影响/建议」；
  - 明确区分「标准允许偏离 / 本项目范围声明」与「真实缺口」；
  - 引用来源（RFC 编号/章节、coturn 文档位置/版本、仓库文件与测试）。
- **只读纪律**：不改 `src/**`、`docs/**`、`contrib/**`、`Cargo.toml`/`Cargo.lock`、workflow、
  已发布产物；只允许写任务目录内 `prd.md` / `implement.md` / `research/**` / `task.json`。
- **证据门槛**：判定「已支持/部分支持/未实现」必须有可复核证据；仅凭记忆或二手转述的标
  「待验证」并说明缺什么证据。可运行只读检查/测试来确认行为，但不得改代码。

## Out of Scope

- 不实施任何协议修复或新功能（后续另开实现任务）。
- 不做完整 TURN（RFC 8656）/ RFC 6062 能力审计（仅在 coturn 对照中标注边界，避免与 STUN 缺口混淆）。
- 不做合规认证、性能基准、第三方安全审计或正式发布。
- 不改 `docs/perf.md` 历史快照与 `CHANGELOG.md` 历史条目。

## Acceptance Criteria

- [x] 研究文档同时覆盖 RFC 5389/8489、RFC 5780、coturn STUN 三类基准，且每条结论有证据
      （`file:line` / 测试名 / 命令 / RFC 章节 / coturn 文档来源）。
- [x] 明确列出「已支持」「部分支持」「未实现（刻意不做）」「真实缺口」「待验证」，
      不把范围声明里的刻意不做误报成缺口。
- [x] 执行摘要给出 Top 缺口与优先级建议（如 P0/P1/P2 或「建议做 / 可选 / 不建议」），
      并说明与现有「小规模 STUN/TURN」定位的取舍。
- [x] 任务完成后归档；工作区除任务目录（及既有已发布状态）外无代码/文档改动。
