# RFC 8489 STUN 鉴权合规补齐

## Goal

按标准缺口盘点（`.trellis/tasks/archive/2026-12/12-20-stun-standard-gap-analysis/`）与用户确认的路线，
补齐 RFC 8489 鉴权路径剩余缺口，使 rstun 在长期/短期凭据路径上符合 RFC 8489 §9.1/§9.2/§18 的
MUST 语义，同时保持无凭据默认路径字节冻结与既有客户端兼容：

1. 短期凭据支持 `MESSAGE-INTEGRITY-SHA256`，响应只回与请求匹配的单一完整性属性；
2. 长期凭据响应完整性属性按 §9.2.4 选择（只回一个属性），请求完整性按 §9.2.4 优先级校验；
3. `NONCE` 加 RFC 8489 nonce cookie（`obMatJos2` + 24 位安全特性），设置 Password algorithms /
   Username anonymity 位，并且 nonce 绑定源 `IP:port`（§9.2/§9.2.4/§18.1 + 已核实勘误 6290）；
4. `PASSWORD-ALGORITHMS` / `PASSWORD-ALGORITHM` 按 nonce cookie 做 bid-down 校验（§9.2.1/§9.2.4），
   失败回 400；
5. 对齐长期鉴权检查顺序（缺属性 400 → 身份/完整性 401 → 过期 nonce 438）；
6. 文档术语从 SASLprep 改为 RFC 8265 OpaqueString/PRECIS 口径，并如实说明未实现规范化。

## Requirements

- **短期凭据（RFC 8489 §9.1）**
  - 请求带 `MESSAGE-INTEGRITY-SHA256` 时用 password 字节作 HMAC-SHA256 key 校验；只有
    `MESSAGE-INTEGRITY` 时维持 HMAC-SHA1；两者同时存在时按 §9.1.3 只看 `MI-SHA256`。
  - 响应只带一个完整性属性：请求含 `MI-SHA256` → 响应 `MI-SHA256`（HMAC-SHA256）；否则响应
    `MESSAGE-INTEGRITY`（HMAC-SHA1）。不得同时输出两个完整性属性；响应不带 `USERNAME`。
  - 缺 `USERNAME` 或两种完整性属性都缺 → 400；未知用户/MAC 不符 → 401（无 realm/nonce）。
  - `--auth-file` 多用户与 `--auth-user/--auth-pass` 行为一致。

- **长期凭据完整性属性选择（RFC 8489 §9.2.4）**
  - 校验请求时若存在 `MESSAGE-INTEGRITY-SHA256` 则按 SHA-256 校验，否则按 `MESSAGE-INTEGRITY`
    校验（不再要求同时验证两个；同时存在时只验 `MI-SHA256`）。
  - 响应只输出一个完整性属性：请求按 legacy MD5 处理（既无 `PASSWORD-ALGORITHMS` 也无
    `PASSWORD-ALGORITHM`）时输出 `MESSAGE-INTEGRITY`；否则输出 `MESSAGE-INTEGRITY-SHA256`；
    MAC 使用本次认证选定的 key 与实际输出属性对应 HMAC 算法计算。
  - 严格模式下 300、认证后的 200/400/420、TURN 认证响应同样遵守单一完整性属性规则。
  - 无凭据配置时字节仍完全不变；有凭据时反射估算/响应预留与实际签名长度一致。

- **nonce cookie / 安全特性位 / 源端口绑定**
  - 长期 401/438 的 `NONCE` 值必须以 13 字符 nonce cookie 开头：
    `obMatJos2` + 4 字符 base64(24 位安全特性)。
  - 安全特性位按已核实勘误 6290（bit0 为最低位、bit23 为最高位）：Password algorithms = bit0，
    Username anonymity = bit1；本服务广告 `PASSWORD-ALGORITHMS` 且支持 `USERHASH`，两位均置 1
    （24 位值 `0x000003`，cookie `obMatJos2AAAD`）。
  - nonce 绑定源 `IP:port`（不是仅 IP）：不同源端口不得复用同一 nonce（至少签发值不同），
    校验时端口不符按无效 nonce（401）处理；仍保持无状态、可跨共享 `--auth-secret` 实例互认。
  - `NONCE` 必须绑定当前安全特性集与实际广告的算法列表；篡改 cookie/特性/列表/端口/过期时间
    均按无效 nonce（401）处理（不得静默降级或进入 bid-down 绕过）。
  - 认证开启后的 401/438 字节数、`auth.md` 放大面表、反射估算与现有互操作探针按新 nonce 长度同步；
    `REFLECT_ALLOWANCE` 不因本任务改动。

