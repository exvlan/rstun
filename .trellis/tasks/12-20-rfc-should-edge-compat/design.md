# 设计：RFC SHOULD/边缘兼容补齐

## 1. 默认兼容与总边界

- 新开关 `--rfc3489-compat` 默认关；默认解析器 `protocol::parse` / `peek_frame_len` 仍拒绝
  `BadCookie`，既有默认字节冻结、监听、指标与 env 行为不变。
- 新逻辑限定在：明文 UDP 经典兼容分支、DTLS 无 cookie 分支、auth 长度/UTF-8 校验；正常现代
  STUN/TURN/TLS/DTLS 请求路径不增加重新解析或改字节。
- 无新增运行期依赖。

## 2. CLI / env / 启动校验

### 2.1 新 flag

`Args` 增加：

```rust
/// accept RFC 3489 classic (no magic cookie) Binding over plain UDP; off by default
#[arg(long)]
rfc3489_compat: bool,
```

- help 文案明确：仅未认证基础 STUN、普通明文 UDP、固定经典响应（仅 `MAPPED-ADDRESS`）、
  与鉴权/`--turn`/`--alternate-server` 互斥；现代客户端仍用标准 RFC 5389/8489 路径。
- `ops.rs` `ENV_FLAGS` 增加 `("rfc3489_compat", EnvKind::Switch)`；`overlay` 解构/赋值同步。
  沿用 switch 解析规则（`1/0/true/false/yes/no/on/off`，空值忽略）；测试映射/CLI 优先/非法值。

### 2.2 启动校验与日志

新增校验（可放在 `validate_alternate` 附近或独立 `validate_rfc3489`，在绑定前调用）：

- `if args.rfc3489_compat && (auth_configured || args.turn || alternate_server(args).is_some()
  || args.alternate_allow_anonymous)` → 错误：
  `--rfc3489-compat is only for unauthenticated basic STUN over UDP: it cannot be combined with
   authentication / --turn / --alternate-server`（不泄露 secret）。
- 因 `--alternate-allow-anonymous` 要求 `--alternate-server`，同时覆盖即可；`--turn` 也必然
  要求长期凭据，错误一致即可。
- 启动 info 日志：`rstun: RFC 3489 classic Binding compatibility enabled (--rfc3489-compat)`。
- `ServerContext` 增加 `rfc3489_compat: bool`（默认 false 的测试构造保持不变可用）。

### 2.3 认证配置长度校验

在 `build_auth` / `auth::read_users` 中（不配凭据时不触发）：

- 常量建议放 `auth.rs`：
  - `USERNAME_MAX_BYTES = 509`（RFC 8489 §14.3：值必须少于 509 字节；判定 `len < 509`）；
  - `TEXT_MAX_CHARS = 128`（`REALM`/`NONCE`/`SOFTWARE`/ERROR-CODE reason；
    判定 `chars().count() < 128`）。
- 启动校验：
  - `--realm`：`realm.chars().count() < 128`，否则错误 `--realm must be fewer than 128
    characters (RFC 8489 §14.9)`；已有非空校验保留。
  - 每个用户（`--auth-user` 与 `--auth-file` 合并前/后）：`username.len() < 509`，否则
    `--auth-user user name must be fewer than 509 UTF-8 bytes (RFC 8489 §14.3)` /
    `--auth-file <path>:<line>: user name must be fewer than 509 UTF-8 bytes`。
  - `--auth-user`/`--auth-pass` 本身是 Rust `String`，UTF-8 天然成立；不新增规范化。

## 3. 运行期认证属性边界

在 `auth.rs` 增加小型内部 helper（不暴露新 API 也可）：

```rust
fn valid_username(value: &[u8]) -> bool {
    value.len() < USERNAME_MAX_BYTES && std::str::from_utf8(value).is_ok()
}
fn valid_text(value: &[u8]) -> bool {
    std::str::from_utf8(value)
        .ok()
        .is_some_and(|text| text.chars().count() < TEXT_MAX_CHARS)
}
```

- `verify_short_term`：存在 USERNAME 后若 `!valid_username` → `Unauthorized`（401；不是缺属性
  400）。原 `from_utf8` 失败已 401，合并即可。
