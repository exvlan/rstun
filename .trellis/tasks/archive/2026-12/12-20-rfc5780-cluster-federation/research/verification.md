# 验证证据：RFC 5780 跨实例联邦（`--alt-peer`）

日期：2026-12-20
状态：实现与独立复核完成，本地门禁全绿，待提交/CI。

## 实现摘要

- `--alt-peer <ID>` + 显式 `--alt-port`（集群限定，需非空 `--cluster-secret`，与 `--alt-listen` 互斥；联邦启用要求唯一 concrete IPv4 `--listen`）。
- 有向置换环校验：2 实例互指 / 3 实例环 / 非法环（自指、缺目标、重复目标、alt_port 不一致、非参与者目标、重复 IP、通配等）启动拒绝。
- `HELLO_VERSION` 3 → 4（+10 字节联邦元数据）；v3 payload 在 v4 侧返回明确 `cluster HELLO version 3 is not supported (expected 4)`；重连 HELLO 必须匹配启动验证快照；非参与成员先启动时等待全环收敛后才接受联邦链路。
- 本地绑定：联邦成员追加绑定 `listen_ipv4:alt_port`（UDP STUN Binding only，跳过 TURN）；联邦 TCP Binding 不输出 RFC 5780 属性。
- 跨实例发射：新增 `FrameType::EmitBinding (0x0D)`；接收方校验已验证联邦 plan / 发送方身份 / 目标 socket 为 plan primary 或 alt / 载荷为合法 Binding 成功响应且 `RESPONSE-ORIGIN == target` / 大小上限；ACK 仅接受精确单字节 `[0]`。
- 失败语义：对端不可达/超时/拒绝时，需远端发射的路径从入口本地 socket 回 `500 Server Error` 并 warn；普通 Binding 与仅换端口仍可用。
- 文档/规范：`nat-discovery.md`、`turn.md`、`protocol.md`、`rate-limit.md`、`cli.md`、`README.md`、`.trellis/spec/backend/{turn,abuse-guard}.md`、`CHANGELOG.md`。
- Lab：`rfc5780-federation`（2 实例互指 + 直探 OTHER-ADDRESS + peer-down 500 + CLI 拒绝）与 `rfc5780-federation-ring`（3 实例环 `a→b→c→a` + peer-down 500）。

## 本地验证（最新一轮）

```text
cargo fmt --all -- --check                                  EXIT=0
cargo clippy --all-targets --no-default-features -- -D warnings   EXIT=0
cargo clippy --all-targets --all-features -- -D warnings          EXIT=0
cargo test --no-default-features                            340 passed; 0 failed
cargo test --all-features                                   349 passed; 0 failed
bash script/ci/check-docs.sh --no-build                     ✓ 18 markdown / 2 help / 52 flags / 20 metrics
bash script/lab/rstun-turn.sh --no-build --only rfc5780-federation
  passed: 6  failed: 0  skipped: 0  (32 federation + 8 peer-down assertions)
bash script/lab/rstun-turn.sh --no-build --only rfc5780-federation-ring
  passed: 3  failed: 0  skipped: 0  (48 ring + 8 peer-down assertions)
bash script/lab/rstun-turn.sh --no-build --only multi-instance-udp
  passed: 5  failed: 0  skipped: 0  (26 cross-instance assertions + LB + cleanup)
```

## 独立复核

- 首轮 `trellis-check` 指出并已修复：两套 feature clippy、v3/v4 线协议明确版本错误、重连快照与全环校验、非参与成员先启动收敛、EmitBinding ACK 严格单字节、接收端仅用已验证 plan、文档漂移、测试缺口、cli.md 无关 diff、唯一 concrete IPv4 校验。
- 第二轮 `trellis-check`：无 Blocking / Should-fix，仅 4 个 nit；已修复（rate-limit 表措辞、ring helper 检查顺序、失败校验替换 stale pending、测试标签）。
- 主会话复跑 fmt/clippy（lean/full）/tests（340/349）/check-docs/3 个 lab 全绿。
