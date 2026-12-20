# 执行计划：独立 STUN over TLS/DTLS listener 与 ALPN

顺序：校验/env/ops → 材料与 ALPN 双配置 → 独立 TLS/DTLS 监听与 STUN 流/ datagram 循环 →
指标作用域 → 测试/文档/规格 → 全量门禁与归档。
开工前状态：`planning`；须 review 通过并 `task.py start` 后才改代码。

## 0. 开工准备

- [ ] review 通过后 `python3 ./.trellis/scripts/task.py start standalone-stun-tls-dtls`。
- [ ] 读 `prd.md` / `design.md`、`.trellis/spec/backend/{turn,ops,auth,protocol-errors,quality-gates,index}.md`、
      P1/P2/RFC8489 归档验证记录；确认 `git status --short` 干净。
- [ ] 只改任务相关文件/显式 `git add -- <paths>`；不新增运行期依赖；不触碰默认路径/TURN 语义/
      workflow/CHANGELOG 历史。

## 1. CLI / 校验 / env

- [ ] `src/main.rs` 增加 `stun_tls_listen` / `stun_dtls_listen` Args（重复 `SocketAddr`）及清晰
      help；`ServerContext` 若需要（如无需改动则保持）。
- [ ] 拆分 `build_turn` 的 TURN 专属校验与共享 `validate_secure_listeners`：
      - `--stun-tls-listen`/`--stun-dtls-listen` 无需 `--turn`；
      - feature gate（lean 报 `tls`/`dtls` + `--features tls,dtls`）；
      - 四类安全监听统一 cert/key 成对/必需、`--tls-cert-poll` 需任一安全监听；
      - `--turn-tls-listen`/`--turn-dtls-listen` 仍要求 `--turn`；
      - `needs_dtls` = 任一 DTLS（turn 或 stun）监听。
- [ ] `src/ops.rs` 加 `stun_tls_listen`/`stun_dtls_listen` env 映射（`RSTUN_STUN_TLS_LISTEN`/
      `RSTUN_STUN_DTLS_LISTEN`）与 overlay/测试（CLI 优先、空值、非法值）。
- [ ] 单测覆盖新 flags feature gate、无 `--turn` 通过、half cert/key、无安全监听给 cert/key/poll、
      TURN 专属仍拒绝、env 映射。

## 2. 材料与 ALPN / 观测

- [ ] `SharedMaterial` 拆 `tls_turn`（ALPN `stun.turn`）与 `tls_stun`（ALPN `stun.nat-discovery`）；
      `load_secure_material` 用同一 cert/key 构建两份 `ServerConfig` 并一次 swap；DTLS 配置不变
      （webrtc-dtls 无 ALPN API，文档登记限制）。
- [ ] `serve_turn_tls` 改用 `tls_turn`；新增 `serve_stun_tls` 使用 `tls_stun`；更新测试/字段引用。
- [ ] `SecureStats`/`ServerStats` 增加作用域，`ops.rs` 输出：
      TURN 安全监听 → 既有 `rstun_turn_tls_reload_total`/`rstun_turn_tls_cert_expires_seconds`；
      STUN 安全监听 → 新增 `rstun_stun_tls_reload_total`/`rstun_stun_tls_cert_expires_seconds`；
      共享同一计数/到期；默认无 secure 无证书指标。更新 ops 单测/退出日志如需要。
- [ ] `run`: `secure` 构造、`cert_poll_interval`、reloader 启动条件改为 `has_secure`（含新监听）。

## 3. 独立 STUN TLS/DTLS 监听与循环

- [ ] 抽取现有 plain TCP STUN-only 循环为泛型 `serve_stun_stream<S>(stream, peer, local,
      context, software, stats, permit)`（保留现有错误/500/限速/分帧/drain 行为），plain TCP
      无 TURN 复用，既有 TCP 测试保持；有 `--turn` 的 plain TCP 仍走 `serve_tcp_turn`。
- [ ] 新增 `serve_stun_tls` accept loop（不依赖 `stats.turn()`）：绑定/日志/health listener 计数/
      inflight permit/5s TLS 握手/成功走 `serve_stun_stream(..., Transport::Tcp)`/失败/超时 debug。
- [ ] 新增 `serve_stun_dtls` accept loop（不依赖 `stats.turn()`）：复用 DTLS UDP listener +
      handshake accept filter + inflight permit + 5s 握手；新增 `serve_stun_dtls_connection`：
      datagram recv/drain/check_rates/decide_guarded(Transport::Udp)/response encodable +
      conn.send/忽略/错误计数/关闭（无 TURN dispatcher、无 cluster session）。
