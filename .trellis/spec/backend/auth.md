# 鉴权契约（RFC 5389 短期/长期 + RFC 8489 §9.1/§9.2/§18.1）

> 来源：2026-11-19 `rstun-auth`；2026-12-20 `rfc8489-auth-compliance` 补齐短期
> `MESSAGE-INTEGRITY-SHA256`、响应单一完整性属性、nonce cookie/安全特性位/源 `IP:port` 绑定、
> `PASSWORD-ALGORITHMS` bid-down 与检查顺序。冷复核曾发现 `USERHASH` 被写成 16 字节
> （RFC 8489 §14.4 要求 **32**），已修并加测。任何改动鉴权路径的提交都必须满足本文。

## 1. Scope / Trigger

- 修改 `src/auth.rs`、`decide`/TURN 的鉴权段、401/438 构造、响应签名；
- 修改 `ServerContext::binding_requires_auth()` / `--allow-anonymous-stun`（Binding 匿名解耦）；
- 新增凭据配置、nonce 参数、算法协商、nonce cookie/安全特性位；
- 任何会改变「无凭据配置时的字节」的改动。

## 2. Signatures

| 项 | 契约 |
| --- | --- |
| 短期 key | `password` 的 UTF-8 字节（原样使用；RFC 8265 OpaqueString 由客户端/部署方保证，本实现不做规范化）|
| 长期 MD5 key | `MD5(username:realm:password)` |
| 长期 SHA256 key | `SHA256(username:realm:password)` |
| `USERHASH` | **32 字节** = `SHA256(username:realm)`（§14.4；16 字节必须被拒）；legacy MD5 分支可认证，显式 MD5 KDF + USERHASH 仍 401（§9.2.4）|
| 属性长度/UTF-8 边界 | `username_max_bytes=509`（`len < 509 && UTF-8`），`text_max_chars=128`（`chars < 128 && UTF-8`）用于 `USERNAME`/`REALM`/`NONCE`；运行期越界/非 UTF-8 → 401 保留既有顺序；启动配置 `--realm` 非空且 <128 字符、`--auth-user`/`--auth-file` 用户名 <509 UTF-8 字节否则失败；服务端 `SOFTWARE`/reason 固定值测试锁定 <128 字符 |
| MI-SHA256 长度 | 本服务不声明允许截断，只接受完整 **32 字节**（16/24/28 字节一律 401）|
| 请求完整性校验 | 有 `MESSAGE-INTEGRITY-SHA256` 就按 HMAC-SHA256 校验（同时带 MI 也只验 MI-SHA256）；否则按 `MESSAGE-INTEGRITY`（HMAC-SHA1）。短期与长期一致 |
| 响应完整性属性 | **恰好一个**：短期 = 请求含 `MI-SHA256` ? `MI-SHA256` : `MI`；长期 legacy（请求无 `PASSWORD-ALGORITHMS` 且无 `PASSWORD-ALGORITHM`）→ `MI`；长期显式协商 → `MI-SHA256`。MAC 使用本次认证选定的 key（显式 MD5 KDF 时响应是 MD5 key 上的 HMAC-SHA256）。响应不带 `USERNAME` |
| 请求/响应开销 | `Auth::response_integrity_overhead(&Message)` 按响应选择规则返回 **估算上界** 0/24/36，供 `reflect_guard` 使用；`decide` 成功路径按已认证 `Identity.integrity` 精确预留与封签。畸形/被篡改 `PASSWORD-*` 请求实际走 bid-down 400（不签名），此时估算可高于实发但不会低估 |
| nonce cookie | 13 字符 = `obMatJos2` + 4 字符标准 base64(24 位安全特性)。按已核实勘误 6290（bit0 最低位、bit23 最高位）：Password algorithms = bit0、Username anonymity = bit1 → 本服务恒为 `0x000003` → `obMatJos2AAAD` |
| nonce 值 | 35 字符：`cookie(13) + base64url(expiry(5B) \| tag(11B))`。tag = `HMAC-SHA256(secret, "rstun-nonce-v2" \| features_be3 \| expiry_be5 \| family(1) \| client_ip_octets \| client_port_be2 \| password_algorithms_value())[..11]`；**绑定源 `IP:port`、安全特性、当前广告算法列表**；默认 1h，严格 `now >= expiry` 即过期；旧 22 字符格式/篡改 cookie/特性/列表/端口/过期时间均 Invalid → 401 |
| `--allow-anonymous-stun` | 仅 `--turn`（必为长期凭据）下可用；启动期拒绝 `--no-stun`、`--alternate-server`、`--alternate-allow-anonymous`。`binding_requires_auth() = auth.is_some() && !allow_anonymous_stun`：开启后所有传输上的 Binding 直接匿名（不 `auth.verify`、不增 auth 计数、即使带伪造/错误凭据属性也不 401/438），响应按未签名 200 模板；TURN 方法仍用 `context.auth`。默认关闭时既有 401/438/签名 200 与字节冻结不变 |
| 401 | `ERROR-CODE 401` + `REALM` + `NONCE` + `PASSWORD-ALGORITHMS`（长期）；短期只有 `ERROR-CODE`；失败响应不签名 |
| 438 | `ERROR-CODE 438` + `REALM` + `NONCE` + `PASSWORD-ALGORITHMS`（§9.2.4）|
| 签名范围 | `MESSAGE-INTEGRITY`：Length 已含 MI，HMAC 覆盖到 MI 之前；`MI-SHA256` 同理；响应同样签名 |
| 插入位置 | 响应中单一 `MI`/`MI-SHA256` 在 `PADDING` **之前**，`PADDING` 仍为最后一个属性 |

