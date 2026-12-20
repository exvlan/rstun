# 执行计划：RFC SHOULD/边缘兼容补齐

顺序：CLI/env/启动校验 → 协议层经典帧与 DTLS helper → UDP 经典分支与 DTLS 500 接入 →
认证长度/UTF-8 边界与边缘测试 → 文档/规格/README → 全量门禁、冷复核、提交归档。
开工前状态：`planning`；须 review 通过并 `task.py start` 后才改代码。

## 0. 开工准备

- [x] review 通过后 `python3 ./.trellis/scripts/task.py start rfc-should-edge-compat`。
- [x] 读 `prd.md` / `design.md`、`implement.jsonl` 所列规格与 gap analysis 研究；确认
      `git status --short` 干净（只允许任务自身未提交变更）。
- [x] 只改任务相关文件；显式 `git add -- <paths>`；不新增运行期依赖；不触碰默认路径/
      P1/P2/RFC8489/安全监听/TURN 语义/workflow/CHANGELOG 历史。

## 1. CLI / env / 启动校验与配置长度

- [x] `src/main.rs` 增加 `Args.rfc3489_compat`（`--rfc3489-compat`）与清晰 help；
      `ServerContext.rfc3489_compat`；`run` 启动日志。
- [x] 启动校验互斥：`--rfc3489-compat` 不得与任何鉴权配置、`--turn`、`--alternate-server`/
      `--alternate-allow-anonymous` 共存；错误明确；在绑定前执行。
- [x] `src/ops.rs` 增加 `("rfc3489_compat", EnvKind::Switch)`、overlay 字段与 env 映射/CLI 优先/
      空值/非法值测试。
- [x] `src/auth.rs`/`src/main.rs` 配置长度校验：`USERNAME_MAX_BYTES=509`、`TEXT_MAX_CHARS=128`；
      `--realm` 字符数 <128；`--auth-user`/`--auth-file` 用户名 UTF-8 字节数 <509；错误文案
      清晰；补单测（CLI 与 auth-file、127/128、508/509）。

## 2. 协议层经典帧与 DTLS helper（`src/protocol.rs`）

- [x] 新增 `ClassicMessage` / `parse_classic`：同结构校验但不要求 magic cookie，保留
      cookie bytes[4..8] 与 transaction_id bytes[8..20]；默认 `parse`/`peek_frame_len` 完全不变。
- [x] 新增经典响应构造：`classic_binding_success_response`（仅 `MAPPED-ADDRESS`）与
      `classic_error_response`（ERROR-CODE + 可选 UNKNOWN-ATTRIBUTES），header 复制 cookie 与
      transaction id；复用现有属性编码，不经过现代 finalize。
- [x] 新增 `CookielessMessage` / `inspect_cookieless`：仅对无正确 cookie 且结构合法的 STUN
      识别 Request/Indication，返回标准 header 500 所需 method/transaction id；带正确 cookie 或
      畸形返回 None。
- [x] 单测：经典解析/响应字节、未知必需属性编码、畸形拒绝、默认 `BadCookie` 不变；
      `inspect_cookieless` 识别 Request/Indication/标准 cookie/畸形。

## 3. UDP 经典分支与 DTLS 无 cookie 500

- [x] `src/main.rs` 新增 `decide_classic`：parse_classic → non-request Ignore → non-Binding 经典
      400 → 未知必需属性经典 420 → Binding 成功仅 MAPPED-ADDRESS；只在 `respond_to_datagram`
      中 `context.rfc3489_compat` + `parse` 返回 `BadCookie` 时介入，绕过 `finalize_decision`；
      统计/发送复用现有路径；限速/准入自然复用。
- [x] `serve_stun_dtls_connection`：在 rate/count_received 后、`decide_guarded` 前调用
      `inspect_cookieless`；Request → 标准 500（`error_response(txn, method, 500, "Server Error")`）
      经 `conn.send` + answered/dropped 计数；Indication → ignored 不响应；正常路径不变。
