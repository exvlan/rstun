# 执行计划：P2 STUN 对等小项

顺序：响应 FINGERPRINT → SOFTWARE 开关 → TLS/DTLS Binding 测试 → 文档/规格 → 全量门禁。
开工前状态：`planning`；须 review 通过并 `task.py start` 后才改代码。

## 0. 开工准备

- [x] review 通过后 `python3 ./.trellis/scripts/task.py start stun-p2-parity`。
- [x] 读 `prd.md` / `design.md`、`.trellis/spec/backend/{protocol-errors,auth,abuse-guard,ops}.md`、
      相关 docs（`protocol/auth/cli/rate-limit/turn/faq`）与 P1 归档验证记录。
- [x] `git status --short` 干净；显式文件提交/回滚。

## 1. 响应 FINGERPRINT（opt-in）

- [x] `src/protocol.rs`：新增 `append_fingerprint`（CRC/Length 规则 + 单测；与 `check_fingerprint`
      往返、PADDING 后为末位、RFC 5769 独立重算一致）。
- [x] `src/main.rs`：`Args.fingerprint` + `ServerContext.respond_fingerprint`；`decide_guarded`
      所有 STUN Binding 响应出口统一 finalize（含快速路径、fingerprint_guard 400、reflect 400、
      auth 401/438、300、200）；`500` 保持不追加并记录；`reflect_guard` 估算含 +8。
- [x] `src/ops.rs`：`fingerprint` env 映射 `RSTUN_FINGERPRINT` + overlay/测试。
- [x] 测试：默认冻结不变；`--fingerprint` 下 200/401/420/300 响应末位 FINGERPRINT Valid；
      PADDING 后仍末位；认证签名响应可与 FINGERPRINT 共存且 MI 可验；`--check-fingerprint` 组合；
      反射估算/边界（28B 通过、40B 若超限按实际拒绝并文档说明）。

## 2. SOFTWARE 关闭（opt-in）

- [x] `Args.no_software_attribute` + `ServerContext.hide_software`；`answer_software` 返回空；
      `ops` env `RSTUN_NO_SOFTWARE_ATTRIBUTE` + 测试。
- [x] 测试：默认响应字节不变；开启后 STUN 200 无 `SOFTWARE`（含反射小探针路径）；
      与 `--fingerprint`/`--mapped-address`/RFC 5780 组合；TURN 行为不变（文档边界）。

## 3. Binding over TLS/DTLS 测试

- [x] 检查现有 `serve_turn_stream` / `serve_turn_dtls_connection` / `load_secure_material` 测试可复用
      入口；准备 `tests/fixtures/ecdsa-test-only.{crt,key}.pem`（一次性自签 ECDSA P-256，长有效期）
      并更新 `tests/fixtures/README.md`。
- [x] TLS 测试（`cfg(feature="tls")`）：真实 TLS 客户端连接 → 匿名 Binding 得 401（REALM/NONCE/
      PASSWORD-ALGORITHMS）→ 长期凭据签名 Binding 得 200 + XOR-MAPPED-ADDRESS + 可验签 MI；
      read timeout/轮询≥2s，避免固定短 sleep 与固定端口。
- [x] DTLS 测试（`cfg(feature="dtls")`）：优先真实 `webrtc-dtls` 连接走 `serve_turn_dtls_connection`；
      若自签信任配置不可行则用进程内 `Conn` mock 测试回退决策并记录限制；不新增依赖。
- [x] 更新 `docs/book/src/turn.md` 并跑 `cargo test --all-features` 相关测试。

## 4. 文档与规格

- [x] `docs/book/src/protocol.md`：新 flag、响应属性顺序/默认冻结、500/TURN 边界、check vs respond；
      更新请求响应表/兼容开关/RFC 支持子集。
- [x] `docs/book/src/cli.md`（help 片段必须与新 `--help` 一致）、`auth.md:80`、`faq.md:17`
      （coturn 需 `--secure-stun`）、`rate-limit.md`（fingerprint 估算 +8/边界）、`README.md`
      （摘要、flag 引用、测试计数按实际同步）。
- [x] `.trellis/spec/backend/protocol-errors.md`、`abuse-guard.md`、`ops.md`（及 index 如需）
      同步新契约/估算/边界与测试要求。
- [x] 运行 `bash script/ci/check-docs.sh --no-build`，按提示同步 docs 的 help 片段/flag/env。

## 5. 门禁、探针与归档

- [x] 全量验证：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
      `cargo test`、`cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check`；按需跑 `script/lab/rstun-interop.sh probe` / `rstun-abuse.sh --no-build`
      确认未退化。
- [x] 冷复核（独立 subagent 只读挑错 + 亲自跑验收）；修复后显式文件提交（仅 `git add -- <paths>`），
      推送 `main`，等 CI/Docs 成功；写 `research/verification.md`，更新 AC，`task.py archive`
      归档并验证归档 CI。
- [x] 回滚按子项显式文件恢复（`git restore -- <file...>`），禁止工作区级破坏命令。

## 验证命令清单

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo test --all-features
bash script/ci/check-docs.sh --no-build
git diff --check
```
