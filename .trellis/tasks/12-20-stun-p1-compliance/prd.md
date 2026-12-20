# P1 STUN 合规修复：300 / RFC 5780 / MI 后属性

## Goal

按缺口盘点（`.trellis/tasks/archive/2026-12/12-20-stun-standard-gap-analysis/`）修复 `rstun` STUN 侧
3 组 P1 合规缺口，并保持默认响应字节冻结与既有互操作能力：

1. `300 Try Alternate`：双模式——默认严格符合 RFC 5389 §15.6/§15.11、RFC 8489 §14.8/§10；
   另加显式 opt-in 开关允许匿名重定向（登记为已知 RFC 偏离）。
2. RFC 5780 三处：`MAPPED-ADDRESS` 必带；无第二地址/非 plan socket 的 `CHANGE-REQUEST` 回 420；
   TCP `OTHER-ADDRESS` 可达（绑定四 TCP listener）。
3. `MESSAGE-INTEGRITY` / `MESSAGE-INTEGRITY-SHA256` 之后的属性按 RFC 忽略（保留 FINGERPRINT /
   MI-SHA256 例外）。

## Requirements

- **300 Try Alternate（双模式，用户已选「双模式（默认严格）」）**
  - 默认严格模式：`--alternate-server` 仅在启用鉴权且请求带有效凭据（`USERNAME`/`USERHASH` +
    有效 MI/MI-SHA256）后回 300；响应按请求所用完整性属性签名；`ALTERNATE-SERVER` 与请求源
    IP 同址族。未配置鉴权时启动拒绝 `--alternate-server`。
  - 显式 opt-in 匿名模式：新增 `--alternate-allow-anonymous`（需 `--alternate-server`），保留
    鉴权前匿名 300/未签名的旧行为；文档明确标注与 RFC 5389 §15.6 / RFC 8489 §14.8 冲突的已知偏离。
  - 两种模式都不得发送与请求源不同址族的 `ALTERNATE-SERVER`。
  - 300 仍优先于 RFC 5780 路由属性与 420（对通过鉴权的请求；匿名模式对全部请求）。
- **RFC 5780**
  - 处于有效 RFC 5780 响应路径（`addresses.is_some()`）的成功响应必须同时包含
    `MAPPED-ADDRESS` 与 `XOR-MAPPED-ADDRESS`；普通监听路径保持默认冻结（仅 `--mapped-address` 才发）。
  - UDP 请求携带有效 `CHANGE-REQUEST` 但当前 socket 没有可用的 alternate address/port
    （未启 `--alt-listen`/联邦，或落在非 plan socket）时，回 `420` + `UNKNOWN-ATTRIBUTES` 列出
    `CHANGE-REQUEST`（0x0003）；仍遵守鉴权先于 420、认证响应签名。
  - 单实例 `--alt-listen` + `--tcp` 时绑定四地址（两 IP × 两端口），TCP 响应里的
    `OTHER-ADDRESS` 与实际监听 TCP 地址一致；联邦 TCP 仍不返回 5780 属性。
  - TCP 上 `CHANGE-REQUEST` / `RESPONSE-PORT` 继续忽略并沿原连接返回（RFC 5780 §3.2 过滤测试仅 UDP）。
- **MI 后属性忽略**
  - RFC 5389 §15.4 / RFC 8489 §9：`MESSAGE-INTEGRITY` 之后的属性被忽略（例外：MI 后的
    `MESSAGE-INTEGRITY-SHA256` 与 `FINGERPRINT`；无 MI 时 MI-SHA256 之后只保留 `FINGERPRINT`）。
  - 影响所有读取请求属性的路径：未知必需属性 420、认证属性查找、`PADDING`/`RESPONSE-PORT`/
    `CHANGE-REQUEST` 解析；`FINGERPRINT` 末位校验与完整性校验的原始字节扫描保持不变。
- **兼容与文档**
  - 默认（不配任何相关 flag）响应字节与 `plain_response_bytes_are_frozen` 保持逐字节一致。
  - 更新 `docs/book/src/{protocol,auth,nat-discovery,cli}.md`、必要时 `README.md` 与
    `.trellis/spec/backend/{protocol-errors,auth,abuse-guard}.md`，修正支持矩阵和判定顺序。
  - 不改 TURN 语义、非 STUN 能力、`.github/workflows/**`；不做 P2 项（响应 FINGERPRINT、
    SOFTWARE 开关、短期 §9.1 MI-SHA256、nonce cookie 等留待后续任务）。

## Out of Scope

- P2/P3 项：响应 `FINGERPRINT`、`SOFTWARE` 关闭、STUN over TLS/DTLS、`secure-stun` 解耦、
  `--no-stun`、RFC 8489 nonce cookie/security-feature、短期 §9.1 `MI-SHA256`、多目标
  `--alternate-server`、`ALTERNATE-DOMAIN`、`--mobility`。
- 不新增外部依赖、不改 TURN 状态机、不发布版本、不改历史发布资产。

## Acceptance Criteria

- [ ] 默认严格模式：未配置鉴权 + `--alternate-server` 启动报错；无凭据请求得 401/400；有效凭据请求得
      带匹配完整性属性签名的 300；请求源与目标不同址族时不发 300；`--alternate-allow-anonymous`
      保留旧行为并需配合 `--alternate-server`；相关单测/启动校验测试覆盖。
- [ ] RFC 5780：`--alt-listen` 响应含 `MAPPED-ADDRESS` + `XOR-MAPPED-ADDRESS`；无 plan/非 plan
      socket 的 UDP `CHANGE-REQUEST` 回 420 + `UNKNOWN-ATTRIBUTES(0x0003)`（认证请求签名）；
      `--alt-listen --tcp` 绑定并可达四 TCP 地址，`OTHER-ADDRESS` 可达；相关单测与文档更新。
- [ ] MI 后属性：`MI + 未知必需属性` 不再 420 而按忽略处理（认证时正常 200 并签名）；MI 后的
      身份/nonce/算法属性不被读取；MI-SHA256/FINGERPRINT 例外保持；相关单测覆盖。
- [ ] 默认响应字节冻结、既有测试/新增测试、`cargo fmt --check`、`cargo clippy`、
      `cargo test`（含 full/tls+dtls 若可用）、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check` 全绿；提交推送后 CI 成功并归档任务。
