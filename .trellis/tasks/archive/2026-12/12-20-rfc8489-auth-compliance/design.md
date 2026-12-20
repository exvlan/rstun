# 设计：RFC 8489 STUN 鉴权合规补齐

## 1. 范围与兼容基线

- 无凭据默认路径（`Auth = None`）字节冻结：`plain_response_bytes_are_frozen`、旧二进制对照、
  P2 响应 FINGERPRINT/SOFTWARE 语义均不变。
- 有凭据路径按 RFC 8489 收紧；升级后旧 nonce（无 cookie/未绑端口）失效 → 客户端收到 401 后用新
  nonce 重试。legacy 长期客户端（忽略 `PASSWORD-ALGORITHMS`，只发 `MI` + USERNAME/REALM/NONCE）
  仍走 legacy MD5 分支并得到 `MI` 响应。
- 不新增运行期依赖；PRECIS/OpaqueString 只改文档口径，不做 Unicode 规范化实现。

## 2. 数据模型与响应完整性单一化

### 2.1 Identity

当前 `Identity { username, keys: Vec<(KeyAlgorithm, Vec<u8>)> }` 允许一次响应输出两个完整性属性
（MI + MI-SHA256），不符合 RFC 8489 §9.1.3/§9.2.4「响应只能有一个」语义。改为：

```
pub struct Identity {
    pub username: String,
    pub key: Vec<u8>,
    /// 响应要输出的唯一完整性属性（MD5→MESSAGE-INTEGRITY，Sha256→MI-SHA256）
    pub integrity: KeyAlgorithm,
}
```

- `KeyAlgorithm` 继续表示「MAC/属性算法」；KDF（MD5/SHA256 key 派生）在认证阶段单独决定并用
  同一 `KeyAlgorithm` 值表示 `PASSWORD-ALGORITHM`。注意显式协商 MD5 KDF 时响应规则要求
  `MI-SHA256`，因此 `Identity.key` 是已派生字节、`Identity.integrity` 可与 KDF 算法不同：
  - 例：请求显式 `PASSWORD-ALGORITHM=MD5` + `PASSWORD-ALGORITHMS`，请求仅带 MI → 校验用
    MD5 key 做 HMAC-SHA1；响应输出 `MI-SHA256`，用同一 MD5 key 做 HMAC-SHA256。
- `auth::seal(frame, identity)` 只插入 `identity.integrity` 一个属性（仍保持 `PADDING` 最后、
  完整性属性在 `PADDING` 前）；删除双属性循环。
- `auth::integrity_overhead` 改为 `Auth::response_integrity_overhead(&self, message)`（或等价
  共享 helper），使用与认证完全相同的响应属性选择规则返回 0/24/36 字节；`decide` 的预留与
  `reflect_guard` 估算都调用它，保证估算=实发。签名响应预留仍由 `identity.integrity.attribute_size()`
  给出（`binding_success_response_reserved` 沿用，含 FINGERPRINT 预留）。
- 调用方（`src/main.rs`、`src/turn.rs`、测试 helper）改读 `identity.key` /
  `identity.integrity`；所有断言双属性的旧测试按新契约改写（双属性请求只验/回 `MI-SHA256`）。

### 2.2 请求校验与响应属性选择规则

共享 helper 实现（输入：`Mode`、请求有效属性）：

| 模式 | 请求条件 | 请求完整性校验属性 | 响应完整性属性 |
| --- | --- | --- | --- |
| ShortTerm | 含 `MI-SHA256`（可同时含 MI） | `MI-SHA256`（HMAC-SHA256） | `MI-SHA256` |
| ShortTerm | 只含 `MI` | `MI`（HMAC-SHA1） | `MI` |
| LongTerm legacy（无 `PASSWORD-ALGORITHM` 且无 `PASSWORD-ALGORITHMS`） | 含 `MI-SHA256` | `MI-SHA256`（HMAC-SHA256，key=MD5 派生） | `MI`（按 §9.2.4 legacy 分支） |
| LongTerm legacy | 只含 `MI` | `MI`（HMAC-SHA1，key=MD5 派生） | `MI` |
| LongTerm 显式协商（任一 `PASSWORD-*` 出现，必须成对合法） | 含 `MI-SHA256` | `MI-SHA256`（key=按 `PASSWORD-ALGORITHM` 派生） | `MI-SHA256` |
| LongTerm 显式协商 | 只含 `MI` | `MI`（HMAC-SHA1，key=按 `PASSWORD-ALGORITHM` 派生） | `MI-SHA256` |

