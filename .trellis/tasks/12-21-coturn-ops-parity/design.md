# 设计：coturn 运维对等（secure-stun / --no-stun 等）

## 1. 默认兼容与总边界

- 新开关 `--allow-anonymous-stun`、`--no-stun`、`--no-udp` 全部默认关闭；不给它们时监听集合、
  请求判定、响应字节、指标、env 行为与当前版本完全一致。
- 新逻辑只在启动校验、`decide`/反射估算、TURN DTLS cookieless 分支与 `bind` 入口增加布尔分支；
  不新增依赖、协议属性、错误码、指标名或后台任务。
- 对照只做“真实可生效”的三项：匿名 Binding、TURN-only、关闭普通 UDP。coturn 的 `--no-tcp` /
  `--no-tls` / `--no-dtls` 在 rstun 对应“不传 opt-in 开关”，`--stun-only` 对应“不传 `--turn`”；
  `--secure-stun` 的语义对应 rstun 默认（配凭据即保护 Binding），匿名形态由
  `--allow-anonymous-stun` 显式选择。

## 2. CLI / env / 启动校验

### 2.1 新 flag（`src/main.rs` `Args`）

```rust
/// allow unauthenticated Binding even with credentials/TURN (coturn default
/// without --secure-stun); opt-in, unsigned 200. Needs --turn; TURN methods
/// still require long-term credentials. Cannot combine with --no-stun or
/// --alternate-server / --alternate-allow-anonymous
#[arg(long)]
allow_anonymous_stun: bool,

/// TURN-only: ignore STUN Binding requests (no response) on every TURN
/// listener, including DTLS; TURN methods unchanged. Needs --turn and cannot
/// combine with STUN-only listeners/options
#[arg(long)]
no_stun: bool,

/// do not bind plain UDP listeners (STUN/TURN UDP); TCP and explicit
/// TLS/DTLS listeners are unchanged. Needs at least one other client listener;
/// cannot combine with --rfc3489-compat or RFC 5780 --alt-* options
#[arg(long)]
no_udp: bool,
```

- help 文案与最终 `--help` 片段逐 token 一致（`docs/book/src/cli.md` 用真实输出重生成）。
- `src/ops.rs`：`ENV_FLAGS` 增加 `("allow_anonymous_stun", EnvKind::Switch)`、
  `("no_stun", EnvKind::Switch)`、`("no_udp", EnvKind::Switch)`；`overlay!` 解构同步；沿用既有
  `env_switch` 规则与 CLI 优先/空值忽略，测试覆盖映射、CLI 优先、空值/falsy、非法值行为
  （按既有 switch 解析即 falsy，不改变现有约定）。

### 2.2 启动校验（新增 `validate_mode_switches(&Args)`，绑定前调用）

放在 `validate_alternate` / `validate_rfc3489_compat` 之后、`validate_secure_listeners` 之前，
不依赖 feature 编译（lean 同样先看到模式冲突）：

1. `--allow-anonymous-stun`：
   - 无 `--turn` → 错误：`--allow-anonymous-stun needs --turn (without TURN the configured
     credentials already protect every Binding; omit credentials for anonymous STUN)`；
   - `--no-stun` → 互斥错误；
   - 任一 `--alternate-server` / `--alternate-allow-anonymous` → 错误，提示匿名重定向用
     `--alternate-allow-anonymous`（不与本开关组合）。
2. `--no-stun`：
   - 无 `--turn` → 错误：`--no-stun needs --turn (without TURN there would be no service)`；
   - `--allow-anonymous-stun` / `--rfc3489-compat` / `--stun-tls-listen` / `--stun-dtls-listen` /
     `--alternate-server` / `--alternate-allow-anonymous` / `--alt-listen` / `--alt-peer` /
     `--alt-port` / `--mapped-address` / `--no-software-attribute` / `--check-fingerprint` /
     `--fingerprint` / `--reflect-min-request` / `--reflect-ratio` → 明确错误（列出冲突 flag，
     不泄露 secret）。`--fingerprint-action` 已被 `fingerprint_policy` 约束，无需重复。
   - 允许：`--tcp`、`--listen`/`--listen-v6`、TURN TLS/DTLS 监听、TURN 配额/REST/集群、
     限速/在途/`--allow`/`--deny`（同时作用于 TURN 准入）。
