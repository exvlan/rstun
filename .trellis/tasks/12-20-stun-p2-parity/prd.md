# P2 STUN 对等小项：响应 FINGERPRINT / SOFTWARE 开关 / TLS-DTLS Binding 测试

## Goal

按缺口盘点（`.trellis/tasks/archive/2026-12/12-20-stun-standard-gap-analysis/`）与用户确认的 P2 路线，
补齐 coturn STUN 侧对等的低风险项，同时保持默认响应字节冻结、不破坏现有互操作与主路径：

1. opt-in 在 STUN 响应中输出 `FINGERPRINT`；
2. opt-in 关闭 STUN 响应中的 `SOFTWARE` 属性；
3. 为 TURN TLS/DTLS 监听上的 STUN Binding 回退路径补真实测试与文档边界；
4. 修正 `auth.md` / `faq.md` 中「开 realm 后无凭据 ICE 401 与 coturn 一致」的文档精度
   （coturn 需 `--secure-stun`）。

## Requirements

- **响应 FINGERPRINT（opt-in）**
  - 新增 CLI `--fingerprint`（bool，默认 false；coturn 同名语义），并加入 `RSTUN_FINGERPRINT`
    env 映射；默认关闭时响应字节完全不变（`plain_response_bytes_are_frozen` 等冻结断言保持）。
  - 开启后，STUN Binding 响应（成功与常规错误路径：200/300/400/401/420/438 及反射 400）
    追加 `FINGERPRINT (0x8028)` 为**最后一个属性**（含 `PADDING` 之后；认证响应中位于 MI 之后，
    符合 RFC 8489 §9 例外）；CRC 按 RFC 5389 §8/§15.5：头部 Length 已计入 FINGERPRINT，
    覆盖该属性之前全部字节，`CRC32(...) XOR 0x5354554e`。`500 Server Error` 保持固定 40B 不变且
    不追加（文档明示）。
  - 不改变 `--check-fingerprint` / `--fingerprint-action` 的请求校验语义；两者可独立组合，
    文档说明关系。
  - 反射防护估算必须与实发一致（含开启 `--fingerprint` 时的 +8 字节），文档/测试覆盖边界行为。
- **SOFTWARE 关闭（opt-in）**
  - 新增 `--no-software-attribute`（bool，默认 false；coturn 4.6.1 同名），加入
    `RSTUN_NO_SOFTWARE_ATTRIBUTE` env 映射。
  - 开启后 STUN Binding 成功响应不输出 `SOFTWARE`（含反射防护小探针路径）；默认关闭时字节不变。
    本任务只覆盖 STUN 响应（TURN 仍带 `SOFTWARE`，文档明示边界；不改变 TURN 语义）。
- **TURN TLS/DTLS 上的 Binding 回退测试**
  - 在 `tls`/`dtls` feature 下的测试中，通过真实 TLS 与 DTLS 连接向 `--turn` 的 TLS/DTLS 监听
    发送 Binding 请求，验证落到 `decide_guarded`：未认证请求得到 401 挑战；带长期凭据签名的
    Binding 请求得到 200 + `XOR-MAPPED-ADDRESS` + 完整性签名（可验证 MAC）。测试不引入新运行期
    依赖；如需要测试证书，在 `tests/fixtures/` 增加一次性 ECDSA P-256 自签夹具并更新说明。
  - 文档更新 `docs/book/src/turn.md`（及 `protocol.md`/`auth.md` 相关边界）说明：TLS/DTLS 仅随
    `--turn` + full 构建 + 长期凭据存在，其上非 TURN 的 Binding 请求按 STUN Binding 路径处理且
    受鉴权约束；不提供独立 STUN-over-TLS/DTLS listener/ALPN（仍为 P2/P3 定位项）。
- **文档与规格**
  - 更新 `docs/book/src/{protocol,auth,cli,rate-limit,turn,faq}.md`、必要时 `README.md`：
    新 flag/行为/顺序/放大面/默认冻结边界；修正 coturn 对照措辞为「coturn 需额外 `--secure-stun`，
    默认匿名 Binding 仍 200」。
  - 更新 `.trellis/spec/backend/{protocol-errors,abuse-guard,ops}.md` 等受影响契约与测试要求。
  - 不做：RFC 8489 nonce cookie、短期 §9.1 `MI-SHA256`、独立 STUN TLS/DTLS listener/ALPN、
    `secure-stun` 解耦、多目标 `--alternate-server`、`--mobility`、TURN 行为变更。

## Out of Scope

- 不修改 TURN 状态机语义、不新增运行期依赖、不改 workflow/发布历史/`CHANGELOG.md` 历史条目。
- 不改 `docs/book/src/protocol.md` 已由 P1 修正的 300/RFC 5780/MI 后属性语义。

## Acceptance Criteria

- [x] `--fingerprint` 默认关闭字节不变；开启后 Binding 成功与错误（至少 200、401、420、300）响应
      最后一个属性为有效 `FINGERPRINT`（`protocol::check_fingerprint` 返回 Valid、外部 CRC 独立重算
      一致），与 `PADDING`/MI/`--check-fingerprint` 组合有测试；`500` 与 TURN 边界文档化。
- [x] `--no-software-attribute` 默认关闭字节不变；开启后 STUN Binding 成功响应无 `SOFTWARE`；
      env 映射与组合测试覆盖。
- [x] TLS 与 DTLS feature 测试真实连接 `--turn` TLS/DTLS 监听并验证 Binding 401/签名 200 路径；
      测试在 `cargo test --all-features` 通过且无固定短 sleep/端口竞态。
- [x] `auth.md`/`faq.md` coturn 口径已修正；`protocol.md`/`cli.md`/`rate-limit.md`/`turn.md` 与 spec
      同步；`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
      `cargo test`、`cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check` 全绿；冷复核通过后提交推送并归档。
