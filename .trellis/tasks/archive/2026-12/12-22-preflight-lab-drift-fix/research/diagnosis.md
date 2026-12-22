# 预检失败诊断（run 50869796585）

- 日期：2026-12-22
- 基线：`HEAD=origin/main=9e6a34f`
- 预检输入版本：`26.410.111`（当前 `Cargo.toml`）
- Run：https://github.com/exvlan/rstun/actions/runs/50869796585
- 失败段：`interop all`、`TURN lean`；其余段（版本钉死点、tests/clippy/fmt、docs、helm、examples、workflows、TURN full、SBOM、deb、brew、publish dry-run）均 success。

## 1. TCP relay 探针跨连接覆盖 nonce（影响 5 项 + coturn 对比）

失败输出（preflight artifact `tcprelay-probe.log`）：

```text
ok: challenge code=401
ok: tcp-allocate code=None software=True
ok: tcp-allocate-has-no-connection-id
ok: connect code=None connection-id=yes
ok: connect-has-no-software coturn alignment: Connect ok is CONNECTION-ID + MESSAGE-INTEGRITY
ok: connect-source-is-the-relay-address source-port-matches-relay-port=True
ok: connection-bind code=None software=True
ok: client-to-peer-bytes bytes=12
ok: peer-to-client-bytes bytes=12
FAIL: refresh-0
FAIL: lifetime-zero-closes-the-peer-data-connection
```

- `tcp-relay-passive-probe.log` 同样只失败 `refresh-0` 与 `lifetime-zero-closes-the-inbound-data-connection`。
- `multi-instance-tcp-relay` 8 次尝试全部 exit 1；`multi-instance-tcp-relay-passive` 同因。
- `coturn-coturn-tcprelay.log` 全部 `ok`，而 `coturn-rstun-tcprelay.log` 在上述两行失败，diff 仅这两行。
- rstun 服务端日志：`authentication counters authenticated=3 unauthorized=3 stale_nonce=0 bad_request=0`，对应控制面初始 challenge 401、Allocate/Connect 认证成功、ConnectionBind 首次 401 重试成功、最后控制连接 Refresh 被 401。
- 根因（`script/lab/rstun-turn-probe.py`）：`ConnectionBind` 循环在 401 后执行 `probe.nonce = probe._nonce(attributes)`，把绑定到新数据连接源 `IP:port` 的 nonce 写回共享 `probe.nonce`。后续控制连接 `Refresh(LIFETIME=0)` 沿用它，违反 RFC 8489 nonce 源绑定，被服务端 401 拒绝。coturn 不绑定源端口，所以对比通过。

## 2. pion/webrtc-stun padding 断言上界过期

- 失败项：`pion/padding`、`webrtc-stun/padding`（均见 `test/interop/...` 的 `padding` 分支）。
- 两测试启动的 rstun 实例带 `--alt-listen`；P1 合规后成功响应在 RFC 5780 路径新增 `MAPPED-ADDRESS` 12B。
- 当前实测（`target/debug/rstun` 26.410.111）：224B 请求 → 292B 响应（+68 = XOR 12 + `MAPPED-ADDRESS` 12 + SOFTWARE 20 + RESPONSE-ORIGIN 12 + OTHER-ADDRESS 12）。PADDING 值仍回显 200 字节，未放大。
- 原断言上界 `+64` 未计入 P1 新增的 `MAPPED-ADDRESS` 12B，因而失败；修复为 `+76`（`+64 + 12`），当前余 8B；若构建注入更长 `RSTUN_BUILD_VERSION`，余量会收窄但本次预检/CI 未注入。

## 3. frozen 基线早于 P1 有意变更

`frozen-diff-default.txt`（verbose/inflight 同）：

```diff
-6: 010100202112a442...0000  (旧 cad4fa2：200 + XOR-MAPPED + SOFTWARE)
+6: 011100242112a442...00000414556e6b6e6f776e204174747269627574650000000a000200030000
   (新：420 Bad/Unknown Attribute + UNKNOWN-ATTRIBUTES 0x0003)
```

- 请求 #6 是无 alternate 计划的 UDP `CHANGE-REQUEST(0x06)`。
- P1 提交 `231bdaa` 起按 RFC 5780 §6 返回 `420` + `UNKNOWN-ATTRIBUTES(0x0003)`；旧默认基线 `cad4fa2` 早于该有意变更。
- 其余 16 个请求在 `cad4fa2` vs 当前之间逐字节一致；基线推进到 `231bdaa` 后应全 17 个一致。

## 4. 后续暴露：`tcp-relay-passive` 的 `turnutils_uclient -P/-T` 在源端口绑定 nonce 下挂起

- 触发条件：3 处漂移修复后，`tcp-relay-passive` 的 Python 探针 14 条断言全部通过，脚本继续执行原先的 `turnutils_uclient -P/-T`。
- 实测（本机 coturn 4.6.1）：
  - `turnutils_uclient -P` 输出 `connection bind error 0 ()`、`tcp_data_connect: cannot BIND to tcp connection`，随后持续刷 `client_write: Uninitialized atc`；无超时运行约 21 小时写出 52 GiB 日志（`/tmp/opencode/rstun-turn/logs/tcp-relay-passive-uclient-P.log`），撑满根分区。
  - `turnutils_uclient -T` 同样卡在 `connection bind error 0`，4 秒强制超时后 exit=124。
  - 服务端 `--verbose` 日志确认：Allocate/Refresh/CreatePermission/Connect 成功，`ConnectionBind` 在新建数据连接上复用控制连接 nonce，被 rstun 按源 `IP:port` 绑定返回 `401`（认证计数 `authenticated=5 unauthorized=3`，服务端按既有语义保留连接等待重试）。
- 根因：`ac4bc64` 把长期 nonce 绑定到源 `IP:port`（RFC 8489 合规要求，本任务不改）；coturn 4.6.1 uclient 不处理 `ConnectionBind` 的 401 重挑战。原 lab 的 uclient 判据在 `ac4bc64` 后已过期，且缺少超时。
- 处置：`run_tcp_relay_passive` 不再调用 `uclient -P/-T`，改由 Python 探针 `tcp-relay`（出站）/`tcp-relay-passive`（入站）覆盖两半与双向裸字节，并同步 README/docs/spec。

## 5. 结论

预检首次报出的三处均为测试夹具/lab 规格未随 P1 语义更新；探针修好后暴露的 `uclient -P/-T` 挂起为 RFC 8489 nonce 源端口绑定后的 lab 判据漂移。四处都没有运行期功能回退证据，修复不修改 `src/**`、响应字节或 nonce 安全语义。