3. `--no-udp`：
   - `--rfc3489-compat` → 错误（经典兼容仅普通 UDP）；
   - `--alt-listen` / `--alt-peer` / `--alt-port` → 错误（RFC 5780/联邦需要 UDP）；
   - 没有其它客户端入口（`!tcp && turn_tls_listen.is_empty() && turn_dtls_listen.is_empty() &&
     stun_tls_listen.is_empty() && stun_dtls_listen.is_empty()`）→ 错误，列出可接受的入口 flags。
   - 允许 `--turn-dtls-listen` / `--stun-dtls-listen`（显式 DTLS UDP 监听保留）。
- 组合校验顺序保证 `--no-stun --stun-tls-listen` 在 lean/full 都报模式冲突而非 feature 错误。
- 测试可直接调用校验函数覆盖矩阵，并至少一组真实 `run`/socket 行为测试验证拒绝发生在绑定前
  （或通过错误路径不占用端口断言）。

## 3. 运行时模型（`ServerContext`）

新增字段：

```rust
allow_anonymous_stun: bool,
no_stun: bool,
```

`--no-udp` 只影响启动绑定，不进 `ServerContext`。

### 3.1 有效 STUN 鉴权 helper

```rust
impl ServerContext {
    /// Binding requires authentication iff credentials are configured and
    /// --allow-anonymous-stun is not set. TURN methods always use context.auth.
    fn binding_requires_auth(&self) -> bool {
        self.auth.is_some() && !self.allow_anonymous_stun
    }
}
```

`decide`：

- 在解析、request 检查与 method 检查后：
  - 若 `message_method == BINDING_METHOD && context.no_stun` → `Decision::Ignore("--no-stun:
    Binding disabled")`。放在 alternate-allow-anonymous、鉴权之前，保证不产生 200/300/401。
  - `identity` 计算改为：`if !context.binding_requires_auth() { None } else { verify... }`。
    于是 `--allow-anonymous-stun` 下任何 Binding（含带错误凭据属性）直接匿名，响应不签名，
    auth 计数不增长；未配凭据默认路径完全不变（`None`）。
- `--no-stun` 不允许与 `--alternate-server` 共存，所以严格 300 分支不会遇到；
  `--allow-anonymous-stun` 同样已拒绝 alternate，无需新增 300 分支语义。
- 非 Binding method 在 `--no-stun` 下仍由既有 method 检查处理；TURN 方法先被 `turn.handle` /
  `handle_stream` 消费，不会落到这里。

`reflect_guard`：

- 用 `binding_requires_auth()` 控制 `integrity_reserve` 与 `challenge_len` 估算：开启
  `--allow-anonymous-stun` 时按实际匿名 200 估算（不把不会发出的 401 计为上限）；默认路径不变。
- 限速/在途/reflect 拒绝、`FINGERPRINT` 校验仍在 `decide_guarded` 的既有顺序执行；匿名 Binding
  仍受这些防护。

### 3.2 `--no-stun` 在各传输的落点

TURN 分发先于 STUN 回退，故只需保证回退路径沉默且 TURN 不受影响：

- **明文 UDP**（`respond_to_datagram`）：`stats.turn().handle` 处理 TURN/ChannelData；返回
  `None` 的非 TURN 帧进入 `decide_guarded` → `decide` 忽略 Binding。`--rfc3489-compat` 已互斥。