- 短期 key = password 字节；长期 key：`MD5(username:realm:password)` 或
  `SHA256(...)`（legacy 固定 MD5）。REST 凭据口令先算再走同一派生。
- 请求校验先按表选「校验属性」，再用 `verify_integrity(frame,key,校验属性)`；不再要求所有
  出现属性都验。缺完整性属性：短期 400 / 长期 401（挑战），保持现有分支语义。
- 响应通过 `Identity.integrity` 单属性签名；无 `USERNAME` 输出。

## 3. nonce cookie、安全特性位与 IP:port 绑定

### 3.1 布局与常数

- 安全特性按 RFC 8489 §18.1 + 已核实勘误 6290（bit0 为最低位、bit23 为最高位）：
  - `SECURITY_FEATURE_PASSWORD_ALGORITHMS = 1 << 0`（0x000001）
  - `SECURITY_FEATURE_USERNAME_ANONYMITY = 1 << 1`（0x000002）
  - 本服务两者皆支持/广告 → 特性值 `0x000003`；24 位按大端 3 字节 `00 00 03` → base64 `AAAD`。
  - nonce cookie = `"obMatJos2"` + `"AAAD"` = `"obMatJos2AAAD"`（13 字符）。
- `NONCE` 值 = `cookie(13)` + `base64url(payload(16))`（22 字符）= **35 字符**；
  `NONCE` 属性 TLV 占用 = `4 + pad4(35) = 40` 字节（旧 28，+12）；401/438 响应字节数同步 +12。
- payload 保持 5 字节 expiry + 11 字节 HMAC tag；`base64url_decode` 只作用于去掉 cookie 后的
  22 字符段。编码 35 字节仍远小于 RFC NONCE <128 字节上限。

### 3.2 签发与校验

- `issue_nonce(client: SocketAddr, now)`：计算 expiry；tag =
  `HMAC-SHA256(secret, "rstun-nonce-v2" | features_be3 | expiry_be5 | family_tag(1) |
  client_ip_octets | client_port_be2 | password_algorithms_value())[..11]`
  （family_tag 区分 v4/v6，port 大端 2 字节；输入拼接无歧义）。
- 返回 `cookie + base64url(expiry | tag)`。同一 IP:port 同一秒可得到相同 nonce（RFC 只禁止
  不同 IP:port 复用）；不同源端口/不同 IP 因 tag 输入不同而不同。
- `check_nonce(nonce, client: SocketAddr, now)`：
  1. 必须以精确期望 cookie 开头（特性位必须与当前能力一致；篡改/清零/未知位 → `Invalid`）；
  2. 剩余段必须 base64url 解码为恰好 16 字节（旧 22 字符无 cookie nonce 直接 `Invalid`）；
  3. 重算 tag 做常量时间比较（含 expiry/IP/port/特性/广告算法列表）；
  4. 全部匹配后再判断 `now >= expiry` → `Expired`，否则 `Valid`。
- 把 `--auth-require-sha256` 等影响广告列表的配置纳入 tag：配置变更而共享 secret 未换时旧 nonce
  变为 `Invalid` → 401 新挑战（而非列出不匹配 400 卡住客户端）。

### 3.3 API 变更

- `Auth::verify(frame, message, client: SocketAddr, now)`
- `Auth::rejection_response(rejection, transaction_id, method, client: SocketAddr, now)`
- `Auth::unauthorized(..., client: SocketAddr, now)` / `stale_nonce(..., client: SocketAddr, now)`
- `Auth::issue_nonce(client: SocketAddr, now)` / `check_nonce(nonce, client: SocketAddr, now)`
- `challenge_len()` 用固定 `SocketAddr`（如 `0.0.0.0:0`）计算；长度与地址无关。
- `src/main.rs` 传 `peer`（UDP/TCP 源 `SocketAddr`）而非 `peer.ip()`；`src/turn.rs` 传 TURN 连接
  的 `peer`（`SocketAddr`，含端口）。同步更新所有测试调用点与 helper。

