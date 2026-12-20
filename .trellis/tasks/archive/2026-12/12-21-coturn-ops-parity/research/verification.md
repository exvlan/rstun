# coturn 运维对等验证记录

日期：2026-12-21
任务：`.trellis/tasks/12-21-coturn-ops-parity`

## 实现摘要

- **`--allow-anonymous-stun` / `RSTUN_ALLOW_ANONYMOUS_STUN`**（默认关闭）：
  需 `--turn`（长期凭据）；启动期拒绝 `--no-stun`、`--alternate-server` /
  `--alternate-allow-anonymous`。新增 `ServerContext::binding_requires_auth()` =
  `auth.is_some() && !allow_anonymous_stun`，`decide` 的 Binding 鉴权段按该 helper 跳过
  `auth.verify`：所有传输（明文 UDP/TCP、TURN TLS/DTLS 上的 Binding 回退、独立 STUN TLS/DTLS）
  的匿名或带伪造/错误凭据属性 Binding 均直接未签名 200，不返回 401/438、不增 auth 计数；
  TURN `handle_request`/REST/ChannelData 完全不变，仍强制长期凭据。`reflect_guard` 按该 helper
  估算，匿名模式不再把不会发出的 108B 401 挑战算入上限（28B `RESPONSE-PORT` 探针按匿名成功
  响应放行）。其余响应开关/RFC 5780/限速/在途/FINGERPRINT 顺序不变。
- **`--no-stun` / `RSTUN_NO_STUN`**（默认关闭）：
  需 `--turn`；启动期拒绝 `--allow-anonymous-stun`、`--rfc3489-compat`、独立
  `--stun-tls-listen`/`--stun-dtls-listen`、`--alternate-server` /
  `--alternate-allow-anonymous`、RFC 5780 `--alt-listen`/`--alt-peer`/`--alt-port`、STUN-only
  响应/反射选项（`--mapped-address`、`--no-software-attribute`、`--check-fingerprint`、
  `--fingerprint`、`--reflect-min-request`、`--reflect-ratio`）。`decide` 在 method 检查后、
  alternate/鉴权前对 Binding Request 返回 `Decision::Ignore`：所有入口（明文 UDP/TCP、TURN
  TLS/DTLS）Binding 无响应，准入通过后计 `ignored`（准入拒绝仍计 `dropped` + admission 计数），
  stream 连接保持打开、后续 TURN 帧继续处理；TURN 方法/ChannelData/中继/配额/指标不变；
  malformed 仍计 `error`。TURN DTLS 无 cookie **Binding** 请求改为 `ignored` 不发 500，无 cookie
  **TURN** 方法仍按 RFC 8489 §11 返回标准 40B `500 Server Error`。
- **`--no-udp` / `RSTUN_NO_UDP`**（默认关闭）：
  `bind(..., udp_enabled)` 在 false 时跳过所有普通明文 UDP 绑定（含 `plan`/联邦防守性跳过），
  TCP 逻辑不变；`Bound.udp` 为空且不 spawn `serve_udp`；TURN 中继内部 UDP socket 与显式
  `--turn-dtls-listen`/`--stun-dtls-listen` DTLS 监听保留。启动期拒绝 `--rfc3489-compat` 与
  RFC 5780 `--alt-listen`/`--alt-peer`/`--alt-port`，要求至少保留一个其他客户端入口
  （`--tcp` 或任一 TURN/STUN TLS/DTLS 监听）；`/healthz` listener 计数只反映实际启动的监听。
- **CLI/env/启动校验/日志**：三个 switch 映射/CLI 优先/空值/falsy 进 `ops::ENV_FLAGS` 与
  `overlay!`；`validate_mode_switches` 在 `validate_alternate`/`validate_rfc3489_compat` 之后、
  `validate_secure_listeners` 之前且先于任何绑定执行（lean/full 都先报模式冲突）；开启时各有
  明确 info 启动日志。未新增依赖、协议属性、错误码、指标或端点。
- **文档/规格/README**：同步 `docs/book/src/{cli,auth,faq,protocol,turn}.md`、`README.md` 与
  `.trellis/spec/backend/{abuse-guard,auth,index,ops,protocol-errors,quality-gates,turn}.md`；
  `cli.md` 两个 help 片段由真实二进制重生成并逐 token 由 `check-docs.sh` 验证；记录 coturn 映射
  （rstun 配凭据即保护 Binding 等价 `--secure-stun`；匿名用 `--allow-anonymous-stun`；
  `--no-tcp`/`--no-tls`/`--no-dtls` 对应不传 opt-in 监听 flag；`--stun-only` 对应不传
  `--turn`）；`check-docs.sh` 的 `ALLOW_NON_RSTUN` 仅逐条登记文档中 coturn 对照 flag 理由
  （`--secure-stun`、`--no-tcp`、`--no-tls`、`--no-dtls`、`--stun-only`）。测试计数同步为
  lean **418** / full **446**（服务测试 140 / 166，ops 38 / 40）。

