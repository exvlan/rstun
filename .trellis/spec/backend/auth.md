# 鉴权契约（RFC 5389 短期/长期 + RFC 8489 SHA256/USERHASH）

> 来源：2026-11-19 `rstun-auth`。冷复核曾发现 `USERHASH` 被写成 16 字节（RFC 8489 §14.4 要求 **32**），
> 已修并加测。任何改动鉴权路径的提交都必须满足本文。

## 1. Scope / Trigger

- 修改 `src/auth.rs`、`decide` 的鉴权段、401/438 构造、响应签名；
- 新增凭据配置、nonce 参数、算法协商；
- 任何会改变「无凭据配置时的字节」的改动。

## 2. Signatures

| 项 | 契约 |
| --- | --- |
| 短期 key | `password`（原样，不做 SASLprep） |
| 长期 MD5 key | `MD5(username:realm:password)` |
| 长期 SHA256 key | `SHA256(username:realm:password)` |
| `USERHASH` | **32 字节** = `SHA256(username:realm)`（§14.4；16 字节必须被拒）|
| nonce | `base64url(expiry(5B) \| HMAC-SHA256(secret, expiry\|client_ip)[..11])`，默认 1h，严格 `now >= expiry` 即过期 |
| 401 | `ERROR-CODE 401` + `REALM` + `NONCE` + `PASSWORD-ALGORITHMS` |
| 438 | `ERROR-CODE 438` + `REALM` + `NONCE` + **`PASSWORD-ALGORITHMS`**（§9.2.4）|
| 签名范围 | `MESSAGE-INTEGRITY`：Length 已含 MI，HMAC 覆盖到 MI 之前；响应同样签名 |
| 插入位置 | 响应中 `MI`（及 `MI-SHA256`）在 `PADDING` **之前**，`PADDING` 仍为最后一个属性 |

## 3. Contracts（判定顺序与拒绝码）

```
准入（限速/反射） → FINGERPRINT → （匿名 opt-in 300）→ 鉴权 → （严格 300）→ 420 → PADDING+RESPONSE-PORT(400) → 应答
```

| 请求状态 | 响应 |
| --- | --- |
| 未配凭据 | 不做任何鉴权判定；带伪造 MI 的请求与裸请求**逐字节相同** |
| 长期：无 MI | 401（挑战）|
| 长期：有 MI 但缺 `USERNAME`/`USERHASH`（至少一个）、`REALM`、`NONCE` | **400** |
| 长期：realm 不符 / 未知用户 / MAC 不匹配 | 401 |
| 长期：nonce 过期 | **438** + 新 `NONCE`（+ REALM + PASSWORD-ALGORITHMS）|
| 短期：缺 `USERNAME` 或 `MESSAGE-INTEGRITY` | 400（RFC 5389 §10.1.2）|
| 认证通过后的 200 / 420 / PADDING+RESPONSE-PORT 400 / **严格 300** | **均需签名**；500 不签名（拿不到 identity，已在 README 登记）|
| 严格 `--alternate-server` + 有效凭据（同址族） | **签名 300**（请求所用 MI / MI-SHA256；无凭据先走 401/400/438）|
| 匿名 opt-in `--alternate-allow-anonymous` | pre-auth **未签名 300**（已知 RFC 偏离；需 `--alternate-server`）|
| `--auth-require-sha256` + MD5 凭据 | 401（广告列表只有 SHA256）|
| MI 后属性（§15.4/§9）| 不参与鉴权查找；伪造 `USERNAME`/`REALM`/`NONCE`/`PASSWORD-ALGORITHM` 无效；MI-SHA256/FINGERPRINT 例外保留；`verify_integrity` 原始扫描不变 |

## 4. Validation & Error Matrix

| 条件 | 行为 |
| --- | --- |
| 算法声明与签名不一致（如声明 SHA256 用 MD5 签） | 401（不可降级）|
| 16 字节 USERHASH | 401（`find_user` 拒绝）|
| nonce 换 secret / 篡改 / 错 IP | 401 |
| 401/438 | **必须计入限速桶**；未开限速时启动打印告警 |
| 401 体积 | ~96B（realm `example.org`），对 28B 请求 **3.43×**；README 要求「开鉴权须配限速」|
| `--alternate-server` 严格模式未配鉴权 | 启动失败（先于端口绑定；提示长期或短期凭据或 `--alternate-allow-anonymous`）|
| `--auth-file` | 每行 `user:password`；只去行尾 `\r`，**保留口令首尾空格**；`#` 注释 |