## 3. Contracts（判定顺序与拒绝码）

```
准入（限速/反射） → FINGERPRINT → （匿名 opt-in 300）→ 鉴权 → （严格 300）→ 420 → PADDING+RESPONSE-PORT(400) → 应答
```

长期内部顺序（RFC 8489 §9.2.4）：

```
缺失必备属性(400) → nonce 结构/签名/绑定(Invalid→401；Expired 暂存)
→ bid-down(失败 400) → realm(401) → 身份/USERHASH/策略(401)
→ 请求完整性单项校验(401) → Expired(438) → 成功
```

| 请求状态 | 响应 |
| --- | --- |
| 未配凭据 | 不做任何鉴权判定；带伪造 MI 的请求与裸请求**逐字节相同** |
| 配了凭据且 `--allow-anonymous-stun` | Binding 视为匿名（不查凭据、不计数），未签名 200 + `XOR-MAPPED-ADDRESS` + `SOFTWARE`（仍受其他响应开关/RFC 5780 影响）；TURN 方法仍按本表强制长期凭据 |
| 配了凭据但未开 `--allow-anonymous-stun` | 既有行为（默认等价 coturn 常开 `--secure-stun`）：未认证 Binding 401，认证请求签名 200 |
| 长期：无 MI/MI-SHA256 | 401（挑战）|
| 长期：有 MI 但缺 `USERNAME`/`USERHASH`（至少一个）、`REALM`、`NONCE` | **400** |
| 长期：nonce 结构/签名无效（含 cookie/特性/广告列表/端口不匹配、篡改、旧 22 字符格式） | 401 |
| 长期 bid-down 失败（`PASSWORD-ALGORITHM(S)` 缺一、列表与当前广告值不一致、算法未知/畸形/不在列表） | **400**（不降级、不 401）|
| 长期：realm 不符 / 未知用户 / `USERHASH` 长度≠32 / `--auth-require-sha256` 拒绝 MD5 | 401 |
| 长期：完整性 MAC 不匹配 | 401 |
| 长期：nonce 过期且 MAC 正确 | **438** + 新 `NONCE`（+ REALM + PASSWORD-ALGORITHMS）|
| 长期：nonce 过期但 MAC 不符 | **401**（MAC 先于 438）|
| 长期：既无 `PASSWORD-ALGORITHMS` 也无 `PASSWORD-ALGORITHM` | legacy MD5 分支：key=MD5，响应 `MESSAGE-INTEGRITY`（兼容旧客户端）|
| 短期：缺 `USERNAME` 或两种完整性属性都缺 | 400（RFC 8489 §9.1.3）|
| 短期：未知用户 / MAC 不符 | 401（无 realm/nonce/PASSWORD-ALGORITHMS）|
| 认证通过后的 200 / 420 / PADDING+RESPONSE-PORT 400 / **严格 300** | **均需签名**，且只带一个完整性属性；500 不签名（拿不到 identity，已在 README 登记）|
| 严格 `--alternate-server` + 有效凭据（同址族） | **签名 300**（单一属性：legacy → MI，显式协商 → MI-SHA256；无凭据先走 401/400/438）|
| 匿名 opt-in `--alternate-allow-anonymous` | pre-auth **未签名 300**（已知 RFC 偏离；需 `--alternate-server`）|
| `--auth-require-sha256` + legacy MD5 请求 | 401（广告列表只有 SHA256）；显式 SHA256 协商正常通过；显式 MD5 因列表不匹配/不在列表 400 |
| MI 后属性（§15.4/§9）| 不参与鉴权查找；伪造 `USERNAME`/`REALM`/`NONCE`/`PASSWORD-ALGORITHM`/`PASSWORD-ALGORITHMS` 无效；MI-SHA256/FINGERPRINT 例外保留；`verify_integrity` 原始扫描不变 |
| 升级兼容 | 旧版 22 字符 nonce 失效（401 新挑战）；legacy 长期客户端（忽略 `PASSWORD-ALGORITHMS`、只发 MI）仍 200 且响应为 `MI` |