- **明文 TCP / TURN TLS**（`serve_tcp_turn` / `serve_turn_tls` → `stream_turn_loop`）：
  `turn.handle_stream` 处理 TURN；返回 `None` 的 Binding 帧进入 `decide_guarded` → `decide`
  忽略，返回 `Decision::Ignore`，循环不关连接；后续 TURN 帧继续处理。
- **TURN DTLS**（`serve_turn_dtls_connection`）：
  - 普通带 cookie Binding：`turn.handle_stream` 返回 `None` → `decide_guarded` → `Ignore`。
  - 无 cookie Request（RFC 8489 §11 的 500 分支）：若 `context.no_stun && method == BINDING_METHOD`
    → `count_ignored` + debug，不发 500；无 cookie 的 TURN 方法仍按原逻辑发标准 40 字节 500。
    无 cookie indication 仍忽略。
- **独立 STUN TLS/DTLS**：`--no-stun` 与 `--stun-tls-listen`/`--stun-dtls-listen` 已启动拒绝，
  不会启动；无需额外运行分支（测试可用 context 单测确认但不作为可达配置）。
- 统计口径：Binding 请求 `count_received` 已发生；忽略走 `count_ignored`（`rstun_requests_total`
  `result=ignored`），不进 `answered/dropped/error`；退出日志 `received != answered + dropped`
  的既有语义不变。malformed 帧仍走 `Err` → `count_error`。
- TURN 会话/配额/中继/指标完全未改。

### 3.3 `--no-udp` 绑定与启动

- `bind(addresses, plan, federation_socket, tcp, udp_enabled)`：`udp_enabled == false` 时跳过所有
  普通 UDP socket 绑定（`plan`/`federation_socket` 已被校验保证为空，函数仍显式跳过）；TCP 逻辑
  不变。`Bound.udp` 为空，不创建任何 `serve_udp` 任务。
- `run` 中 `bind(..., args.tcp, !args.no_udp)`；`secure`/TLS/DTLS 监听绑定代码不变；TURN 中继
  内部 UDP relay socket 不受影响。
- `--no-udp` + `--tcp`：按 `addresses` 绑定 TCP；`--no-udp` + 仅安全监听：不绑普通 TCP/UDP，
  只起显式安全监听；`/healthz` 的 `listeners` 数量自然等于实际启动任务数。
- 启动日志新增（仅开关开启时）：
  - `rstun: anonymous STUN Binding allowed (--allow-anonymous-stun)`
  - `rstun: TURN-only mode: STUN Binding ignored (--no-stun)`
  - `rstun: plain UDP listeners disabled (--no-udp)`

## 4. 文档 / 规格同步

- `docs/book/src/cli.md`：重生成两个 help 片段；新增“运维模式开关”小节（三个 flag + env +
  互斥 + 与 coturn 对应关系）。
- `docs/book/src/auth.md`：补充配凭据默认保护 Binding 等价 `--secure-stun`；`--allow-anonymous-stun`
  的匿名语义（含错凭据属性也匿名、不签名、TURN 仍认证、与 alternate/`--no-stun` 互斥）；
  更新 coturn 对照口径与安全监听共享路径说明。
- `docs/book/src/protocol.md`：行为表新增“`--no-stun` Binding”“`--allow-anonymous-stun`
  匿名 Binding”行；补充默认冻结说明。
- `docs/book/src/turn.md`：`--no-stun` TURN-only 语义（含 DTLS cookieless TURN 仍 500、Binding
  不计 500）、`--no-udp` 与 TURN 传输；与 coturn 差异表补三项映射（secure-stun/no-stun/no-udp）。
- `docs/book/src/faq.md`：开 realm 后 ICE 401 问题说明 rstun 默认 + `--allow-anonymous-stun`；
  TURN-only/关闭 UDP 的常见用法。
- `README.md`：摘要/协议开关/env/测试覆盖与计数按实际同步（含 env 名三个新变量）。
- `.trellis/spec/backend/{auth,turn,ops,abuse-guard,index,quality-gates}.md`：新字段/helper、
  `--no-stun` 统计与 DTLS 例外、`--allow-anonymous-stun` 反射估算、`--no-udp` 绑定/listeners、
  三个 env/flags、Required Tests 同步。