## 5. Good / Base / Bad

- **Good**：`USERHASH` 用完整 32 字节摘要；缺属性 400、值错 401；响应签名覆盖 200/420/400/严格 300。
- **Base**：只测「自己客户端 + 自己服务端」的 USERHASH（共享错误约定会自证）。
- **Bad**：`USERHASH` 取 `digest[..16]` —— 对 RFC 合规客户端全部 401，且自家测试仍绿。

## 5b. TURN REST 临时凭据（`--rest-secret`）

| 项 | 契约 |
| --- | --- |
| 用户名 | `<expiry-unix>:<label>`，按**第一个** `:` 切分；label 可含 `:`；前缀非纯数字 → 不是 REST 名，走用户表 |
| 口令 | `base64(HMAC-SHA1(secret, username))`，**标准 base64**（`+/` 且带 `=`），不是 nonce 的 base64url |
| key 推导 | 与长期凭据完全相同：`MD5(username:realm:password)` / `SHA256(...)` |
| 过期 | 严格 `now >= expiry` → **401**（不是 438：nonce 仍有效，换的是凭据）|
| 优先级 | REST 名**不查用户表**（缓存/同名用户的表口令都不接受）；非 REST 名完全保持原顺序（未知用户 → 401 先于 nonce 检查）|
| 前置 | `--rest-secret` 需要 `--realm` + `--auth-secret`；可以没有静态用户；空 secret 启动失败 |
| 测试向量 | `rest_password(b"turn-test-secret", "1700000000:alice") == "AHuE7M4O2lyk3ebHJ95FoVRfR5A="` |

## 6. Tests Required（断言点）

1. HMAC-SHA1（RFC 2202）、HMAC-SHA256（RFC 4231）、MD5（RFC 1321）、RFC 5769 §2.4 长凭据向量。
2. USERHASH **32B → 200 / 16B → 401**（e2e，必须用独立实现算，不要用服务端自己的 helper）。
3. 缺 `NONCE`/`REALM`/`USERNAME(且无 USERHASH)` → 400；realm 值错 → 401。
4. 438 含 `PASSWORD-ALGORITHMS`；新 `NONCE` 与旧值不同。
5. 认证后 420 的 `MESSAGE-INTEGRITY` 可用同一 key 验签。
6. `--auth-require-sha256`：MD5 → 401、SHA256 → 200。
7. `PADDING` + 鉴权：MI 在 PADDING 之前、PADDING 仍最后。
8. 不配凭据：17 请求 × 4 配置与旧二进制逐字节一致（68 组）。
9. REST：有效 200 / 过期 401 / 错 secret 401 / 无冒号名走用户表 / 同名用户 REST 优先；
   `base64_encode` 与 RFC 4648 向量一致。
10. MI 后属性：伪造 `USERNAME`/`REALM`/`NONCE`/`PASSWORD-ALGORITHM` 在 MI 之后无效；
    缺有效前缀返回 400 而非 401 重试循环；合法前缀 + MI 后垃圾仍 200 并签名；
    RFC 8489 双完整性（MI + MI-SHA256）继续校验通过。
11. Binding over TLS/DTLS：TLS/DTLS 监听只随 `--turn` + full 构建 + 长期凭据存在；其上非 TURN 帧
    走 `decide_guarded` 的 Binding 鉴权路径。真实 TLS（`tokio-rustls`）与 DTLS（`webrtc-dtls`，
    一次性 ECDSA P-256 夹具）连接测试覆盖：匿名 → 401（REALM/NONCE/PASSWORD-ALGORITHMS），
    长期凭据签名 → 200 + `XOR-MAPPED-ADDRESS` + 可验签 MI。不提供独立 STUN-over-TLS/DTLS
    listener/ALPN（定位项）。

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
