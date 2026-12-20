# 独立 STUN over TLS/DTLS listener 与 ALPN 验证记录

日期：2026-12-20
任务：`.trellis/tasks/12-20-standalone-stun-tls-dtls`

## 实现摘要

- **独立监听与校验**：新增重复 flags `--stun-tls-listen` / `--stun-dtls-listen`，不要求
  `--turn` 或长期凭据；`validate_secure_listeners` 统一收口四类安全监听
  （`--turn-tls-listen` / `--turn-dtls-listen` / `--stun-tls-listen` / `--stun-dtls-listen`）
  的 feature gate、cert/key 成对/必需校验与 `--tls-cert-poll`，`--turn-tls-listen` /
  `--turn-dtls-listen` 仍由 `build_turn` 要求 `--turn`；lean 构建对 TLS/DTLS 单独或组合
  误用均明确列出 feature、相关 flag 与 `--features tls,dtls`。DTLS 材料约束（PKCS#8、
  ECDSA P-256/Ed25519）仅在任一 DTLS 监听启用时应用。`RSTUN_STUN_TLS_LISTEN` /
  `RSTUN_STUN_DTLS_LISTEN` 接入 env 映射、CLI 优先、空值忽略、非法值失败。
- **共享材料与 ALPN**：`SharedMaterial` 拆分为 `tls_turn`（ALPN `stun.turn`）与 `tls_stun`
  （ALPN `stun.nat-discovery`），同一 cert/key 构建并在成功 reload 时一次 swap；失败保留旧
  材料。rustls 行为：匹配 ALPN 协商成功、无 ALPN 客户端兼容成功、仅不匹配 ALPN 握手失败，
  TURN/STUN 角色端口互不误协商。DTLS 配置不变（已核对 `webrtc-dtls 0.12` 无 ALPN API，
  专用端口边界写入文档/规格）。
- **监听循环与复用**：抽取泛型 `serve_stun_stream<S>` 供 plain TCP 无 TURN 分支与
  `serve_stun_tls` 共用，保持既有分帧/限速/响应编码/500 兜底/drain 语义与默认字节冻结；
  `serve_stun_tls` 使用 `tls_stun` 与 5s 握手超时；`serve_stun_dtls` /
  `serve_stun_dtls_connection` 复用 DTLS UDP listener + 握手 accept filter、in-flight
  permit、每 datagram 速率检查与 `decide_guarded(Transport::Udp)`，不依赖 TURN 表或集群
  ownership。全部安全监听先绑定后服务，任一 bind 失败即启动失败；新监听计入 `/healthz`
  listeners 数。
- **指标作用域**：`SecureStats` 记录 `turn_scope`/`stun_scope`；`/metrics` 仅在配置对应
  安全监听时输出 `rstun_turn_tls_*` 与/或新增 `rstun_stun_tls_reload_total{result=ok|failed}` /
  `rstun_stun_tls_cert_expires_seconds`，共享同一计数与到期值；默认无安全监听不输出证书
  指标。
- **测试与文档**：真实 `tokio-rustls` / `webrtc-dtls` 客户端测试覆盖匿名 Binding
  （200 + `XOR-MAPPED-ADDRESS`）、ALPN 三种路径、TURN Allocate 400、鉴权 401→签名 200、
  `--fingerprint`/`--no-software-attribute`、DTLS in-flight 拒绝、TURN TLS ALPN 兼容、
  证书热载与仅 STUN TLS 的 `run` 级指标/轮询集成测试；同步 `docs/book/src/{cli,protocol,auth,turn,rate-limit,faq}.md`、
  `README.md`、`docs/interop-matrix.md`、`.trellis/spec/backend/{turn,ops,auth,protocol-errors,quality-gates,index}.md`、
  `script/ci/check-docs.sh` 与测试计数（lean 385 / full 405）。无新增运行期依赖，未改
  workflow/CHANGELOG 历史/TURN 中继语义/默认无 flag 路径。

## 冷复核

1. 首轮 `trellis-check`：**0 Blocking / 2 Should-fix / 2 Nit**。
   - Should-fix 1：lean 构建 DTLS flag + cert/key 被 TLS gate 先截获，文案只提 `tls`
     feature 且漏 DTLS flag → 拆分 feature 检查并补组合 lean 负例
     `lean_build_reports_dtls_feature_when_dtls_flags_carry_cert_material`。
   - Should-fix 2：仅 STUN 安全监听的 reloader 启动与指标作用域缺少 `run` 级集成测试
     → 新增 `run_stun_tls_only_exposes_stun_metrics_and_reloads_certificate`，真实
     `/metrics` 断言仅出现 `rstun_stun_tls_*`，`--tls-cert-poll 1` 轮换证书后等待
     `reload_total{result="ok"} 1` 且到期 gauge 变化（无固定短 sleep）。
   - Nit：FAQ `TLS(TLS)` 笔误修正；`SecureScopes` 改用
     `#[cfg_attr(not(feature = "tls"), allow(dead_code))]`。
2. 二次 `trellis-check`：**0 Blocking / 0 Should-fix / 0 Nit**；修复后无越界改动，
   README 计数与实际一致，新增 `run` 集成测试单独重复运行 4 次均通过（约 1.01s/次）。

## 验收命令结果

```text
cargo fmt --check                                        → exit 0
cargo clippy --all-targets --all-features -- -D warnings → 无警告，exit 0
cargo test                                               → 385 passed; 0 failed
cargo test --all-features                                → 405 passed; 0 failed
cargo test --features tls                                → 399 passed; 0 failed
bash script/ci/check-docs.sh --no-build                  → ✓ 23 markdown / 2 help / 57 flags / 20 metrics
git diff --check                                         → exit 0
```

新增测试抽查：

```text
cargo test lean_build_reports_dtls_feature_when_dtls_flags_carry_cert_material
→ 1 passed

cargo test --all-features run_stun_tls_only_exposes_stun_metrics_and_reloads_certificate
→ 1 passed（重复 4 次通过）
```

Lab 回归（首轮冷复核独立运行；修复轮仅动校验文案/测试/文档，运行期监听逻辑未变）：

```text
bash script/lab/rstun-interop.sh probe --no-build   → 19 项全绿
bash script/lab/rstun-interop.sh auth --no-build    → 1 项全绿（全部 auth 断言）
bash script/lab/rstun-abuse.sh --no-build           → 全部通过
bash script/lab/rstun-turn.sh --tls --dtls          → 10 passed / 0 failed / 0 skipped
bash script/lab/rstun-turn.sh --no-build --only cert-reload → 1 passed
bash script/lab/rstun-turn.sh --no-build --only cert-poll   → 1 passed
```

## 边界与遗留说明

- DTLS ALPN 协商未实现：`webrtc-dtls 0.12` 无 ALPN API；STUN DTLS 与 TURN DTLS 保持
  专用端口，不新增依赖、不修改上游，文档/FAQ/README/spec 已登记后续升级路径。
- 不支持同端口明文/TLS 或 STUN/TURN 自动嗅探；独立 STUN 安全监听只处理 STUN Binding
  决策路径（TURN 方法在无 TURN 时走既有不支持方法路径），不纳入 TURN 集群 ownership。
- 默认无新 flag 的监听集合、响应字节、指标族与 env 行为保持不变；P1/P2/RFC 8489
  语义与 TURN 中继行为无回归。
- 证书轮换新集成测试依赖 1s 轮询与 10s 等待上界；正常 CI 调度余量充足，使用真实 HTTP
  轮询断言而非固定短 sleep。