## 4. PASSWORD-ALGORITHMS bid-down 校验与检查顺序

### 4.1 bid-down 规则（长期）

- 从有效 `NONCE` 前缀解析 cookie 特性位；本服务合法 nonce 的 bit0 恒为 1（否则已因 cookie 不符
  被 `check_nonce` 拒为 Invalid→401）。
- 请求中 `has_pa_list = effective_attributes` 含 `ATTR_PASSWORD_ALGORITHMS`，
  `has_pa = ...` 含 `ATTR_PASSWORD_ALGORITHM`；均只读有效前缀（MI 后忽略，沿用 P1）。
- 规则：
  - `!has_pa_list && !has_pa` → legacy 分支：KDF 固定 MD5，响应 `MI`；
  - 否则：
    - 必须 `has_pa_list && has_pa`；
    - 请求 `PASSWORD-ALGORITHMS` 原始 value 必须与 `password_algorithms_value()` 逐字节相等
      （即服务器 401/438 广告并用于签发 nonce 的列表）；
    - `PASSWORD-ALGORITHM` 按 §14.12 解析（4 字节头 + params 长度一致；算法 id 已知）；
      且算法必须在广告列表内（即 `supported_algorithms()` 包含）；
    - 任一失败 → `Rejection::BadRequest`（400）。
- `--auth-require-sha256`：广告列表仅 SHA256；legacy 分支固定 MD5 在后续策略检查中仍
  401（保留现有测试/行为）；显式协商必须选 SHA256 才进入完整性校验。

### 4.2 检查顺序（重写 `verify_long_term`）

1. 必备属性缺失（无 `USERNAME` 且无 `USERHASH`、缺 `REALM`、缺 `NONCE`）→ 400。
2. 解析 `NONCE` 文本并做 nonce 结构/签名校验（含 cookie 特性与算法列表绑定）：`Invalid` → 401；
   `Expired` 暂记为待定，不立即 438。
3. bid-down 校验（§4.1 失败 → 400），得到 KDF 算法与 legacy/显式分支。
4. `REALM` 值不符 → 401。
5. 解析身份（`USERHASH` 32 字节 / `USERNAME`，含 REST 用户名优先级）；未知用户/格式错 → 401；
   `--auth-require-sha256` 与 MD5 → 401。
6. 按 §2.2 选校验完整性属性，用派生 key 验证 MAC；不符 → 401。
7. 若步骤 2 为 `Expired` → 438；否则成功返回单一 `Identity`。
- 401 响应按 `unauthorized` 构造（REALM+NONCE+PASSWORD-ALGORITHMS，新 nonce）；
  438 按 `stale_nonce` 构造（新 nonce）。401/438 不签名（失败路径无已认证 identity）。
- 短期保持：缺 USERNAME 或两种完整性都缺 → 400；未知用户/MAC 错 → 401。

## 5. 反射估算/响应预留与文档数字

- `auth.challenge_len()` 自动随 35 字符 nonce 增长（96→108，realm=example.org）；
  `response_integrity_overhead` 按单属性返回 24 或 36；`decide` 预留与 `reflect_guard` 估算一致
  （含 `--fingerprint` 现有 +8）。
- 检查 `REFLECT_ALLOWANCE=48` 与 `rstun-abuse.sh` 阈值是否仍通过；不为了让数字好看改常数。
  更新 `auth.md` 放大面表（401/438/300/200）、`rate-limit.md` 相关倍数、`protocol.md` 错误码
  说明与支持矩阵、`README.md` 测试计数/摘要。
- 互操作探针 `script/lab/rstun-interop-probe.py` 的 `auth` 项：用 Python `hashlib/hmac` 独立
  实现新逻辑与断言：
  - 401 nonce 为 35 字符且以 `obMatJos2AAAD` 开头；
  - 请求 401 带 PASSWORD-ALGORITHMS 后，构造 legacy MD5 路径（不带 PASSWORD-*）验证响应 `MI`；
  - 构造显式协商路径（带相同 PASSWORD-ALGORITHMS + PASSWORD-ALGORITHM=SHA256，带 MI-SHA256）
    验证 200 且响应只有 `MI-SHA256` 可独立验签；`USERHASH` 场景同步；
  - bid-down 负例（缺 PASSWORD-ALGORITHMS、列表不一致、算法不在列表）期望 400；
  - 错口令/16 字节 USERHASH 期望 401；更新打印的挑战字节数与 `docs/interop-matrix.md` 快照。
