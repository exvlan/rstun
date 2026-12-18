# 实施计划：多实例明文 UDP TURN 入口回推

## 步骤（按序）

1. **协议与类型（`src/cluster.rs`、`src/turn.rs`）**
   - `HELLO_VERSION` 2 → 3；
   - 新增 `FrameType::PushClientUdp = 0x0C`（含 `from_byte`/`as_byte` 映射）；
   - `encode_payload`/`decode_payload`：`listen_port(2)` 改为完整 `entry_local` endpoint，更新注释；
   - `RemoteSink` 改为 `Stream { peer, session }` / `Udp { peer, local }`；
   - `ClientSink` 新增 `UdpRemote { cluster, entry, local }` + `Debug` 分支；
   - `Allocate` 的 UDP 分支按 `RemoteSink::Udp` 选 `UdpRemote`，否则维持本地 `Udp`；
   - TCP/TLS/DTLS 分支匹配 `RemoteSink::Stream`（其它情况走防御性 500）；
   - `forward_request`/`push_to_owner` 传完整 `local`（不再 `.port()`）；
   - `send_to_client` 处理 `UdpRemote`（经 `cluster.push_client_udp`）。

2. **集群收发（`src/cluster.rs`）**
   - `Cluster::push_client_udp(entry, client, local, payload) -> bool`：打包两 endpoint + bytes，
     `send_sync(entry, PushClientUdp, 0, body)`；
   - `execute_request`：解码 `entry_local`；`owner_local` 用其端口；依据 `session`/`transport` 构造
     `RemoteSink::Stream` 或 `RemoteSink::Udp`（保持旧的无 peer 行为）；
   - `execute_push`：适配新 `decode_payload` 返回；继续用 `owner_local`；
   - `serve_inbound_frame` 新增 `PushClientUdp => deliver_push_client_udp(...).await`；
   - `deliver_push_client_udp`：解码、校验 sender == `owner_for(NodeKey(client, Udp, entry_local))`、
     `context.socket_for(entry_local)` 存在、`socket.send_to(bytes, client)`；失败只记 debug/warn；
   - 不新增指标名，不改 `Hello` 字段（版本号即区分）。

3. **测试（`src/cluster/tests.rs`、`src/turn/tests.rs`）**
   - 单元：payload 往返（IPv4/IPv6、entry_local 完整地址），帧 round-trip 含 `PushClientUdp`；
   - 单元：`deliver_push_client_udp` 错误 sender 被丢弃、未知 local socket 被丢弃、正确 sender 经绑定
     UDP socket 发到 client（可用 loopback 临时 UDP socket 断言源地址）；
   - 端到端（`turn::tests`，复用 `ClusterPair`）：选一个 client 端口使 owner 与 entry 不同，
     用 **connected** UDP socket 连入口；Allocate/CreatePermission 后 peer 发回包，断言：
     - 客户端收到 Data indication / ChannelData；
     - 收到的源地址 IP = 入口 IP（`recv_from` 或 connected socket recv）；
     - 既有 `cluster_send_and_channel_data_are_relayed_from_a_non_owner` 仍通过（若源地址断言需要，
       适配为入口源地址）。
   - 更新既有测试中 `encode_payload(..., 3478, ...)`、`RemoteSink` 构造、`HELLO_VERSION` 引用。

4. **lab（`script/lab/rstun-turn.sh` / `rstun-turn-probe.py`）**
   - 在 `multi-instance-udp` 增加 connected UDP 跨入口断言（或 probe 增加 mode）：client `connect`
     入口 B（owner=A 的 5 元组）→ Allocate 经 B 转发 → permission/Send → peer 回包 → 客户端收到且
     `recv` 不超时（connected socket 只接受入口源地址，天然断言源 IP）。
   - 保持原先跨实例断言/非 connected 行为/负载均衡子项不变。

5. **文档与契约**
   - `docs/book/src/turn.md`：部署前提改写（明文 UDP TURN 现在经入口回推，回程源=入口；注明入口
     绑定创建入口、`--alt-listen` 仍不支持、HELLO v3 升级需全组重启）。
   - `.trellis/spec/backend/turn.md`：协议节补 `PushClientUdp`/payload `entry_local`/HELLO v3/安全校验；
     C1 部署前提改为「A 形态已支持（入口回推）」。
   - `CHANGELOG.md` `## Unreleased` 增加条目与升级注意。
   - 提案 `docs/issues/feat-turn-udp-cross-instance-return-path.md` 状态更新为已实现（列出提交/验证）。

6. **验证（全部要真跑）**
   ```bash
   cargo fmt --all -- --check
   cargo clippy --all-targets --all-features -- -D warnings
   cargo test --all-features
   # 至少多实例相关：
   bash script/lab/rstun-turn.sh --only multi-instance-udp
   bash script/lab/rstun-turn.sh --only multi-instance-tcp
   bash script/lab/rstun-turn.sh --only multi-instance-tcp-relay
   # full 构建下（如本机可跑）：
   bash script/lab/rstun-turn.sh --tls --only multi-instance-tls
   bash script/lab/rstun-turn.sh --dtls --only multi-instance-dtls
   bash script/ci/check-docs.sh --no-build
   bash script/ci/check-version-pins.sh
   ```
   （以本机是否存在 `127.0.0.2` / `127.0.0.3` loopback 别名为准；无别名时相关项显式 skip。）

## 回滚点

- 仅改代码：`git restore -- src/cluster.rs src/turn.rs src/cluster/tests.rs src/turn/tests.rs script/lab/rstun-turn.sh script/lab/rstun-turn-probe.py docs/book/src/turn.md .trellis/spec/backend/turn.md CHANGELOG.md docs/issues/feat-turn-udp-cross-instance-return-path.md`；
- 不做 `git checkout .` / `git reset --hard` / `git clean`；不触碰其它任务文件。

## 验收门槛

- 新 connected UDP 跨入口断言真正复现旧失败（修复前失败/修复后通过），并断言源 IP=入口；
- 既有 cluster/TLS/DTLS/RFC 6062 测试与 lab 全绿；单实例 `frozen` 不受影响；
- 独立复核（冷上下文）检查：协议 v3 混版本拒绝、sender owner 校验、无状态清理、无新增指标泄漏、
  IPv4/IPv6 endpoint 编码、文档/spec 同步。