## 冷复核

1. 首轮 `trellis-check`：**0 Blocking / 2 Should-fix / 4 Nit**。
   - Should-fix：`--no-stun --stun-tls-listen` 的 run() 级“模式冲突先于 feature 错误”断言缺失；
     `--no-stun` 下限速/在途仍生效缺少直接断言（规格 Required Tests 要求）。
   - Nit：测试端口仅取 UDP 空闲/未排除主端口碰撞风险；`--secure-stun` allowlist 理由路径陈旧；
     `protocol.md` 顶部与默认关闭枚举漏 `--no-udp`；`protocol-errors.md` “五/八开关”表述含混。
   - 修复：新增第 4 组 `mode_switch_validation_runs_before_binding` run() 断言；新增真实 UDP
     `no_stun_binding_still_obeys_admission_limits`（首包 ignored/无响应，次包 dropped +
     `rate_limited_ip`/无响应，`stats=(2,0,1)`，连续 15x lean / 10x full 稳定）；改用
     `free_dual_port_addr()` / `free_tcp_port_excluding()`；同步 allowlist 理由、protocol.md、
     protocol-errors.md 与计数 418/446。
2. 二轮 `trellis-check`：**0 Blocking / 0 Should-fix / 1 Nit**。
   - 剩余 Nit：`abuse-guard.md` 与 `protocol.md` 的 `--no-stun` 行未区分“准入通过后计 ignored /
     准入拒绝仍计 dropped”。
   - 修复：两处精确化为“无响应；准入通过后计 `ignored`（不进 answered/dropped/error），准入
     拒绝仍计 `dropped` 与对应 admission 计数”。
3. 三轮 `trellis-check` 确认两处文档与实现/新测试一致，最终 **0 Blocking / 0 Should-fix /
   0 Nit**。

## 验收命令结果

```text
cargo fmt --check                                        → exit 0
cargo clippy --all-targets --all-features -- -D warnings → 无警告，exit 0
cargo clippy --all-targets -- -D warnings (lean)         → 无警告，exit 0
cargo clippy --all-targets --features tls -- -D warnings → 无警告，exit 0
cargo test                                               → 418 passed; 0 failed
cargo test --all-features                                → 446 passed; 0 failed
bash script/ci/check-docs.sh --no-build                  → ✓ 23 markdown / 2 help / 63 flags / 20 metrics
git diff --check                                         → exit 0
```

决定性测试（实现方/冷复核/主会话均实际运行）：

```text
mode_switch_validation_matrix                              → 1 passed
mode_switch_validation_runs_before_binding                 → lean/full passed（连续 10x）
no_stun_binding_still_obeys_admission_limits               → lean 15x / full 10x 通过
allow_anonymous_stun_over_udp_answers_unsigned_and_keeps_turn_auth → 1 passed
allow_anonymous_stun_over_tls_answers_unsigned_and_keeps_turn_auth → 1 passed（full）
allow_anonymous_stun_over_dtls_answers_unsigned_and_keeps_turn_auth → 1 passed（full）
no_stun_ignores_binding_over_udp_and_keeps_turn_working     → 1 passed
no_stun_ignores_binding_over_tcp_and_keeps_connection_for_turn → 1 passed
no_stun_ignores_binding_over_dtls_but_keeps_cookieless_turn_500 → 1 passed（full）
no_udp_with_tcp_runs_without_binding_udp_and_healthz_counts_only_tcp → 连续 10x 通过
no_udp_runs_with_only_a_secure_listener_and_leaves_plain_sockets_free → 1 passed（full）
```

Lab 回归：

```text
bash script/lab/rstun-interop.sh probe --no-build   → 19 项全绿
bash script/lab/rstun-interop.sh auth --no-build    → auth 全绿
bash script/lab/rstun-abuse.sh --no-build           → 全部通过
bash script/lab/rstun-turn.sh --tls --dtls          → 10 passed / 0 failed / 0 skipped
```

## 边界与遗留说明

- 三个开关全部默认关闭：默认监听集合、响应字节、指标、env 行为与旧版一致；不配 `--turn`/凭据
  时既有路径不受 `binding_requires_auth()` 影响（`auth.is_none()` 仍为 None）。
- `--allow-anonymous-stun` 显式 opt-in 允许匿名 Binding（TURN 仍认证），与 coturn 未开
  `--secure-stun` 的匿名形态对应；默认仍是“配凭据即保护 Binding”（等价常开 `--secure-stun`）。
- 不新增 coturn 配置文件/数据库/ACME 等产品面能力，不新增 `--no-tcp`/`--no-tls`/`--no-dtls`/
  `--stun-only` 在 rstun 无实际作用或默认等价的 no-op flag。
- 偶发风险复核：`turn::tests::inbound_connection_quota_closes_extra_peers` 连续 30 次 0 失败；
  新端口相关测试多次重跑稳定；最终全量 gate 主会话与冷复核均通过，无已知阻塞项。
