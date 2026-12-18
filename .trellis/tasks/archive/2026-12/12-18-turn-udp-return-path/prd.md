# 多实例明文 UDP TURN 入口回推

## Goal

让多实例（`--cluster-listen`）下的**明文 UDP TURN** data plane 与 TLS/DTLS/TCP 一样经由**入口实例**回推：peer→client 的 `Data indication` / `ChannelData` 从入口实例的监听 UDP socket 发出，源 IP 等于客户端发送目标（入口）IP。这样 A 形态（每实例独立公网 IP 直连、无 LB）下，入口 ≠ owner 的 connected UDP 客户端不再丢回程。

实现来源：EXVlan 提案 `docs/issues/feat-turn-udp-cross-instance-return-path.md`（已复核成立，commit `1778b3e`）。

## Requirements

- **R1 入口回推**：入口实例收到明文 UDP 请求并转发给 owner 时，把入口本地监听地址（IP+端口）随请求带给 owner；owner 创建的 allocation 的 client sink 记录该入口；该 allocation 的 peer→client 数据统一经入口实例的同一 UDP socket `send_to(client)` 发出（源地址 = 入口监听地址）。
- **R2 无状态/安全**：不新增需要清理的持久化入口会话表；入口收到回推帧时校验「发送方 == 该 `(client, UDP, 入口本地端口)` 的 owner」且本地确实绑定了该入口地址，不满足则丢弃并记日志（不 panic、不发送）。内部帧继续受 `--cluster-secret` HMAC 保护。
- **R3 协议版本**：内部 REQUEST/PUSH_DATA payload 携带完整入口本地地址（不再只有端口），新增 `PushClientUdp` 帧；`HELLO_VERSION` 升到 3，混版本成员启动即拒绝（静态成员表，版本变更需全组升级）。
- **R4 兼容性**：不写 `--cluster-*` 的单实例路径逐字节不变；TLS/DTLS/TCP 现有 `Remote + PUSH_CLIENT` 路径不变；RFC 6062 不变；`dead-owner → 500` 与 `Refresh(0)` 立即释放语义不变；`frozen` 与既有 lab/单测全部保持绿。
- **R5 覆盖**：新增单测与 lab 回归，覆盖「connected UDP 客户端连入口 B、owner 是 A，peer 回包从入口 B 源地址到达」；原有 `multi-instance-udp/tcp/tcp-relay/tls/dtls` 全绿。
- **R6 文档/契约**：`docs/book/src/turn.md` 更新部署前提（A 形态明文 UDP TURN 已支持入口回推，回程源=入口）；`.trellis/spec/backend/turn.md` 更新协议（HELLO v3、payload、`PushClientUdp`、安全校验）；`CHANGELOG.md` 的 `Unreleased` 记录变更与升级注意（集群全组同版本重启）。

## Non-goals

- 不恢复多实例下的 `--alt-listen` / RFC 5780 CHANGE-REQUEST；不解决每实例 IPv6 TURN；不做成员在线迁移；不新增公开指标名（避免扩大指标契约；用既有 debug 日志）。

## Acceptance Criteria

- [ ] `cargo fmt --all -- --check` 通过。
- [ ] `cargo clippy --all-targets --all-features -- -D warnings` 通过。
- [ ] `cargo test --all-features` 全绿（含新增 UDP 回推单测；macOS 无 `127.0.0.2` 时相关单测按既有约定显式 skip）。
- [ ] `bash script/ci/check-docs.sh --no-build` 通过；`bash script/ci/check-version-pins.sh` 通过（版本不 bump 时保持 6 处一致）。
- [ ] `bash script/lab/rstun-turn.sh --only multi-instance-udp` 通过且包含「connected UDP 客户端跨入口收到 owner 回包（源=入口）」断言；`multi-instance-tcp`、`multi-instance-tcp-relay`、`multi-instance-tls`、`multi-instance-dtls` 通过（本机有 `127.0.0.2` 时）。
- [ ] 单实例默认路径向后兼容：不写 `--cluster-*` 的响应字节不变（`frozen` 不变 / 原有单测不回归）。
- [ ] 文档与 spec 已更新：A 形态明文 UDP TURN 不再列为限制（改为入口回推说明）；HELLO v3 与混版本升级注意写入；CHANGELOG Unreleased 更新。
- [ ] 提案 `docs/issues/feat-turn-udp-cross-instance-return-path.md` 状态更新为已实现/闭环（附提交范围）。
