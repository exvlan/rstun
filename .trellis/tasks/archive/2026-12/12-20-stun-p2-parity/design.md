# 设计：P2 STUN 对等小项

## 1. 范围与默认兼容

三个独立小项 + 文档修正，均**opt-in 或仅测试/文档**，默认路径必须字节冻结：
`plain_response_bytes_are_frozen` 及旧二进制对照假设全部保持。无新运行期依赖；不碰 TURN 状态机/语义。

## 2. 响应 FINGERPRINT（`--fingerprint`）

### 2.1 CLI / 上下文

- `Args` 新增 `fingerprint: bool`（clap `--fingerprint`，默认 false）；`ops::ENV_FLAGS` 加
  `("fingerprint", EnvKind::Switch)` + overlay + 环境变量测试（`RSTUN_FINGERPRINT`）。
- `ServerContext` 新增 `respond_fingerprint: bool`（`Default=false`）；启动日志标明启用。
- 与 `--check-fingerprint` / `--fingerprint-action` 独立；文档说明一个管响应输出、一个管请求校验。

### 2.2 编码 helper 与追加位置

- `protocol::append_fingerprint(mut frame: Vec<u8>) -> Vec<u8>`：
  - 校验为 STUN 头（>=20 且现有长度与 frame 一致或按现有消息处理）；读取现有 body length，
    新 length = body_len + 8；写回头部 Length；
  - 计算 `fingerprint_value(&frame[..])`（此时头部 Length 已包含 FINGERPRINT，覆盖到属性之前），
    追加 `ATTR_FINGERPRINT` + length=4 + 4 字节值（TLV 总 8 字节）。
  - 输出满足 `check_fingerprint(...) == Valid` 且 `response_is_encodable`。
- 追加时机：**所有响应属性/签名/PADDING 完成之后**，确保 FINGERPRINT 是最后一个属性：
  - `decide_guarded` 出口统一 finalize：对所有 `Decision::Respond` / `Decision::RespondFrom`
    的 STUN Binding 响应（成功/300/400/401/420/438、反射 400、fingerprint 校验 400）追加；
    保留 `Decision::Ignore`/TURN `Bind` 等不变。
  - 注意 `decide_guarded` 的快速路径（无 fingerprint/reflect/auth 时直接 `decide(...)`）也要经过
    finalize；可在 `decide_guarded` 内用 helper 统一包装所有出口，避免漏掉早退分支。
  - 认证响应顺序：`... MI ... [PADDING] FINGERPRINT`（FINGERPRINT 在 MI/PADDING 之后，仍符合
    RFC 8489 §9 的 MI 后例外）；HMAC 覆盖范围/校验逻辑不变（`verify_integrity` 按 MI 偏移调整
    Length，不依赖尾部 FINGERPRINT）。
  - `500 Server Error` 由 `send_server_error`/`server_error_bytes` 生成、位于 `decide` 之外，
    保持固定 40B 不追加；文档与 spec 明确登记。
  - 不覆盖 TURN 响应（`Turn` 自有响应构造），文档说明仅 STUN Binding 决策路径。
- `--check-fingerprint` 校验请求时若请求带合法 FINGERPRINT 且服务端开启 `--fingerprint`，
  响应正常追加；若请求校验失败返回 400 时同样按 finalize 追加（除非 drop）。

### 2.3 反射防护与放大面

- `reflect_guard` 的 `estimated` 必须把 +8 计入（用同一 `protocol::append_fingerprint` 或等价长度），
  并覆盖 300 严格/匿名、success、401 challenge、400 拒绝等分支。
- `REFLECT_ALLOWANCE` 维持 48 不动（默认字节冻结与 P1 契约）；开启 `--fingerprint` 后边界探针
  （如 40B alt-listen）响应多 8B 可能超过默认 allowed，行为按真实估算拒绝/放行并更新
  `docs/book/src/rate-limit.md`、`abuse-guard` spec 与测试（允许通过 `--reflect-ratio`/`--allow`
  调整；不得为让数字好看改常数）。28B alt-listen 响应 68+8=76 仍在 allowed=76 内。
- `response_is_encodable` 与 `answer_software`/`redirect_is_guarded` 域不变；fingerprint 不影响
  SOFTWARE 省略判定（只影响字节数）。

## 3. SOFTWARE 关闭（`--no-software-attribute`）

- `Args` 新增 `no_software_attribute: bool`；`ops::ENV_FLAGS` 加
  `("no_software_attribute", EnvKind::Switch)`（`RSTUN_NO_SOFTWARE_ATTRIBUTE`）+ overlay/测试。
- `ServerContext` 新增 `hide_software: bool`（`Default=false`）；`answer_software` 在 flag 开启时
  直接返回 `""`（优先级高于反射小探针逻辑）。
- 仅 STUN Binding 成功响应受影响（`SuccessResponse.software`）；错误响应本就不带 `SOFTWARE`，
  TURN 响应不改（文档明确：`--no-software-attribute` 管 STUN Binding；TURN 仍按 RFC 8656 输出
  `SOFTWARE`，与 coturn 全局隐藏的差距作为边界说明）。
- 默认关闭时 `answer_software` 原有逻辑与冻结字节完全不变；与 `--fingerprint`/`--mapped-address`/
  RFC 5780 可组合（顺序：XOR/MAPPED/ORIGIN/OTHER → SOFTWARE(可省) → PADDING → FINGERPRINT）。