- **PASSWORD-ALGORITHMS bid-down 校验（RFC 8489 §9.2.1/§9.2.4）**
  - 当已签发 nonce 的 cookie 含 Password algorithms 位时：
    - 请求既无 `PASSWORD-ALGORITHMS` 也无 `PASSWORD-ALGORITHM`：按 legacy MD5 处理（同时满足
      兼容旧客户端；响应按上条走 `MESSAGE-INTEGRITY`）；
    - 否则必须同时存在 `PASSWORD-ALGORITHM` 与 `PASSWORD-ALGORITHMS`、请求
      `PASSWORD-ALGORITHMS` 内容与服务器签发该 nonce 时所广告值一致、且 `PASSWORD-ALGORITHM`
      匹配其中一项；任一不满足 → **400 Bad Request**（不是 401/降级）。
  - `--auth-require-sha256` 只广告 SHA256；legacy MD5 客户端仍按策略拒绝（401）；显式 SHA256
    协商正常通过。
  - `PASSWORD-ALGORITHM` 解析失败/未知算法/参数长度不符按 bid-down 失败处理（400）。

- **检查顺序（RFC 8489 §9.2.4）**
  - 缺失必备属性（`USERNAME` 或 `USERHASH`、`REALM`、`NONCE`）→ 400；
  - nonce 结构/签名无效（含 cookie 特性/算法列表不匹配）→ 401 挑战；
  - bid-down 校验失败 → 400；
  - 身份属性无效（realm 不符、未知用户、`USERHASH` 长度≠32、`--auth-require-sha256` 拒绝）→ 401；
  - 完整性 MAC 不符 → 401；
  - nonce 是本服务签发但已过期 → 438（带新 nonce）；过期但 MAC 不符按 RFC 先回 401。
  - 401/438 继续受限速/反射防护前置准入；`401`/`438` 必带 `REALM`/`NONCE`/`PASSWORD-ALGORITHMS`
    （短期 401 无这些属性）。

- **文档与术语**
  - `docs/book/src/auth.md`、`protocol.md`（支持矩阵与「未实现」清单）、`cli.md`（如 help 变化）、
    `rate-limit.md`（401/438 字节与放大比）、`README.md`、`docs/interop-matrix.md`、相关
    `.trellis/spec/backend/*.md` 同步。
  - SASLprep 表述改为 RFC 8265 OpaqueString/PRECIS，并明确本实现当前按 UTF-8 字节原样使用、
    未做规范化（非 ASCII 凭据需客户端先规范化）。
  - 登记升级兼容性：旧版签发的 nonce 升级后失效，客户端会收到 401 并自动重试；legacy 长期客户端
    （忽略 `PASSWORD-ALGORITHMS`、只发 MI）继续可用，响应为 MI。
  - 不做：完整 PRECIS Unicode 规范化实现、nonce 黑名单/一次性 nonce、OAuth、TURN 新特性、
    独立 STUN-over-TLS/DTLS listener、`secure-stun` 解耦、多目标 `--alternate-server`。

## Out of Scope

- 不改无凭据默认路径字节、不改 TURN 方法语义、不新增运行期依赖、不改 workflow/CHANGELOG 历史。
- 不改 P1/P2 已修正的 300/RFC 5780/MI 后属性/FINGERPRINT/SOFTWARE 语义（仅让认证响应签名规则
  与单一完整性属性规则一致）。

## Acceptance Criteria

- [ ] 短期 MI-SHA256：仅 MI → 200 且响应 MI；仅 MI-SHA256 → 200 且响应 MI-SHA256；两者同带 →
      只按 MI-SHA256 校验且响应只有 MI-SHA256；缺 USERNAME/完整性 → 400；错 MAC → 401。
- [ ] 长期响应选择：legacy（无 PASSWORD-ALGORITHM(S)）→ 响应 MI；显式协商（含 MD5/SHA256）→
      响应 MI-SHA256；任何响应最多一个完整性属性；严格 300/200/420/错误与 TURN 认证响应一致，
      签名可用独立实现验签；反射估算与实发一致。
- [ ] nonce：401/438 的 NONCE 以 `obMatJos2AAAD` 开头且总长符合文档（35 字符）；同 IP 不同源
      端口得到不同 nonce 且交叉使用被拒（401）；跨实例共享 secret 仍互认；cookie/特性/列表/过期
      篡改均 401；旧格式 22 字符 nonce 被拒（401）。
- [ ] bid-down：cookie bit0=1 时缺任一 `PASSWORD-ALGORITHM(S)`、列表不匹配、算法不在列表/未知 →
      400；两者都不带时 legacy MD5+MI 仍 200；`--auth-require-sha256` 行为保持并测试。
- [ ] 顺序：缺失属性 400、无效身份/MAC 401、有效 MAC 但过期 nonce 438、过期且 MAC 错 401，
      均有单测/服务测试。
- [ ] 文档/规格/README/互操作矩阵与探针同步（含独立 Python 实现的 MI-SHA256、bid-down、nonce
      cookie/IP:port 检查，探针原文与断言计数更新）；`auth.md`/`faq.md` 等无 SASLprep 过时口径。
- [ ] 门禁全绿：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
      `cargo test`、`cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check`、`bash script/lab/rstun-interop.sh` 相关项（probe/auth/fingerprint 等）
      与 `bash script/lab/rstun-abuse.sh --no-build`；冷复核通过后提交推送并归档。