- `verify_long_term`：
  - `NONCE`：取到后若 `!valid_text` → 401（并入现有 from_utf8 检查；随后 `check_nonce`
    行为不变）。
  - `REALM`：比对前若 `!valid_text(actual)` → 401（值无效；缺失仍在开头 400）。
  - `find_user`：`USERHASH` 仍要求恰好 32 字节；`USERNAME` 若 `!valid_username` → 401。
  - 保持 RFC 8489 既有顺序：缺失属性 400 → 无效/foreign nonce 401 → bid-down 400 →
    realm/身份策略 401 → MAC 401 → 过期（MAC 正确）438。overlong/invalid 值的 401 放在对应
    值的判定处，不改变合法/缺失组合的既有状态码。
  - `USERHASH` + legacy MD5 分支保持通过（非 `legacy` 才拒绝 MD5）；显式 MD5 仍 401；补测试
    与文档。MI-SHA256 仍要求 32 字节（`verify_integrity` 已有长度匹配）；补 16/24/28 字节
    401 测试锁定默认不截断。
- 服务端生成文本：`SOFTWARE` 构造后可加测试断言 `chars < 128`；ERROR-CODE reason 常量测试
  遍历现有错误响应断言 `< 128` 字符（不改变编码函数行为）。
- 未配置凭据时 `context.auth == None`，不读取这些属性，默认字节不变。

## 4. RFC 3489 经典兼容路径

### 4.1 协议层（`src/protocol.rs`）

不改变 `peek_frame_len`/`parse` 的默认契约。新增显式经典 API：

```rust
pub struct ClassicMessage<'a> {
    pub cookie: [u8; 4],
    pub transaction_id: TransactionId, // bytes[8..20]
    pub msg_type: u16,
    pub body: &'a [u8],
}

pub fn parse_classic(bytes: &[u8]) -> Result<ClassicMessage<'_>, ParseError>;
```

- 校验与 `parse` 相同的结构规则（前两位为 0、长度 4 字节对齐、帧长不超过输入、属性 TLV 边界
  合法），但**不要求** magic cookie；`cookie` 保存输入 bytes[4..8]，`transaction_id` 保存
  bytes[8..20]。无效 cookie 的现代请求 `parse` 仍是 `BadCookie`。
- 经典响应构造（独立函数，避免污染默认 builder）：
  - `classic_binding_success_response(cookie: [u8;4], transaction_id: &TransactionId,
    peer: SocketAddr) -> Vec<u8>`：header（Binding Success `0x0101`）+ bytes4..8=cookie +
    bytes8..20=transaction_id + body 仅 `MAPPED-ADDRESS`（复用现有地址编码，非 XOR）。
  - `classic_error_response(cookie, transaction_id, method, code, reason, unknown: &[u16]) ->
    Vec<u8>`：header `<method> Error Response` + cookie/transaction_id + `ERROR-CODE`
    （+ 可选 `UNKNOWN-ATTRIBUTES`）。ERROR-CODE/UNKNOWN-ATTRIBUTES 编码复用现有 `push_*`/
    `error_response_with` 的 body 构造逻辑；确保 Length/padding 正确。
- 单元测试：无 cookie Binding 解析成功并保留 cookie/事务 id；默认 `parse` 仍 `BadCookie`；
  经典响应字节字段/属性断言；未知必需属性列表编码；长度不对齐/越界仍返回既有 ParseError。

### 4.2 决策接入（`src/main.rs`）

- 仅在明文 UDP 入口接入，避免 DTLS/TLS/TCP 误用：在 `respond_to_datagram` 中
  （`serve_udp` 专用）走 TURN 分流后、`decide_guarded` 之前检测：
  - 若 `context.rfc3489_compat` 且 `protocol::parse(datagram)` 返回 `Err(BadCookie)`：
    调用 `decide_classic(datagram, peer, context)`（新 helper）。
  - 其他情况保持原 `decide_guarded` 路径，不增加解析开销。
- `decide_classic`：
  - `protocol::parse_classic(datagram)?`；若解析仍失败（非 STUN、长度不对齐、TLV 越界等）
    返回同一 ParseError 走现有 `count_error`/日志。
  - class 非 Request（indication/response）→ `Decision::Ignore("not a request")`。
  - class Request：
    - method != Binding → 经典帧 `400`（`<method> Error Response`，合法经典客户端看到明确
      错误）。
    - `protocol::unknown_attributes(message.body)` 非空 → 经典帧 `420` + `UNKNOWN-ATTRIBUTES`
      列出未知必需属性（与 RFC 5389 §12.2 将已移除的 RESPONSE-ADDRESS/CHANGE-REQUEST 视为
      未知必需属性的要求一致）。
    - 否则 → 经典帧 `Binding Success`，仅 `MAPPED-ADDRESS`（peer 地址），不应用
      `--mapped-address`/`--fingerprint`/`--no-software-attribute`/RFC 5780/TURN。
  - 返回 `Decision::Respond(bytes)`，**不经过** `finalize_decision`（否则 `--fingerprint`
    会给经典响应追加属性）；统计/发送复用 `respond_to_datagram` 现有 match 与
    `response_is_encodable`/`send_to` 计数路径。