## 4. Validation & Error Matrix

| 条件 | 行为 |
| --- | --- |
| 算法声明与签名不一致（如声明 SHA256 用 MD5 签） | 401（不可降级）|
| 显式协商 MD5 KDF + 请求 MI | 校验用 MD5 key 做 HMAC-SHA1；响应 `MI-SHA256` 用同一 MD5 key 做 HMAC-SHA256 |
| 请求同时带 MI 与 MI-SHA256 | 只验 MI-SHA256；响应只回一个属性（短与长期按各自规则）|
| 16 字节 USERHASH | 401（`find_user` 拒绝）|
| 显式 MD5 + USERHASH | 401 |
| `USERHASH` + legacy MD5 分支（无 `PASSWORD-*`） | **200**，响应 `MESSAGE-INTEGRITY`（key=MD5）|
| `USERNAME` ≥509 UTF-8 字节或非 UTF-8 / `REALM`·`NONCE` ≥128 字符或非 UTF-8 | 401（值错误，按既有顺序）|
| 配置 `--realm` ≥128 字符 / CLI 或 `--auth-file` 用户名 ≥509 UTF-8 字节 | 启动失败并明确报错，不截断 |
| `MESSAGE-INTEGRITY-SHA256` 值长度 16/24/28 字节 | 401（只接受完整 32 字节）|
| `--rfc3489-compat` 与任何鉴权配置组合 | 启动失败（先于绑定；经典路径不存在绕过鉴权）|
| nonce 换 secret / 篡改 / 错 IP / 错源端口 / 篡改 cookie·安全特性·列表 / 旧 22 字符 | 401 |
| nonce 配置变化（如 `--auth-require-sha256` 改变广告列表）而 secret 未换 | 旧 nonce 变 Invalid → 401 新挑战（不是卡在 400）|
| 401/438 | **必须计入限速桶**；未开限速时启动打印告警；不签名 |
| 401 体积 | **108B**（realm `example.org`，35 字符 nonce），对 20B 请求 **5.40×** / 对 28B **3.86×**；README 要求「开鉴权须配限速」|
| 反射估算 | 挑战按 108B；签名成功/300 按 `response_integrity_overhead` 24/36（非 60）取保守上界；合法认证路径估算=实发，畸形 bid-down 400 未签名时可能高估 |
| `--alternate-server` 严格模式未配鉴权 | 启动失败（先于端口绑定；提示长期或短期凭据或 `--alternate-allow-anonymous`）|
| `--allow-anonymous-stun` 无 `--turn` / 与 `--no-stun` / 与 `--alternate-server` 或 `--alternate-allow-anonymous` | 启动失败（先于绑定），错误明确说明依赖/互斥 |
| 反射防护 + `--allow-anonymous-stun` | `reflect_guard` 按 `binding_requires_auth()` 估算：匿名模式不再按 108B 的 401 挑战高估，改用实际匿名成功响应大小；准入/限速/在途/FINGERPRINT 顺序不变 |
| `--auth-file` | 每行 `user:password`；只去行尾 `\r`，**保留口令首尾空格**；`#` 注释 |
| OpaqueString/PRECIS | 文档口径为 RFC 8265；实现按 UTF-8 字节原样使用，**不做规范化**（非 ASCII 凭据客户端先规范化）|

## 5. Good / Base / Bad

- **Good**：`USERHASH` 用完整 32 字节摘要；缺属性 400、nonce 无效/bid-down 失败按上述 401/400；
  MAC 校验后过期才 438；响应只带一个完整性属性且覆盖 200/420/400/严格 300；nonce cookie 含
  安全特性并按 `IP:port`/列表算 tag。