## 4. Binding over TLS/DTLS 测试与文档

### 4.1 运行时路径（现状，仅补测试）

- TLS：`serve_turn_tls` accept 后 `TlsAcceptor::accept` → `serve_turn_stream(..., ClientTransport::Tls, ...)`
  → `stream_turn_loop` 对非 TURN 帧调 `decide_guarded(..., Transport::Tcp, ...)`。
- DTLS：`serve_turn_dtls` accept → `serve_turn_dtls_connection` → `turn.handle_stream` 返回 None 时
  调 `decide_guarded(..., Transport::Udp, ...)`。
- 前置：必须 `--turn` + full (tls/dtls) 构建 + 长期凭据；因此匿名 Binding 得 401 挑战，
  带长期凭据签名请求得 200；TURN 自身方法仍走 TURN 状态机（已有测试覆盖）。

### 4.2 测试实现

- 复用现有 `serve_turn_stream` / `serve_turn_dtls_connection` + `load_secure_material` 构造测试
  context/turn/stats（或启动真实 listener），避免重复造 server 主循环。
- **TLS 测试**（`#[cfg(feature = "tls")]`）：
  - 使用 `tokio_rustls` ServerConfig（来自 `load_secure_material` 或等价 test fixture）在
    `127.0.0.1:0` accept，spawn `serve_turn_stream`；
  - 客户端用 `tokio_rustls` ClientConfig 信任测试证书（自签 fixture 可手动加 RootCertStore；
    现有 RSA fixture 可用于 TLS 或新增 ECDSA 夹具共用），发 Binding 请求（先匿名断言 401 →
    REALM/NONCE/PASSWORD-ALGORITHMS；再构造带长期凭据的 USERNAME/REALM/NONCE + MI 请求断言 200
    且 XOR-MAPPED-ADDRESS/MI 可验签）。
  - 使用轮询/read timeout（≥2s，禁止固定短 sleep），避免端口/时序竞态；连接关闭清理任务。
- **DTLS 测试**（`#[cfg(feature = "dtls")]`）：
  - `webrtc-dtls` 要求 ECDSA P-256/Ed25519 密钥（现有 RSA fixture 不能用于 DTLS）；
    在 `tests/fixtures/` 生成并提交一次性自签 ECDSA P-256 测试夹具（例如
    `ecdsa-test-only.{crt,key}.pem`，CN=rstun-test-invalid，有效期很长），更新
    `tests/fixtures/README.md` 说明仅测试用、不进发布物；不新增依赖（openssl 仅用于一次性生成，
    CI 不依赖 openssl）。
  - 可直接构造 `webrtc_dtls::config::Config`（客户端/服务端同夹具证书，或按 crate API 校验自签）
    建立真实 DTLS 连接到 `serve_turn_dtls_connection` / listener；发匿名 Binding 断言 401，
    再发长期凭据签名 Binding 断言 200 且 `XOR-MAPPED-ADDRESS`/签名正确。
  - 若 webrtc-dtls 客户端配置无法信任自签证书且无现成无新依赖方案，退而在测试中实现
    `webrtc_util::conn::Conn` 的进程内 mock 调用 `serve_turn_dtls_connection`，直接投递原始
    Binding 请求并断言响应（仍需覆盖加密无关的决策回退；在验证记录说明限制），优先真实连接。
- 文档更新 `docs/book/src/turn.md`：说明 TLS/DTLS 端口上非 TURN 帧按 Binding 路径处理、受长期
  凭据约束；新增测试证据；仍不支持独立 STUN-over-TLS/DTLS 或 ALPN。

## 5. 文档与规格更新

- `docs/book/src/protocol.md`：新增 `--fingerprint`（响应输出）与 `--check-fingerprint` 的关系、
  属性顺序（`PADDING` 后 FINGERPRINT；默认无变化）、`--no-software-attribute`、错误/500 边界、
  RFC 支持子集与兼容开关列表。
- `docs/book/src/cli.md`：新 flag help 文本/env；`docs/book/src/auth.md:80`、`faq.md:17` 修正
  coturn 需 `--secure-stun`；`docs/book/src/rate-limit.md`：fingerprint +8 对估算/边界的影响与测试表。
- `docs/book/src/turn.md`：Binding over TLS/DTLS 边界与测试；`README.md` 摘要/测试计数同步。
- `.trellis/spec/backend/protocol-errors.md`（fingerprint 响应/500 边界）、`abuse-guard.md`
  （估算含 fingerprint）、`ops.md`（env flags）、必要时 `index.md`。

## 6. 测试/回滚与验收命令

- 单测覆盖：`protocol` append_fingerprint（CRC 对 RFC 5769/独立重算、位置末位、PADDING 后）、
  `main` finalize 各响应类型、`check_fingerprint` Valid + 认证响应 coexist（200 签名可验证）、
  `--no-software-attribute`、env 映射、反射估算、TLS/DTLS 真实/回退测试；默认冻结不变。
- 回滚按显式文件清单；各功能独立可回退（fingerprint / software / tests+docs）。
- 验收：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
  `cargo test`、`cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、
  `git diff --check`；冷复核 + CI 成功 + 归档。
