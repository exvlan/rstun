# coturn 运维对等（secure-stun / --no-stun 等）

## Goal

补齐 coturn 运维侧真实缺失且可生效的对等开关，保持默认行为与既有 P1/P2/RFC 8489/安全监听/TURN
语义不变：

1. **STUN 鉴权解耦**（coturn 无 `--secure-stun` 的匿名 Binding 形态）；
2. **`--no-stun` TURN-only**；
3. **`--no-udp` 关闭普通明文 UDP 监听**。

同时统一 env 映射、启动期互斥校验、运维日志、文档/规格与真实连接测试。

## Background

- 目前 rstun 配了任何凭据（或 `--turn` 的长期凭据）就对所有 Binding 强制认证，等价于 coturn
  “常开 `--secure-stun`”，无法选择匿名 Binding；coturn 4.6.1 实测默认匿名 Binding 200，加
  `--secure-stun` 才 401。
- 目前 `--turn` 下 Binding 仍被应答，没有 TURN-only 模式；coturn 4.6.1 `--no-stun` 对 UDP/TCP
  Binding 均无响应（TCP 连接保持打开）。
- 普通明文 UDP 监听目前恒开，只能 `--tcp` 加开 TCP；无法做 TCP-only / TLS-only 等部署。
- `docs/book/src/{auth,faq}.md` 的 coturn 对照口径已注明 coturn 需 `--secure-stun`，本任务补上
  rstun 对等开关并保持文档一致。

## Requirements

### R1 `--allow-anonymous-stun`（opt-in 匿名 Binding，等价 coturn 未开 `--secure-stun`）

- 新 flag `--allow-anonymous-stun` 与 env `RSTUN_ALLOW_ANONYMOUS_STUN`，默认关闭。
- 仅允许与 `--turn`（必然有长期凭据）同用；启动期拒绝与 `--no-stun`、`--alternate-server` /
  `--alternate-allow-anonymous` 共存，错误说明原因，先于任何绑定。
- 开启后：Binding 在所有传输（明文 UDP/TCP、TURN TLS/DTLS 上的 Binding 回退、独立 STUN
  TLS/DTLS）上作为匿名请求直接处理，不查凭据、不计 auth 计数；响应与“未配凭据”的匿名 Binding
  相同（默认 200 + `XOR-MAPPED-ADDRESS` + `SOFTWARE`，无签名；仍受 `--mapped-address` /
  `--fingerprint` / `--no-software-attribute` / RFC 5780 等既有开关影响）。请求即使携带伪造/
  错误凭据属性也按匿名处理，不返回 401/438。
- TURN 方法（Allocate/Refresh/CreatePermission/ChannelBind/Connect/ConnectionBind）、
  ChannelData、TURN 鉴权与 REST 完全不变，仍强制长期凭据。
- 准入、限速、在途上限、反射防护、FINGERPRINT 校验保持原顺序；反射防护按“实际匿名 Binding”
  估算，不把不会发出的 401 挑战算进上限。
- 默认关闭时（含仅配凭据不开此 flag）所有既有 401/438/签名 200 与字节冻结不变。

### R2 `--no-stun`（TURN-only）

- 新 flag `--no-stun` 与 env `RSTUN_NO_STUN`，默认关闭；启动校验要求 `--turn`。
- 启动期拒绝与下列配置共存（明确报错、先于绑定）：
  `--allow-anonymous-stun`、`--rfc3489-compat`、`--stun-tls-listen`、`--stun-dtls-listen`、
  `--alternate-server`、`--alternate-allow-anonymous`、RFC 5780 `--alt-listen` / `--alt-peer` /
  `--alt-port`，以及 STUN-only 响应/反射选项（`--mapped-address`、`--no-software-attribute`、
  `--check-fingerprint`、`--fingerprint`、`--reflect-min-request`、`--reflect-ratio`）。
  限速/在途/allow/deny（同时作用于 TURN 准入）、`--tcp`、TURN TLS/DTLS 监听、TURN 配额/REST/
  集群等允许。
- 运行时：所有入口（明文 UDP/TCP、TURN TLS/DTLS）收到现代 Binding Request 一律**无响应**并计入
  `ignored`；TURN DTLS 上无 cookie 的 Binding Request 同样不返回 500（无 cookie 的 TURN 请求仍按
  RFC 8489 §11 返回 `500 Server Error`）；malformed 帧仍按既有错误路径计数；stream（TCP/TLS/DTLS）
  连接保持打开，后续 TURN 帧正常处理；TURN 方法、ChannelData、中继/配额/指标完全不变。
- 默认关闭时 Binding 行为、响应字节、监听与指标不变。

### R3 `--no-udp`（关闭普通明文 UDP 监听）

- 新 flag `--no-udp` 与 env `RSTUN_NO_UDP`，默认关闭。
- 开启后不绑定普通明文 UDP 监听（`--listen`/`--listen-v6` 的 UDP 侧、默认 `0.0.0.0:3478` 的
  UDP），TURN 中继使用的内部 UDP socket 不受影响；显式 `--turn-dtls-listen` /
  `--stun-dtls-listen` 的 DTLS 监听仍保留（不是普通明文 UDP）。