- **Base**：只测「自己客户端 + 自己服务端」的 USERHASH/响应（共享错误约定会自证）。
- **Bad**：`USERHASH` 取 `digest[..16]` —— 对 RFC 合规客户端全部 401；
  同时验证 MI 与 MI-SHA256 并同时输出两个属性；响应总是 MI（显式 SHA256 客户端验签失败）；
  nonce 只绑 IP 或仍用 22 字符（bid-down/端口复用漏洞 + 旧格式）。

## 5b. TURN REST 临时凭据（`--rest-secret`）

| 项 | 契约 |
| --- | --- |
| 用户名 | `<expiry-unix>:<label>`，按**第一个** `:` 切分；label 可含 `:`；前缀非纯数字 → 不是 REST 名，走用户表 |
| 口令 | `base64(HMAC-SHA1(secret, username))`，**标准 base64**（`+/` 且带 `=`），不是 nonce 的 base64url |
| key 推导 | 与长期凭据完全相同：`MD5(username:realm:password)` / `SHA256(...)` |
| 过期 | 严格 `now >= expiry` → **401**（不是 438：nonce 仍有效，换的是凭据）|
| 优先级 | REST 名**不查用户表**（缓存/同名用户的表口令都不接受）；非 REST 名完全保持原顺序（未知用户 → 401 先于 nonce 检查）|
| 前置 | `--rest-secret` 需要 `--realm` + `--auth-secret`；可以没有静态用户；空 secret 启动失败 |
| nonce 绑定 | 与其他长期请求相同：源 `IP:port`、cookie/特性/广告列表 |
| 测试向量 | `rest_password(b"turn-test-secret", "1700000000:alice") == "AHuE7M4O2lyk3ebHJ95FoVRfR5A="` |

## 6. Tests Required（断言点）

1. HMAC-SHA1（RFC 2202）、HMAC-SHA256（RFC 4231）、MD5（RFC 1321）、RFC 5769 §2.4 长凭据向量、
   RFC 8489 Appendix B.1 修正向量（errata 6268/6290：key/USERHASH/HMAC-SHA256/PASSWORD-ALGORITHM）。
2. USERHASH **32B → 200 / 16B → 401**（e2e，必须用独立实现算，不要用服务端自己的 helper）。
3. 缺 `NONCE`/`REALM`/`USERNAME(无 USERHASH)` → 400；realm 值错 → 401；nonce 无效 → 401。
4. 短期：MI-only / MI-SHA256-only / 双属性（只验 SHA256、响应单属性）/ 缺属性 400 / 错 MAC 401；
   多用户 `--auth-file` 行为一致。
5. 长期响应矩阵：legacy/显式 × MD5/SHA256 KDF × MI/MI-SHA256 请求，响应始终单一属性
   （legacy → MI，显式 → MI-SHA256 且 key 正确）；双属性请求只验 MI-SHA256。
6. bid-down：缺任一 `PASSWORD-*`、列表不匹配、算法未知/畸形/不在列表 → 400；两者都不带
   legacy MD5+MI 仍 200；`--auth-require-sha256` legacy 401、显式 SHA256 200；
   MI 后伪造 `PASSWORD-*` 忽略。
7. 顺序：缺属性 400、nonce 无效 401、bid-down 400（即使 realm 错/过期）、身份/MAC 401、
   过期+错 MAC 401、过期+正确 MAC 438。
8. nonce：35 字符/`obMatJos2AAAD`/特性 0x000003/位序；同 IP 不同端口不同且交叉 401；跨实例
   共享 secret 互认；篡改 cookie/特性/列表/过期/tag/端口均 401；旧 22 字符 401；`--auth-require-sha256`
   改变列表后旧 nonce 401；`challenge_len()` 随 108 同步。
9. 438 含 `PASSWORD-ALGORITHMS`；新 `NONCE` 与旧值不同（不同过期时间）。
10. 认证后 200/420/400/严格 300/TURN 响应只带一个完整性属性且可验签；`--fingerprint` 组合仍可验签
    （顺序 `MI(-SHA256) [PADDING] FINGERPRINT`）。
11. `--auth-require-sha256`：legacy MD5 → 401、显式 SHA256 → 200。
12. `PADDING` + 鉴权：MI 在 PADDING 之前、PADDING 仍最后；响应预留单属性 24/36。
13. 边界与兼容：`USERNAME` 508/509 字节与非 UTF-8、`REALM`/`NONCE` 127/128 字符与非 UTF-8；
    启动 `--realm`/`--auth-user`/`--auth-file` 边界（508/509、127/128）；`USERHASH`+legacy MD5
    200/MI；显式 MD5 401；MI-SHA256 16/24/28 字节 401；服务端 `SOFTWARE`/reason <128 字符；
    `--rfc3489-compat` 与鉴权组合启动失败。