- 探针/测试不得依赖固定 sleep/固定端口（沿用现有 127.0.0.1 临时端口与超时预算）。

## 6. 测试策略

- `src/auth.rs` 单测：
  - 短期：MI-only / MI-SHA256-only / 双属性（只验 SHA256、响应单属性）、缺属性 400、错 MAC 401；
  - 长期：legacy MD5+MI → 响应 MI；显式 MD5/SHA256 + MI/MI-SHA256 四组合 → 响应始终单一
    `MI-SHA256`（校验分别按请求属性）；双属性请求只验 SHA256；签名断言只出现一个完整性属性；
  - bid-down：缺一属性、列表不匹配、算法不在列表、未知/畸形算法、`--auth-require-sha256`
    组合；`PASSWORD-*` 在 MI 之后仍被忽略（P1 契约）；
  - nonce：35 字符/cookie 前缀/特性值、IP 相同端口不同 nonce 不同/交叉 401、共享 secret 互认、
    过期仍 438、篡改 cookie/特性/列表/过期/端口/tag 均 401、旧 22 字符 nonce 401；
  - 顺序：缺属性 400、过期+错 MAC 401、过期+正确 MAC 438；
  - 向量：保留 RFC 5769 §2.4；新增 RFC 8489 Appendix B.1 修正向量（errata 6268/6290）的
    key/USERHASH/HMAC-SHA256/非 MI-SHA256 相关常数测试（可行范围内，避免依赖外部服务）。
- `src/main.rs` 服务测试：端到端 short-term MI-SHA256；长期 legacy/显式/双属性/bid-down/
  nonce 端口绑定/顺序；认证后的 200/300/420/严格 300 与强制 `--fingerprint` 组合仍单一完整性
  属性且可验签；反射估算/预留与实际字节一致（含新增 challenge_len）。
- `src/turn.rs`：TURN 认证使用新 `SocketAddr` 接口与单一完整性属性；既有 TURN 认证/分配测试
  同步，确保 TURN 成功响应只带一个完整性属性且可验签。
- 探针/文档门禁同步；`cargo test`（lean）/`--all-features` 计数更新 README。

## 7. 文档与规格更新

- `docs/book/src/auth.md`：短期/长期流程、响应完整性属性规则、nonce cookie 布局/特性位/IP:port
  绑定、bid-down 规则、检查顺序、放大面表、升级兼容、OpaqueString/PRECIS 口径。
- `docs/book/src/protocol.md`：RFC 8489 支持矩阵/错误码/「未实现（有意）」清单更新
  （移除 nonce cookie/特性位未实现条目；说明未实现完整 PRECIS 规范化）；nonce 长度/结构；
  MI 后属性例外兼容。
- `docs/book/src/rate-limit.md` / `README.md` / `docs/interop-matrix.md`：数字、探针输出、
  测试计数、范围声明。
- `.trellis/spec/backend/auth.md`（契约/顺序/测试要求）、`protocol-errors.md`（400/401/438 顺序）、
  `abuse-guard.md`（估算单一完整性属性与 challenge_len）、`ops.md`（如无需新 flag 则说明不变）、
  `index.md` 必要时同步。

## 8. 风险与回滚

- 非默认认证路径字节变化是 RFC 要求的预期变化；文档/探针/表同步。默认无凭据路径冻结。
- 旧 nonce 升级即失效；客户端 401 自动重试；若运维跨版本混跑且共享 secret，旧实例签发 nonce
  在新实例会 401，滚动升级期间可短暂重新挑战（可接受，写入文档）。
- TURN 认证与 STUN 共用 `auth.rs`，改动需全量 TURN 测试/互操作回归；按文件清单回滚
  （`src/auth.rs`/`src/main.rs`/`src/turn.rs`/docs/spec/probe 等），禁止工作区级破坏命令。