- 必须至少保留一个其他客户端入口：`--tcp`、`--turn-tls-listen`、`--turn-dtls-listen`、
  `--stun-tls-listen`、`--stun-dtls-listen` 之一；否则启动失败（避免无服务进程）。
- 启动期拒绝与 `--rfc3489-compat`、RFC 5780 `--alt-listen` / `--alt-peer` / `--alt-port`
  共存，错误说明原因，先于绑定。
- 允许与 `--tcp` 组合得到 TCP-only STUN/TURN；允许仅安全监听（例如 `--turn --turn-tls-listen`）；
  `/healthz` 的 listener 计数与 `/metrics` 只反映实际启动的监听；无 UDP 监听时不额外创建 UDP
  任务。
- 默认关闭时绑定集合/监听数/行为完全不变。

### R4 CLI / env / 启动日志

- 三个开关均映射 `RSTUN_<FLAG>`（`RSTUN_ALLOW_ANONYMOUS_STUN` / `RSTUN_NO_STUN` /
  `RSTUN_NO_UDP`），遵循既有 switch 规则（`1/true/yes/on`；空值视为未设置；CLI 优先；值名进
  `applied_env`）。
- 启动校验全部在绑定 socket 之前；开启时打印明确 info 日志。
- 不新增响应属性、错误码、指标名、端点或运行期依赖。

### R5 文档、规格与验证

- 更新 `docs/book/src/{cli,auth,faq,turn,protocol}.md`、`README.md` 与相关
  `.trellis/spec/backend/*`：开关行为/互斥表/env、coturn 对照（`--secure-stun` ↔ 默认安全 +
  `--allow-anonymous-stun`、`--no-stun`、`--no-udp`；说明 `--no-tcp`/`--no-tls`/`--no-dtls`
  在 rstun 对应“不传 opt-in flag”，`--stun-only` 对应“不传 `--turn`”）、默认冻结与测试计数。
- `docs/book/src/cli.md` 的两个 help 片段与真实二进制逐 token 一致，`check-docs.sh --no-build`
  通过（不绕过 allowlist）。
- 全量门禁、lab 回归、独立冷复核至 `0 Blocking / 0 Should-fix / 0 Nit`。

## Non-goals

- 不改 TURN 中继/配额/TURN REST/认证算法/nonce/安全监听 ALPN/证书热载/集群语义。
- 不新增 coturn 的配置文件/数据库/redis/ACME/CLI/Web-admin/pidfile/日志文件等产品面能力。
- 不新增 `--no-tcp` / `--no-tls` / `--no-dtls` / `--stun-only` 这类在 rstun 无实际作用或已默认
  等价的 no-op flag；不新增名为 `--secure-stun` 的假开关（rstun 配凭据即安全，匿名用
  `--allow-anonymous-stun`）。
- 不做 TCP allocation peer 白黑名单、alternate-server 多目标/TURN Allocate 重定向等其它差距项。

## Acceptance Criteria

- [ ] `--allow-anonymous-stun`：真实 UDP + TURN 环境下匿名/带错凭据 Binding 均 200 未签名，
      TURN `Allocate` 仍 401 挑战且合法长期凭据可成功；TURN TLS/DTLS 或独立安全监听真实连接验证
      同一共享决策路径（按 feature 覆盖）；启动校验拒绝无 `--turn`、`--no-stun`、
      `--alternate-server` 组合；默认关闭时现有 401/438/签名测试不变。
- [ ] `--no-stun`：真实 UDP/TCP（及 full 下 TURN TLS/DTLS）Binding 无响应并计 `ignored`，
      同连接后续 TURN 请求仍得到 401/成功；DTLS 无 cookie Binding 不再 500、无 cookie TURN 仍
      500；启动校验拒绝所有列出的冲突项且要求 `--turn`；TURN 全量测试不回归。
- [ ] `--no-udp`：真实启动验证普通 UDP 端口未绑定且 `--tcp` 回应正常；`--no-udp` 仅配安全
      监听可用（full）；启动校验拒绝无其它入口、`--rfc3489-compat`、RFC 5780 组合；默认绑定不变。
- [ ] 三个 env 映射/CLI 优先/空值/开关值测试通过；启动校验先于绑定；日志含新开关。
- [ ] 文档/规格/README/help 片段同步，`check-docs --no-build` 通过，测试计数与实测一致。
- [ ] `cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`（并确认
      lean、`--features tls` 无警告）、`cargo test`、`cargo test --all-features`、
      `git diff --check` 全过；lab `rstun-interop.sh probe/auth`、`rstun-abuse.sh`、
      `rstun-turn.sh --tls --dtls` 全绿。
- [ ] 独立冷复核达到 `0 Blocking / 0 Should-fix / 0 Nit`，验证记录落盘，任务提交/推送/归档后
      CI、Docs、Schedule guard 全绿。