- 准入/限速：`serve_udp` 的 `context.admit(peer)` 与 spawn 计数已包住 `respond_to_datagram`，
  经典请求自然受同一限速/在途/反射准入（无重定向属性，不触发 reflect_guard）；无需另写一套。
- 由于启动校验禁止 auth/`--turn`/`--alternate-server`，`decide_classic` 不需要也不应碰鉴权/
  重定向；未来若放宽互斥需重新评估。

## 5. DTLS 无 cookie 请求 500（RFC 8489 §11）

### 5.1 协议 helper

在 `protocol.rs` 新增：

```rust
pub enum CookielessMessage {
    Request { method: u16, transaction_id: TransactionId },
    Indication,
}
pub fn inspect_cookieless(bytes: &[u8]) -> Option<CookielessMessage>;
```

- 前置：len >= HEADER_LEN、前两位 0、长度 4 字节对齐、帧长不越界、**cookie 字段不等于
  MAGIC_COOKIE**、属性 TLV 结构合法（复用 `validate_attributes`）。否则 `None`；
  带正确 cookie 或长度不对齐/body 畸形等继续走现有 `parse` 错误路径。
- 按 `message_class(msg_type)` 分类：Request → `Request { method, transaction_id: bytes[8..20] }`；
  Indication → `Indication`；Response/Unknown class → `None`。
- 测试：无 cookie Binding/Allocate Request 识别；Indication 识别；带标准 cookie 返回 None；
  不对齐/越界/leading bits 返回 None；request 500 响应可用
  `protocol::error_response(&txn, method, ERROR_SERVER_ERROR, "Server Error")` 构造（标准
  40 字节 header 带 MAGIC_COOKIE）。

### 5.2 DTLS 循环接入

- `serve_stun_dtls_connection`（`src/main.rs`）：在每 datagram 的 `check_rates`/`count_received`
  之后、`decide_guarded` 之前：
  - `inspect_cookieless(datagram)`：
    - `Request { method, transaction_id }` → 构造 500 `error_response`，`conn.send(&response)`
      成功 `count_answered(Udp)`，失败 `count_dropped(Udp)` + debug 日志；debug 记录
      `rstun: cookieless DTLS STUN request → 500`。
    - `Indication` → `count_ignored(Udp)` + debug，不响应。
    - `None` → 原 `decide_guarded` 路径。
- `serve_turn_dtls_connection`（`src/main.rs`）：在相同位置、`turn.handle_stream` 之前做同样
  分流：
  - Request → 500 通过 writer 的 `sender.try_send(response)`（满则 `count_dropped(Udp)`）；
    成功 `count_answered(Udp)`；不改变 TURN 会话注册/释放/归属。
  - Indication → `count_ignored(Udp)`。
  - 正常带 cookie TURN/STUN 请求完全不变。
- 独立 STUN DTLS 与 TURN DTLS 都只对已解密 DTLS application datagram 执行；`--rfc3489-compat`
  与此分支无关，确保 DTLS 永不返回经典格式。

## 6. 文档/规格同步

- `docs/book/src/cli.md`：重新生成 `rstun server --help` 片段（新 flag 逐 token 一致）并补
  `RSTUN_RFC3489_COMPAT` 说明。
- `docs/book/src/protocol.md`：
  - 行为表新增 RFC 3489 经典请求行、DTLS 无 cookie 行；更新“其它 method 400”行，
    明确 RFC 5389 §7.3 / RFC 8489 §6.3 基础检查要求静默丢弃、这里**有意返回 400** 并登记
    为 known deviation（修正原 §7.3.1 引用）；更新 `--mapped-address` 说明（不接受经典客户端，
    指向 `--rfc3489-compat`）；更新 RFC 支持子集矩阵（RFC 3489 opt-in/UDP、不支持的 method
    偏离、RFC 8489 §11 DTLS 500、SOFTWARE 可配置口径、未实现 domain ALTERNATE-DOMAIN 等）。
- `docs/book/src/auth.md`：用户名 <509 字节、REALM/NONCE <128 字符、配置校验与 401 语义、
  USERHASH+legacy MD5/显式 MD5、MI-SHA256 不截断；补 `--rfc3489-compat` 与鉴权互斥。
- `docs/book/src/faq.md`/`nat-discovery.md`：`--mapped-address` 与 RFC 3489 客户端说明、
  安全监听无 cookie 500 边界（TLS/TCP 维持丢弃、DTLS 500）。
