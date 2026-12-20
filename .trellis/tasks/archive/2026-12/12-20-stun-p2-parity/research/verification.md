# P2 STUN 对等小项验证记录

日期：2026-12-20
任务：`.trellis/tasks/12-20-stun-p2-parity`

## 实现摘要

- **响应 FINGERPRINT（opt-in）**：`--fingerprint`（`RSTUN_FINGERPRINT`，默认关）。新增
  `protocol::append_fingerprint`（校验 STUN 头/长度/4 对齐/属性结构，按 RFC 5389 §15.5 先改
  `Length` 再算 CRC，末位追加 `0x8028`；已有合法末位 FINGERPRINT 不重复追加）。`decide_guarded`
  出口统一 `finalize_decision` 覆盖 200/300/400/401/420/438/反射 400 及不支持方法 400；`500`
  固定 40B 不追加，TURN 响应不改。与 `--check-fingerprint` 独立可组合；`PADDING` 后仍为末位，
  MI 可验签。`binding_success_response_reserved` 为尾部属性（MI + FINGERPRINT）预留空间，
  `decide` 与 `reflect_guard` 共用同一预留，超大 `PADDING` 估算=实发，并避免认证路径 u16 溢出；
  `REFLECT_ALLOWANCE=48` 不变，默认响应字节冻结。
- **SOFTWARE 关闭（opt-in）**：`--no-software-attribute`（`RSTUN_NO_SOFTWARE_ATTRIBUTE`，默认关）。
  `answer_software` 在开关开启时返回空（优先于反射小探针省略逻辑）；仅 STUN Binding 成功响应
  受影响，错误响应本不带，TURN 成功响应仍带 `SOFTWARE`（边界测试锁定）。
- **Binding over TLS/DTLS 测试**：`binding_over_tls_uses_the_stun_auth_path` 启动真实
  `serve_turn_tls`，`binding_over_dtls_uses_the_stun_auth_path` 启动真实 `serve_turn_dtls`；
  客户端真实 TLS/DTLS 握手，验证匿名 Binding 401 挑战（REALM/NONCE/PASSWORD-ALGORITHMS）与长期
  凭据签名 Binding 200 + XOR-MAPPED-ADDRESS + 可验签 MI。新增一次性 ECDSA P-256 自签夹具
  `tests/fixtures/ecdsa-test-only.{crt,key}.pem`（仅 `#[cfg(test)] mod tests` 引用，不进发布物）。
- **文档/规格**：`protocol/auth/faq/cli/rate-limit/turn`、README 与
  `.trellis/spec/backend/{protocol-errors,abuse-guard,auth,ops,index}.md` 同步；`auth.md`/`faq.md`
  修正为 coturn 需额外 `--secure-stun`（默认匿名 Binding 仍 200）；`script/ci/check-docs.sh` 的
  `--secure-stun` allowlist 理由精确到实际文件。

## 冷复核

1. 首轮：1 Blocking / 3 Should-fix / 4 Nit。
   - Blocking：`--fingerprint` + 最大 `PADDING` 时 `append_fingerprint` 静默丢指纹且估算偏大。
     已通过 `binding_success_response_reserved` 预留空间、共享估算与最大 PADDING 测试修复。
   - Should-fix：`append_fingerprint` 输入校验（长度/对齐/已有指纹）、500/TURN 边界测试、
     文档非 Binding 400 口径，均修复。
   - Nit：TLS 测试改走真实 `serve_turn_tls`、硬编码独立 CRC 线格式向量、check-docs 理由、
     fixture README 精确化，均修复。
2. 二次复核：1 Blocking / 0 Should-fix / 2 Nit。
   - Blocking：末尾检测裸扫末 8 字节误判合法尾部属性为已有 FINGERPRINT。已改为
     `parse` + `attributes(...).last()` 结构判断，并补 IPv6 尾字节形如 `80 28 00 04`
     的回归测试；畸形属性结构原样返回。
   - Nit：最大 PADDING 测试改为真实最大值 65528（认证+RFC 5780 为 65496）；`protocol.md`
     `4xx` 改为准确 `400`。
3. 修复后主会话抽查 `append_fingerprint`/测试/文档并重跑 decisive 命令全绿。

## 验收命令结果

主会话最终运行：

```text
$ cargo test --all-features --quiet
test result: ok. 381 passed; 0 failed

$ cargo test --quiet
test result: ok. 370 passed; 0 failed

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、55 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ cargo fmt --check && git diff --check
（无输出，exit 0）
```

冷复核与实现子代理运行：

```text
cargo clippy --all-targets --all-features -- -D warnings  → pass
bash script/ci/check-docs.sh --no-build                   → pass
bash script/lab/rstun-interop.sh probe                    → 通过 19 项，全绿
bash script/lab/rstun-abuse.sh --no-build                 → 全部通过
```

## 边界与遗留说明

- 默认路径字节冻结：`plain_response_bytes_are_frozen` 等断言保持通过；新 flag 默认关闭无变化。
- `500 Server Error` 在 `decide` 之下产生，固定 40B 不签名、不追加 FINGERPRINT（文档/spec 明示）。
- TURN 响应不经过 STUN finalize：`--no-software-attribute`/`--fingerprint` 仅作用于 STUN 决策路径；
  TURN 成功响应仍带 `SOFTWARE`、无 FINGERPRINT（边界测试覆盖）。独立 STUN-over-TLS/DTLS
  listener/ALPN 仍不在本任务范围。
- DTLS/TLS 测试为自签测试夹具配置（仅测试跳过证书链校验；握手签名/真实连接/应用层协议仍验证），
  `insecure_skip_verify` 不进入运行期。
- 已知既有时序测试（如 `turn::tests::inbound_connection_quota_closes_extra_peers`）在双套件并发
  压力下偶发延迟，单独/最终运行通过，与本任务改动无关。