- [x] `serve_turn_dtls_connection`：同样在 `turn.handle_stream` 前分流；500 经 writer
      `sender.try_send`（满则 dropped）；不改变会话注册/释放/TURN 正常分发。
- [x] 真实 UDP/DTLS 测试：经典 UDP 成功/420/400/indication/默认丢弃/与开关组合；DTLS 无 cookie
      Request 500 与 indication 忽略（独立 STUN DTLS + TURN DTLS），正常带 cookie 路径与鉴权/
      TURN 不回归；TCP/TLS/DTLS 不走经典兼容。

## 4. 运行期认证边界与边缘测试

- [x] `src/auth.rs` helper `valid_username`（<509 bytes + UTF-8）与 `valid_text`（<128 chars +
      UTF-8）；接入 short-term USERNAME、long-term NONCE/REALM/USERNAME；值无效 401，保留既有
      缺失→400、nonce→401、bid-down→400、MAC→401、过期→438 顺序与合法值行为。
- [x] 服务端 SOFTWARE/ERROR-CODE reason 长度测试（<128 字符）。
- [x] 边缘认证测试：username 508/509 bytes、非 UTF-8；realm 127/128 chars；nonce 长/非 UTF-8；
      `USERHASH`+legacy MD5 → 200 + MI；`USERHASH`+显式 MD5 → 401；MI-SHA256 16/24/28 字节 →
      401；配置校验边界。
- [x] 确认默认未配凭据路径不新增属性解析、冻结字节测试不变。

## 5. 文档与规格

- [x] `docs/book/src/cli.md`：更新真实 `--help` 片段（含 `--rfc3489-compat`），补 env 说明。
- [x] `docs/book/src/{protocol,auth,faq,nat-discovery,rate-limit}.md`、`README.md`、
      `docs/interop-matrix.md`（如新增证据）：
      - 经典兼容行为/互斥/响应形状/与 `--mapped-address` 区别；
      - DTLS 无 cookie 500（RFC 8489 §11）及 TLS/TCP 边界；
      - 认证长度/UTF-8 边界、USERHASH+MD5、MI-SHA256 不截断；
      - 非 Binding 400 的已知偏离（修正 RFC 引用）、SOFTWARE 可配置口径、未实现边界
        （domain ALTERNATE-SERVER / ALTERNATE-DOMAIN、OpaqueString 等）；
      - 测试计数与证据按实际同步。
- [x] `.trellis/spec/backend/{protocol-errors,auth,ops,abuse-guard,turn,quality-gates,index}.md`
      同步契约/flags/env/测试要求；如新增/调整文档指标或 flag 由 `check-docs.sh` 自动校验。
- [x] `bash script/ci/check-docs.sh --no-build` 通过（不绕过 allowlist）。

## 6. 门禁、复核与归档

- [x] 全量验证：
      `cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`（并确认
      lean/`--features tls` 无警告）、`cargo test`、`cargo test --all-features`、
      `bash script/ci/check-docs.sh --no-build`、`git diff --check`。
- [x] 回归 lab：`rstun-interop.sh probe/auth`、`rstun-abuse.sh --no-build`、
      `rstun-turn.sh --tls --dtls`（及 cert 相关如受影响）；记录原始摘要。
- [x] 独立冷复核（`trellis-check`）：只读挑错 + 亲自跑验收；首轮问题退回实现修复，复核至
      0 Blocking/0 Should-fix/0 Nit。
- [x] 写 `research/verification.md`，更新 PRD AC/implement 勾选，显式文件提交、推送 `main`，
      等 CI/Docs/Schedule guard 成功；`task.py archive --skip-branch-validation`，推送并验证
      归档 CI/guard。
- [x] 回滚按显式文件清单（`git restore -- <files...>`），禁止工作区级破坏命令。

## 验证命令清单

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo test --all-features
bash script/ci/check-docs.sh --no-build
git diff --check
bash script/lab/rstun-interop.sh probe --no-build
bash script/lab/rstun-interop.sh auth --no-build
bash script/lab/rstun-abuse.sh --no-build
bash script/lab/rstun-turn.sh --tls --dtls
```
