# 修复发布预检的测试与 lab 漂移

## Goal

修复 `26.411.100` 发布准备的只读预检阻断：修正 TURN lab 探针的跨连接 nonce 复用、pion/webrtc-stun 的 PADDING 固定开销断言、以及 `frozen` 对照基线，随后重跑受影响 lab、推送修复并通过 `release-preflight`（当前版本 `26.410.111`），最后执行只读的 `release-prep` 预演（目标版本 `26.411.100`，`dry_run=true`）。

本任务不 bump 版本、不打 tag、不执行 `dry_run=false`、不触发正式发布。

## Context

`release-preflight` run `50869796585`（`HEAD=9e6a34f`，输入 `26.410.111`）失败项：

- `interop all`：`pion/padding`、`webrtc-stun/padding` 失败（40 通过 / 2 失败）。
- `TURN lean`：`tcprelay`、`tcp-relay-passive`、`multi-instance-tcp-relay`（8/8 尝试）、`multi-instance-tcp-relay-passive`、`frozen`、`coturn` 失败。

根因证据见 `research/diagnosis.md`：三处均为测试/lab/规格漂移，无证据表明存在运行期功能回退。

## Requirements

### R1. TCP relay 探针按连接隔离 nonce

- `ConnectionBind` 在数据连接上收到 `401` 时，挑战返回的新 nonce 只属于该数据连接；不得覆盖控制连接的 `probe.nonce`。
- 控制连接上的后续 `Refresh(LIFETIME=0)` 必须继续使用控制连接自己的 nonce。
- `build_request` 需要支持为单次请求传入 nonce（或等价机制），并让出站/被动两条 RFC 6062 流程共用去重的 `ConnectionBind` 重挑战逻辑。
- 必须同时兼容 rstun（nonce 绑定源 `IP:port`）与 coturn（同一客户端流程输出逐行一致）。

### R2. PADDING 断言适配 RFC 5780 固定开销

- `pion` 与 `webrtc-stun` 的 `padding` 用例运行在带 `--alt-listen` 的实例上；P1 合规修改后 RFC 5780 成功响应额外带 `MAPPED-ADDRESS`（固定 +12 字节）。
- 把响应相对请求的增长上界从 `+64` 调整为 `+76`（补 P1 新增 `MAPPED-ADDRESS` 12B；实测当前增长 +68、余 8B），并在注释/失败信息中说明该固定开销来自 `MAPPED-ADDRESS`。
- 保持放大防护：若 `PADDING` 值被复制/放大，增长会远超上界并失败；不得删掉该断言或改成无条件通过。

### R3. `frozen` 基线推进到 P1 之后

- 默认 `FROZEN_BASE` 从 `cad4fa2` 推进到 P1 合规提交 `231bdaa`：P1 有意将无 alternate 计划的 UDP `CHANGE-REQUEST` 从 `200` 改为 `420 + UNKNOWN-ATTRIBUTES(0x0003)`，旧基线必然在请求 #6 产生预期差异。
- 同步 `script/lab/rstun-turn.sh` 头注释/内联注释与 `.trellis/spec/backend/turn.md` 中的基线值与说明。
- 不改变任何运行期响应字节；`frozen` 仍对 3 组配置 × 17 请求逐字节比较。

### R4. `tcp-relay-passive` 不再以 `turnutils_uclient -P/-T` 作为判据

- 复现确认：探针修好后进入 `run_tcp_relay_passive` 的 `uclient -P/-T`；coturn 4.6.1 在新建 TCP 数据连接上复用控制连接 nonce，rstun 按 RFC 8489 源 `IP:port` 绑定返回 `401`，uclient 不重试，打印 `connection bind error 0` 后挂起/循环刷日志（本地曾写出 52 GiB 日志）。
- 不修改运行期 nonce 绑定行为；lab 不再调用 `uclient -P/-T`，由自带 Python 探针覆盖 RFC 6062 出站/被动两半与双向裸字节。
- 更新 `script/lab/rstun-turn.sh`、`script/lab/rstun-turn-probe.py` 注释、`README.md`、`docs/book/src/turn.md` 与 `.trellis/spec/backend/turn.md`，如实记录该互操作限制。
- 保留 `tcp-relay-passive` 的探针断言数 ≥14、`LIFETIME=0` 后 relay 监听清理断言；不得以放宽运行期契约换取 uclient 通过。

### R5. 验证与发布前门禁

- 本地通过受影响 lab：`pion`、`webrtc-stun`、`tcprelay`、`tcp-relay-passive`、`multi-instance-tcp-relay`、`frozen`、`coturn`，以及脚本语法检查与 `git diff --check`。
- 独立冷复核：`0 Blocking / 0 Should-fix` 后才提交；只按显式文件清单提交并推送 main，确认 CI、Docs（如触发）、Schedule guard 全绿。
- 重跑 `release-preflight.yml`，输入必须是当前 `Cargo.toml` 版本 `26.410.111`；必须 Summary = PASS。
- 预检全绿后 dispatch `release-prep.yml`，输入目标 `26.411.100` 且 `dry_run=true`；核对 Preview 仅涉及约定 9 个文件，远端无 commit/tag/dispatch/Release 变化。
- 把预检与预演 run 链接、关键结论、本地证据写入任务 `research/verification.md`；正式发布仍需用户明确确认，不在本任务执行。

## Constraints

- 不修改 `src/**`、workflow、版本钉死点、`Cargo.toml`、`Cargo.lock` 或已归档任务。
- 不弱化协议契约；不改响应字节、监听、指标、默认行为（包括不改 nonce 源 `IP:port` 绑定）。
- 不执行 `release-prep dry_run=false`、不 push tag、不创建 Release、不发布 crate/镜像。
- 保留失败预检证据摘要在任务文档中，不往仓库写入 `/tmp` 临时大日志。
- 回滚只按显式文件清单处理，禁止工作区级破坏操作。

## Acceptance Criteria

- [ ] `rstun-turn-probe.py` 中数据连接 `ConnectionBind` 的 nonce 不再溢写到控制连接，两条 TCP relay 流程均通过。
- [ ] `pion`、`webrtc-stun` 的 `padding` 断言包含 RFC 5780 `MAPPED-ADDRESS` 固定开销且仍能检出 PADDING 放大。
- [ ] `FROZEN_BASE` 默认值为 `231bdaa`，相关脚本注释与 `.trellis/spec/backend/turn.md` 同步。
- [ ] `tcp-relay-passive` 不调用 `uclient -P/-T`，探针覆盖两半且无日志失控；README/docs/spec 与实际判据一致。
- [ ] 本地受影响 lab 全部通过，脚本语法/`git diff --check` 通过。
- [ ] 独立冷复核无 Blocking / Should-fix。
- [ ] 修复提交已推送，main 上 CI / Schedule guard 全绿。
- [ ] 新的 `release-preflight` run（`version=26.410.111`）Summary = PASS。
- [ ] `release-prep` run（`version=26.411.100`, `dry_run=true`）成功，Preview 恰好 9 个文件且无远端写操作。
- [ ] `research/verification.md` 记录本地/CI/预检/预演证据与正式发布剩余确认门。