- [ ] `run` 中绑定并 spawn 新监听（全部先绑定后服务；绑定失败启动失败）；日志/health listeners
      计数包含新监听；`--stun-*` 不加入 TURN cluster 端口集合/ownership（文档写明）。
- [ ] 确认 `--turn` 关闭时新监听仍工作；开启 `--turn` 时 STUN 新监听仍只走 STUN 决策（不处理
      TURN/ChannelData），TURN 监听原语义不变。

## 4. 测试

- [ ] `src/main.rs` 真实 TLS 测试：
      - 匿名 Binding 200 + XOR-MAPPED-ADDRESS（无 `--turn`/无鉴权）；
      - ALPN `stun.nat-discovery` 协商成功、无 ALPN 成功、只带 `stun.turn`/未知 ALPN 失败；
      - 长期鉴权（401 → 签名 200）、`--fingerprint`/`--no-software-attribute` 组合经 TLS 生效；
      - TURN `Allocate` 在 STUN TLS 监听上 400（无 `--turn`）。
- [ ] 真实 TURN TLS 测试保留并补 ALPN：`stun.turn` 成功、仅 `stun.nat-discovery` 失败、无 ALPN
      成功；既有 Binding over TLS/DTLS 测试通过。
- [ ] 真实 DTLS STUN 测试：匿名 Binding 200 + XOR-MAPPED-ADDRESS；可选带凭据 401/200；握手超时/
      inflight 拒绝/多帧/关闭清理；无 ALPN 限制说明。
- [ ] 流/热载/配置测试：多帧/半包/畸形头/限速拒绝；`SharedMaterial` 双 TLS 配置与 reload 保留旧
      材料/新连接用新材料（STUN TLS 使用 `tls_stun`）；仅 STUN 安全监听启动 reloader；指标作用域
      三组合；/healthz listeners 计数。
- [ ] 更新所有旧测试/helper 构造字段（新 Args 默认、SharedMaterial 字段、SecureStats 作用域）；
      README 测试计数按实际同步。

## 5. 文档与规格

- [ ] `docs/book/src/cli.md`：重生成/更新 help 片段（新 flags/文案）并逐 token 通过 check-docs；
      补充新 flags/env。
- [ ] `docs/book/src/{protocol,auth,turn,rate-limit,faq}.md`、`README.md`、`docs/interop-matrix.md`：
      独立 STUN TLS/DTLS 用法、ALPN `stun.nat-discovery`/`stun.turn`、无 ALPN 兼容/不匹配失败、
      DTLS 无 ALPN 上游限制、材料/PKCS#8 规则、热载、Binding-only 与 RFC 5780 边界、cluster 不纳入、
      防火墙建议、新指标族。
- [ ] `.trellis/spec/backend/{turn,ops,auth,protocol-errors,quality-gates,index}.md` 同步契约/指标
      作用域/新 flags/env/测试要求；如新增独立 backend spec，同步 README/spec 索引。
- [ ] `bash script/ci/check-docs.sh --no-build`（不得绕过 allowlist；如新增文档指标/flag 按门禁同步）。

## 6. 门禁、复核与归档

- [ ] 全量验证：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
      `cargo test`、`cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check`；运行 `bash script/lab/rstun-interop.sh probe`、`auth`、
      `bash script/lab/rstun-abuse.sh --no-build`；TURN lab（`rstun-turn.sh --tls`/`--dtls` 或相关
      --only 项）确认未退化。
- [ ] 独立冷复核（只读挑错 + 亲自跑验收），修复后显式文件提交（仅 `git add -- <paths>`），推送
      `main`，等 CI/Docs/Schedule guard 成功；写 `research/verification.md`，更新 PRD AC/implement
      勾选，`task.py archive --skip-branch-validation`，推送并验证归档 CI。
- [ ] 回滚按显式文件清单（`git restore -- <files...>`），禁止工作区级破坏命令。

## 验证命令清单

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo test --all-features
bash script/ci/check-docs.sh --no-build
git diff --check
bash script/lab/rstun-interop.sh probe
bash script/lab/rstun-interop.sh auth
bash script/lab/rstun-abuse.sh --no-build
bash script/lab/rstun-turn.sh --tls --dtls   # 视本地工具可用性/时间
```
