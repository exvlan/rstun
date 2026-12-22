# 技术设计：预检测试与 lab 漂移修复

## 1. 边界

只修改测试夹具、lab 脚本和规格文档：

- `script/lab/rstun-turn-probe.py`（TCP relay nonce 隔离）
- `test/interop/pion/main.go`（PADDING 断言上界）
- `test/interop/webrtc-stun/src/main.rs`（PADDING 断言上界）
- `script/lab/rstun-turn.sh`（`FROZEN_BASE` 默认值与注释）
- `.trellis/spec/backend/turn.md`（frozen 基线说明）
- 任务目录 `research/verification.md` 等记录

不改 `src/**`、`.github/workflows/**`、版本文件、发布产物。

## 2. TCP relay 探针：连接级 nonce

### 现状缺陷

`Probe` 只有一个 `nonce` 字段。`TcpRelayProbe` 的控制连接在 `challenge()` 后使用它；数据连接 `ConnectionBind` 首次使用控制 nonce 被 rstun 按源 `IP:port` 绑定规则拒绝（401）后，循环把挑战返回的 nonce 写回 `probe.nonce`。该 nonce 绑定数据连接的源端口，随后控制连接发送 `Refresh(LIFETIME=0)` 复用它，服务端返回 401，`refresh-0` 失败，数据连接也未被释放。

### 设计

1. `Probe.build_request(..., nonce: str | None = None)`：
   - `nonce is None` 时保持现有行为（使用 `self.nonce`）；
   - 显式传入时，把该值写入 `NONCE` 属性。认证开关仍由 `authenticate` 控制。
2. 新增探针内部辅助函数 `_bind_data_connection(probe, data, connection_id)`：
   - 局部 `nonce = probe.nonce`；
   - 最多两次尝试：发 `ConnectionBind`，解析响应；首次 401 时取响应里的 nonce 写回**局部变量**并重试；
   - 返回 `(msg_type, attributes, code)`，由调用方继续做 `connection-bind` 断言。
3. `canonical_tcp_relay` 与 `canonical_tcp_relay_passive` 都调用该辅助函数，删除重复循环。
4. 控制连接 `probe.nonce` 不被数据连接挑战污染；后续 `Refresh` 继续通过 `probe.build_request` 默认路径使用控制 nonce。

### 兼容性

- coturn 不要求先挑战时，首次携带控制 nonce 仍可成功；若返回 401，则局部重试，输出不变。
- 控制连接在过期内若 401，仍按原逻辑暴露失败，不在本次扩展自动重试。

## 3. PADDING 响应增长上界

`item_pion` / `item_webrtc_stun` 使用 `--alt-listen` 启动实例。P1 后成功响应在 RFC 5780 路径新增 `MAPPED-ADDRESS` 12 字节（4 头 + 8 IPv4 值）：

- 为实测校验遗漏：当前 `target/debug/rstun`（26.410.111）224B 请求 → 292B 响应（+68 = XOR 12 + MAPPED-ADDRESS 12 + SOFTWARE 20 + RESPONSE-ORIGIN 12 + OTHER-ADDRESS 12；PADDING 回显 200B 未放大）。
- 原断言 `response <= request + 64` 未计入 P1 新增 `MAPPED-ADDRESS` 12B，因此失败；新断言改为 `+76`，当前余 8B（若注入更长 `RSTUN_BUILD_VERSION` 会收窄）。

若实现把 200B PADDING 复制或按倍数放大，增长会达到数百字节，+76 上界仍能直接失败。失败信息附带 76 的来源（含 `MAPPED-ADDRESS` 12B）。

## 4. frozen 基线

`FROZEN_PY` 的请求 #6 是无可履约计划的 UDP `CHANGE-REQUEST(0x06)`。P1 后按 RFC 5780 §6 返回 `420` + `UNKNOWN-ATTRIBUTES(0x0003)`，因此旧基线 `cad4fa2` 在请求 #6 必然不同。默认基线改为引入该有意变更的提交 `231bdaa`：

- 仅更新默认值与文档说明，不删除 `FROZEN_BASE` 环境变量逃生口。
- 若本地验证发现 `231bdaa` 在其他请求上也有差异，停止并复核变更来源，不盲目继续挪基线。

## 4.5 `tcp-relay-passive` 的 uclient 限制

本地验证发现：`run_tcp_relay_passive` 在探针通过后调用 `turnutils_uclient -P/-T`；coturn 4.6.1 对新建 TCP 数据连接的 `ConnectionBind` 复用控制连接 nonce，而 rstun 按 RFC 8489 合规实现把 nonce 绑定源 `IP:port`，回 `401` 且保留连接重试。uclient 不处理该 401，输出 `connection bind error 0` 后挂起/循环刷 `client_write: Uninitialized atc`（本地 20+ 小时写出 52 GiB 日志）。

- 运行期行为不变：继续绑定源 `IP:port`，保留 `ConnectionBind` 的 401/438 可重试连接语义。
- lab 契约更新：`tcp-relay-passive` 改为仅以 Python 探针为判据（14 条断言 + 监听清理）；删除 `uclient -P/-T` 段及其 HTTP 指标字节断言，避免预检挂死与日志写爆。
- 文档同步：`README.md`、`docs/book/src/turn.md`、`.trellis/spec/backend/turn.md` 与探针 docstring 明确记录该 uclient 限制及替代判据。

## 5. 验证与回滚

- 本地先做语法检查（`python3 -m py_compile`、`bash -n`），再跑受影响互操作/TURN lab。
- 独立冷复核后提交、推送；观察 CI 与 Schedule guard。
- 触发新 preflight；PASS 后才执行只读 prep dry-run（`dry_run=true`）。
- 回滚点：若任一验证失败，按上述显式文件列表恢复，不触碰运行期代码或版本文件。