## 5. 测试策略

- **配置/校验**（纯函数单测）：
  - 三个开关的默认 false；`validate_mode_switches` 覆盖每个允许/拒绝组合与错误关键字；
  - `bind` 传 `udp=false, tcp=true` 仅产生 TCP listener；传 `udp=false, tcp=false` 为空；
  - `ops.rs` env 映射/CLI 优先/空值/falsy/非法（套用现有 switch 规则）。
- **匿名 Binding（真实请求）**：
  - 明文 UDP context（带长期 auth + turn + `allow_anonymous_stun`）：匿名 Binding 200 未签名；
    带伪造/错误凭据属性的 Binding 也匿名 200（不 401）；正常 TURN Allocate 仍 401 挑战，带合法
    长期凭据的 Allocate 成功（复用现有 TURN 测试构造）；`auth` 计数未增长；反射防护/限速仍生效。
  - full：真实 TLS 与 DTLS 的 TURN 监听/独立 STUN 监听上（至少 TURN TLS + TURN DTLS 或
    `stun_over_tls`/`stun_over_dtls` 既有路径）Binding 匿名 200 未签名，TURN/其他路径不回归。
- **TURN-only（真实连接）**：
  - 明文 UDP：TURN + `no_stun`，Binding 无响应（短超时后发送 Allocate 得 401，证明仍在服务），
    TURN Allocate 流程正常；`ignored` 计数；带 cookie/malformed 行为。
  - 明文 TCP（turn stream）：同连接先发 Binding 无响应、连接保持，再发 Allocate 得 401/成功；
    `ignored` 计数；ChannelData/TURN 不变。
  - full：TURN TLS 同 TCP 语义；TURN DTLS 普通 Binding 无响应、无 cookie Binding 不返回 500 且
    计 ignored、无 cookie TURN Allocate 仍 500、带 cookie TURN 正常挑战；独立 STUN 监听已拒绝启动。
- **`--no-udp`（真实绑定）**：
  - 真实启动或 `bind` + `serve_tcp`：选空闲端口，`--no-udp --tcp` 启动后同端口 UDP bind 成功
    （证明未绑 UDP），TCP Binding 正常；`--no-udp` 仅安全监听（full）不占普通 UDP/TCP；
    默认无 `--no-udp` 仍绑定 UDP。
  - 校验失败用例（无其他入口、`--rfc3489-compat`、`--alt-listen`/`--alt-peer`）。
- **回归**：默认字节冻结、P1/P2/RFC8489/安全监听/TURN 全套；lab `rstun-interop.sh probe/auth`、
  `rstun-abuse.sh --no-build`、`rstun-turn.sh --tls --dtls`；`cargo fmt --check`、clippy
  all/lean/tls、`cargo test`、`cargo test --all-features`、`check-docs.sh --no-build`、
  `git diff --check`。

## 6. 风险与回滚

- 风险：匿名开关误伤 TURN 鉴权；`--no-stun` 漏掉某个传输入口或误把 TURN DTLS cookieless TURN
  吞掉；`--no-udp` 仍偷偷绑定插槽/任务或关闭 DTLS；校验遗漏导致无服务/绕过；反射估算仍按 401
  高估；文档 help/env/count 漂移。
- 缓解：TURN 分发先于 STUN 回退的既有结构、`binding_requires_auth` 单点、真实 UDP/TCP/TLS/DTLS
  连接测试、校验矩阵测试、默认冻结与全量 lab/冷复核。
- 回滚按显式文件清单（`src/main.rs`、`src/ops.rs`、docs/spec/README/任务文档）；禁止工作区级
  破坏操作。三个开关均默认关闭，可按需只回退某个分支但仍需同步文档与校验。