- `docs/book/src/rate-limit.md`：如涉及准入/计数口径补充经典路径同样受限速。
- `README.md`：摘要/协议开关/`RSTUN_*` env 表/指标或测试计数/互操作证据（如新增）同步；
  `docs/interop-matrix.md` 记录新增测试证据（若矩阵需要）。
- `.trellis/spec/backend/{protocol-errors,auth,ops,abuse-guard,turn,quality-gates,index}.md`：
  新 flag/env/经典帧/DTLS 500/长度边界/互斥/文档门禁/Required Tests 同步。
- `script/ci/check-docs.sh`：新 flag/env/指标名若被扫描自动覆盖；不得通过 allowlist 绕过
  （本次预计无需改脚本逻辑，仅确认门禁识别新 flag）。

## 7. 测试策略

- **CLI/env/启动校验**：`ops.rs` env 映射、CLI 优先、空值/非法 switch 值；`main.rs` 校验
  `--rfc3489-compat` 与 `--auth-*`/`--realm`/`--turn`/`--alternate-server` 组合失败、单独
  与 `--tcp`/限速等通过；`build_auth`/`read_users` 长度边界（realm 127/128 chars；username
  508/509 bytes，CLI 与 auth-file）。
- **协议层**：`parse_classic`/经典响应构造/`inspect_cookieless` 的字节级单测；经典 cookie
  复制与仅 MAPPED-ADDRESS；默认 `parse` `BadCookie`/冻结不回归。
- **UDP 经典路径**（`src/main.rs` 真实 socket 或既有测试 harness）：
  - `--rfc3489-compat` 开启：无 cookie Binding 200，响应 bytes[4..20] 与请求一致、含
    MAPPED-ADDRESS 且无 XOR/SOFTWARE/FINGERPRINT；`--mapped-address` / `--fingerprint` /
    `--no-software-attribute` 不改变经典响应形状；开启 `--fingerprint` 后现代请求仍正常追加
    指纹（经典不加）。
  - 未知必需属性 → 经典 420 + UNKNOWN-ATTRIBUTES；非 Binding → 经典 400；indication 忽略；
    错 header/越界丢弃计数不变；默认关闭时无 cookie 请求丢弃且既有测试不变。
  - `--mapped-address` 单独（无 compat）不接纳无 cookie 请求。
  - `--tcp` 同时开启时 TCP 无 cookie 请求仍按现状错误/丢弃；TLS/DTLS 不进入经典路径。
- **DTLS 无 cookie**：协议 helper 单测；独立 STUN DTLS 真实客户端（已有 DTLS 测试 harness）
  发送无 cookie Binding request 断言 500（40 字节、标准 cookie、method/transaction id 匹配）
  与 indication 无响应；TURN DTLS 路径真实或同等连接级测试断言 500 且正常 TURN/Binding 不
  回归；畸形无 cookie 保持丢弃计数。
- **认证边界**：`auth.rs` 单测覆盖 username 508/509 字节、非 UTF-8、realm 127/128 chars、
  nonce 长/非 UTF-8（均 401 或配置错误）；`USERHASH`+legacy MD5 200/MI；`USERHASH`+显式 MD5
  401；MI-SHA256 16/24/28 字节 401；服务端 SOFTWARE/reason <128 字符断言。
- **回归**：默认字节冻结、P1/P2/RFC8489、安全监听/ALPN、TURN TLS/DTLS 测试全过；lab
  `rstun-interop.sh probe/auth`、`rstun-abuse.sh`、`rstun-turn.sh --tls --dtls` 回归；
  `cargo fmt --check`、clippy all-features（并确认 lean/tls 警告）、`cargo test`、
  `cargo test --all-features`、`check-docs.sh --no-build`、`git diff --check`。

## 8. 风险与回滚

- 风险：经典帧头 cookie 复制实现错误导致字段错位；在错误入口接入经典路径导致 DTLS/TLS 误
  回答；启动互斥校验遗漏导致绕过鉴权；认证长度校验改变合法边界/顺序；DTLS 500 影响 TURN
  正常分发；文档与 check-docs 漂移。
- 缓解：协议层单位测试固定字节、真实 socket/DTLS 测试、启动互斥表测试、默认冻结与现有
  全套回归、冷复核独立跑门禁。
- 回滚按显式文件清单（`src/main.rs`、`src/protocol.rs`、`src/auth.rs`、`src/ops.rs`、docs/
  spec/README/README 计数等）执行；禁止工作区级破坏操作。新 flag 默认关闭，若仅需关闭行为可
  仅回退经典分支而保留其它项（按实际提交拆清文件）。