14. 不配凭据：17 请求 × 4 配置与旧二进制逐字节一致（68 组）。
15. REST：有效 200 / 过期 401 / 错 secret 401 / 无冒号名走用户表 / 同名用户 REST 优先；
    `base64_encode` 与 RFC 4648 向量一致。
16. MI 后属性：伪造 `USERNAME`/`REALM`/`NONCE`/`PASSWORD-ALGORITHM`/`PASSWORD-ALGORITHMS` 在 MI
    之后无效；缺有效前缀返回 400 而非 401 重试循环；合法前缀 + MI 后垃圾仍 200 并签名。
17. Binding over TLS/DTLS：TURN 安全监听（`--turn-tls-listen`/`--turn-dtls-listen`，仍随 `--turn`
    + full 构建 + 长期凭据）以及独立 STUN 安全监听（`--stun-tls-listen`/`--stun-dtls-listen`，
    不需要 `--turn`/凭据）上的非 TURN 帧/STUN Binding 都走 `decide_guarded` 的 Binding 鉴权路径。
    真实 TLS（`tokio-rustls`）与 DTLS（`webrtc-dtls`，一次性 ECDSA P-256 夹具）连接测试覆盖：
    匿名 → 401（REALM/NONCE/PASSWORD-ALGORITHMS，或匿名 200 当不配凭据），长期凭据签名 →
    200 + `XOR-MAPPED-ADDRESS` + 可验签 MI；TLS ALPN `stun.nat-discovery`（STUN 监听）/
    `stun.turn`（TURN 监听）只标识监听角色、不改变鉴权语义；DTLS 不协商 ALPN 也不影响其鉴权。
    测试名：`binding_over_tls_uses_the_stun_auth_path`、`binding_over_dtls_uses_the_stun_auth_path`、
    `stun_over_tls_uses_the_shared_decision_path`、`stun_over_dtls_uses_the_stun_auth_path`。
18. `stun-types` 互操作：legacy SHA1 + 显式 SHA256 协商各一条，响应可被第三方 `validate_integrity` 验签。
19. `--allow-anonymous-stun`：真实 UDP + TURN 下匿名/带伪造凭据属性 Binding 均未签名 200、auth 计数不增长，TURN Allocate 仍 401→合法长期凭据成功；full 下真实 TURN TLS 与 TURN DTLS 同一共享路径验证；反射估算按匿名成功响应；启动校验拒绝无 `--turn`/`--no-stun`/alternate 组合；默认关闭时既有 401/438/签名测试不变。

## 7. Wrong vs Correct

#### Wrong
```rust
const USERHASH_LEN: usize = 16;            // RFC 8489 §14.4 要求 32
let hash = sha256(user_realm)[..16];
```
```rust
// 有 MI 但缺 REALM → 401（会让客户端无限重试）
if realm.is_none() { return Rejection::Unauthorized; }
```
```rust
// 把所有出现的完整性属性都验、所有 key 都封进响应 → 响应同时带 MI + MI-SHA256
for (algorithm, key) in &identity.keys {
    verify_integrity(frame, key, algorithm)?;
    seal_attribute(frame, algorithm, key);
}
```
```rust
// nonce 只绑 IP、仍用 22 字符裸 payload
tag = hmac(secret, expiry || client_ip)[..11];
nonce = base64url(expiry || tag);
```

#### Correct
```rust
const USERHASH_LEN: usize = 32;
let hash: [u8; 32] = sha256(user_realm).into();
```
```rust
// 缺失 → 400；值错 → 401
if realm.is_none() { return Rejection::BadRequest; }
if realm != configured { return Rejection::Unauthorized; }
```
```rust
// 请求按 MI-SHA256 > MI 单项校验；响应按规则只 seal 一个属性
let verify = if has_mi_sha256 { Sha256 } else { Md5 };
verify_integrity(frame, &key, verify)?;
let integrity = if legacy { Md5 } else { Sha256 };
seal_response(frame, &key, integrity);
```
```rust
// nonce = cookie(13) + base64url(expiry5 || tag11)，
// tag 覆盖 features + expiry + family + IP + port + 广告算法列表
```
