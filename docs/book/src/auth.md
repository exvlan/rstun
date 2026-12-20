# 鉴权（`--auth-user` / `--realm` / `--auth-file`）

RFC 5389 §10（短期 / 长期凭据）与 RFC 8489 §9.1/§9.2/§18.1（短期
`MESSAGE-INTEGRITY-SHA256`、长期 `SHA256` / `USERHASH`、响应单一完整性属性、nonce cookie /
安全特性位、源 `IP:port` 绑定、`PASSWORD-ALGORITHMS` bid-down）。**默认完全关闭**；
TURN 复用同一套长期凭据，另有 `--rest-secret`（见 [TURN](turn.md)）。

**默认完全关闭**：不配凭据时 `MESSAGE-INTEGRITY` 等属性照旧被忽略，响应字节与 `26.410.100`
逐字节一致（`plain_response_bytes_are_frozen` + 17 请求 × 3 配置的「旧二进制 vs 新二进制」对照）。
一旦配置凭据，**只有 Binding 请求**受保护（indication 仍忽略，非 Binding 方法仍 400）。

**短期凭据**（RFC 5389 §10.1 / RFC 8489 §9.1，`--auth-user` + `--auth-pass`）

- key **就是口令**的 UTF-8 字节（§9.1.1；见下方 OpaqueString/PRECIS 口径）。
- 请求校验优先级（§9.1.3）：带 `MESSAGE-INTEGRITY-SHA256` 就按 HMAC-SHA256 校验（即使同时带
  `MESSAGE-INTEGRITY` 也只看 SHA-256）；只带 `MESSAGE-INTEGRITY` 时按 HMAC-SHA1 校验。
- 响应只带**一个**完整性属性：请求含 `MESSAGE-INTEGRITY-SHA256` → 响应
  `MESSAGE-INTEGRITY-SHA256`；否则响应 `MESSAGE-INTEGRITY`。**不得同时输出两个**，响应也**不带**
  `USERNAME`（§9.1.3）。
- 缺 `USERNAME`，或两种完整性属性都缺 → **400 Bad Request**；未知用户 / MAC 不符 → **401**
  （短期没有 realm/nonce/PASSWORD-ALGORITHMS 可提供；失败响应不签名）。
- `--auth-file` 也可用：一行一个 `user:password`，即多用户短期凭据，与 `--auth-user`/`--auth-pass`
  行为一致。口令走命令行会在 `ps` 里可见，生产环境请用 `--auth-file`（`chmod 600`）。

**长期凭据**（RFC 5389 §10.2 + RFC 8489 §9.2，`--realm` + `--auth-secret`）

```
客户端                                rstun
  ── Binding（无凭据） ──▶            401 + REALM + NONCE(35 字符) + PASSWORD-ALGORITHMS
  ── legacy：USERNAME/REALM/NONCE + MI ──▶   200（响应只带 MESSAGE-INTEGRITY）
  ── 显式：+ PASSWORD-ALGORITHMS + PASSWORD-ALGORITHM + MI(-SHA256) ──▶ 200（响应只带 MI-SHA256）
  ── 同一条但 nonce 过期（MAC 正确） ──▶     438 + 新 NONCE + REALM + PASSWORD-ALGORITHMS
```

- **响应完整性属性（§9.2.4，只回一个）**：
  - **legacy 分支**（请求既无 `PASSWORD-ALGORITHMS` 也无 `PASSWORD-ALGORITHM`）：按
    `PASSWORD-ALGORITHM=MD5` 处理；key 固定 `MD5(username:realm:password)`；响应输出
    `MESSAGE-INTEGRITY`（HMAC-SHA1）。即使请求本身带的是 `MESSAGE-INTEGRITY-SHA256`，响应仍是
    `MESSAGE-INTEGRITY`。
  - **显式协商分支**（任一 `PASSWORD-*` 出现）：key 按 `PASSWORD-ALGORITHM` 派生
    （`MD5(...)` 或 `SHA256(username:realm:password)`）；响应输出 `MESSAGE-INTEGRITY-SHA256`，
    用**同一把已派生 key**做 HMAC-SHA256（例如显式选 MD5 KDF 时响应是 MD5 key 上的
    HMAC-SHA256）。
  - 请求完整性校验（§9.2.4）：带 `MESSAGE-INTEGRITY-SHA256` 就按 HMAC-SHA256 校验，否则按
    `MESSAGE-INTEGRITY` 校验；两者同带时只验 `MI-SHA256`。任何响应最多带一个完整性属性，且
    不带 `USERNAME`。
- **bid-down 防护（§9.2.1/§9.2.4）**：本服务签发的 nonce cookie 恒置位「Password algorithms」。
  请求里：
  - 两者都不带 → 走上面的 legacy MD5 分支（兼容老客户端）；
  - 否则必须**同时**存在 `PASSWORD-ALGORITHMS` 与 `PASSWORD-ALGORITHM`，请求
    `PASSWORD-ALGORITHMS` 内容必须与服务器签发该 nonce 时广告的值**逐字节一致**，
    `PASSWORD-ALGORITHM` 必须能解析（4 字节头 + 参数长度一致）且算法在当前广告列表内；
    任一不满足 → **400 Bad Request**（不是 401、不降级）。
  - `--auth-require-sha256` 只广告 SHA256：legacy MD5 客户端仍被策略拒绝（401）；显式协商必须
    选 SHA256 才进入完整性校验（显式 MD5 因不在广告列表而 400）。
- **检查顺序（RFC 8489 §9.2.4）**：缺失必备属性（无 `USERNAME` 且无 `USERHASH`、缺 `REALM`、
  缺 `NONCE`）→ **400**；nonce 结构/签名无效或非 UTF-8/超长 → **401**；bid-down 失败 →
  **400**；`REALM` 不符/无效 → **401**；身份属性无效（未知用户、`USERNAME` ≥509 UTF-8 字节或
  非 UTF-8、`USERHASH` 长度≠32、`--auth-require-sha256` 拒绝 MD5）→ **401**；完整性 MAC 不符 →
  **401**；nonce 是本服务签发但已过期 → **438**（带新 nonce）。**过期但 MAC 不符按 RFC 先回
  401**。
- **属性长度/UTF-8 边界（RFC 8489 §14）**：`USERNAME` 必须**少于 509 UTF-8 字节**；`REALM` /
  `NONCE`（以及服务端发出的 `SOFTWARE` / reason phrase）必须**少于 128 字符**。运行期越界或
  非 UTF-8 按**值错误**处理（`401`，保留上述顺序）；启动配置 `--realm` 非空且 <128 字符、
  `--auth-user` / `--auth-file` 用户名 <509 UTF-8 字节，违反则**启动失败**不截断。
  `SOFTWARE` / reason phrase 的固定值由测试锁定 <128 字符。
- **缺失 ≠ 无效**：请求缺 `REALM` / `NONCE` / 身份属性（`USERNAME` 与 `USERHASH` 都没有）→
  **400**；属性齐全但值不对（realm 不符、用户不存在、`USERHASH` 不是 32 字节、MAC 不匹配、
  nonce 无效）→ **401**。长期请求完全没有 `MESSAGE-INTEGRITY(-SHA256)` → 401 挑战。
- 口令本身**从不直接比较** —— 比的是 MAC，且用自写的**常量时间** `auth::ct_eq`（不引入 `subtle`
  依赖）；`USERNAME` 与 `USERHASH` 的比对同样走它（避免用户名存在性时序探测）。
- `USERHASH`（§14.4）可替代 `USERNAME`，此时请求里**没有**明文用户名。值必须是**完整**的
  `SHA256(username:realm)`（**32 字节**）；16 字节的截断值不是 `USERHASH`，按值无效回 401。
  **legacy MD5 分支下 `USERHASH` 可认证**（key = MD5(username:realm:password)，向服务端
  已知用户逐个常量时间比对哈希）；**显式协商 MD5 KDF + `USERHASH` 仍被拒（401）**（RFC 8489
  §9.2.4 不允许该组合）。`MESSAGE-INTEGRITY-SHA256` 只接受完整 **32 字节**，未声明截断协商，
  16/24/28 字节一律 401。
- **nonce 无状态 + RFC 8489 nonce cookie**：`NONCE` 值固定 **35 个字符**：
  - 13 字符 nonce cookie = `obMatJos2` + 4 字符标准 base64 的 24 位安全特性值。按已核实勘误
    6290（bit0 为最低位、bit23 为最高位），`Password algorithms = bit0`、
    `Username anonymity = bit1`；本服务两项均支持（广告 `PASSWORD-ALGORITHMS` 且支持
    `USERHASH`），24 位值 `0x000003` → bytes `00 00 03` → `AAAD`，cookie 恒为
    `obMatJos2AAAD`。
  - 22 字符 URL-safe base64 payload：`expiry(5B) | tag(11B)`。tag =
    `HMAC-SHA256(secret, "rstun-nonce-v2" | features(3B) | expiry(5B) | family(1B) |
    client_ip | client_port(2B) | password_algorithms_value())[..11]`。
  - **绑定源 `IP:port`**：同一 IP 的不同源端口得到不同 nonce，交叉使用按无效 nonce（401）；
    同时绑定当前安全特性集与广告算法列表（配置变化而共享 secret 未换时旧 nonce 变无效 → 401
    新挑战，而不是卡在 400）。校验只重算期望值并常量时间比较，**没有服务端表**：同一
    `--auth-secret` 的多个实例/重启后的进程仍能互认（同一源 `IP:port`）。
  - 有效期 `--nonce-lifetime`（默认 3600 秒）；**过期判定是严格的**（`now >= expiry` 即过期）：
    设计稿里的「±5 分钟时钟偏差容忍」没有实现成宽限期 —— 那会把每个配置的有效期都拉长 5 分钟
    （`--nonce-lifetime 1` 就不再是 1 秒）。需要容忍时钟偏差时把 `--nonce-lifetime` 调大即可。
  - **升级兼容**：旧版签发的 22 字符 nonce（无 cookie、未绑端口）升级后一律失效（401），
    合规客户端收到 401 会用新 nonce 自动重试；滚动升级且共享 secret 时旧/新实例签发的 nonce
    互不认，会短暂多一次 401 挑战。legacy 长期客户端（忽略 `PASSWORD-ALGORITHMS`、只发 MI）
    继续可用，响应为 `MESSAGE-INTEGRITY`。
- **OpaqueString / PRECIS 口径**：RFC 8489 使用 RFC 8265 `OpaqueString`（PRECIS）处理
  username/realm/password，取代 RFC 5389 时代的 SASLprep（§9.1.1/§9.2.2/§14.4 注释）。
  **本实现当前按配置/线上的 UTF-8 字节原样使用，未做 OpaqueString 规范化**；非 ASCII 凭据需要
  客户端先按 RFC 8265 规范化（或部署方在配置里直接提供规范化后的字节）。`--auth-file` 只去掉
  行尾 `CR/LF`；口令首尾空格是数据、不会被 trim。
- 判定顺序（最终实现）：**限速/反射防护（准入）→ FINGERPRINT → 鉴权**（匿名 opt-in
  `--alternate-allow-anonymous` 时 300 在鉴权**之前**）**→ 严格 300 → 420 → 400 组合
  → 正常应答**。默认严格模式下 `300` 在鉴权**之后**且按上文的单一完整性属性规则签名（legacy
  请求 MI、显式协商 MI-SHA256；RFC 5389 §15.6 / RFC 8489 §14.8 要求有效凭据与受完整性保护的
  300）；FINGERPRINT 先于鉴权（先证消息完整、再证凭据）；`401`/`438` 本身也先过了限速桶，所以
  401 洪水不会绕过准入；401/438 失败响应不签名。`--no-stun` 时 Binding 在 method 检查后、
  alternate/鉴权前直接静默（`Decision::Ignore`）；`--allow-anonymous-stun` 时鉴权段对 Binding
  直接取匿名 `identity=None`（不校验、不计 auth 计数），TURN 方法仍走完整长期鉴权。
- **MI 之后属性忽略**（RFC 5389 §15.4 / RFC 8489 §9）：请求里跟在 `MESSAGE-INTEGRITY` 之后的
  属性不参与认证查找（仅 `MESSAGE-INTEGRITY-SHA256` 与 `FINGERPRINT` 例外；无 MI 时
  MI-SHA256 之后只保留 `FINGERPRINT`）；伪造的 `USERNAME` / `REALM` / `NONCE` /
  `PASSWORD-ALGORITHM` / `PASSWORD-ALGORITHMS`、`PADDING` / `RESPONSE-PORT` / `CHANGE-REQUEST`
  或未知必需属性写在 MI 之后都不生效。`verify_integrity` 的原始字节扫描保持不变。

**放大面（必须配合限速）**

| 响应 | 字节（realm=`example.org`） | 对 20B 请求 | 对 28B 请求 |
| --- | --- | --- | --- |
| `401`（`ERROR-CODE` + `REALM` + `NONCE(35)` + `PASSWORD-ALGORITHMS`） | **108**（realm 每多 4 字节 +4） | 5.40× | 3.86× |
| `438`（`ERROR-CODE` + `REALM` + `NONCE(35)` + `PASSWORD-ALGORITHMS`） | **108** | 5.40× | 3.86× |
| `200` 成功（含 `MESSAGE-INTEGRITY`） | **76** | 3.80× | 2.71× |
| `200` 成功（含 `MESSAGE-INTEGRITY-SHA256`） | **88** | 4.40× | 3.14× |
| `300` 严格模式（IPv4，签名 `MI` / `MI-SHA256`） | **80 / 92** | 4.00× / 4.60× | 2.86× / 3.29× |
| `300` 匿名 opt-in（IPv4，未签名） | **56** | 2.80× | 2.00× |

结论：**开鉴权必须同时开限速**（`--rate-limit` 至少覆盖每源 IP，`--reflect-ratio` 覆盖重定向
探针）。启动时若配了凭据却没开任何抗滥用开关，会打一条 `warn` 明说这一点。

`401` / `438` 只回**请求源**、不响应 `RESPONSE-PORT`，因此不能被引到任意第三方端口（不构成
反射）；回包量仍受每源令牌桶约束。反射防护的比例规则只管带重定向属性的**成功**应答；开启鉴权
时它的估算取「签名后的成功响应」与「401 挑战」的**较大者**（未认证请求实发 108B 的 401，
不能按 76B 的成功响应去估；签名响应只按单一完整性属性计 24/36 字节）。配置
`--alternate-server` 时严格模式估算取「签名后的 300」与「401 挑战」的较大者（匿名 opt-in
模式按未签名 300 实发值）；这些响应的放大面同属一类，`docs/interop-matrix.md` 与本节都登记了
实测字节数。

**对既有能力的影响**

- **ICE**：开鉴权后，无凭据的 ICE 连通性检查会收到 401 —— 注意 **coturn 默认并不这样**：
  coturn 需要额外开启 `--secure-stun` 才会对无凭据的 Binding 强制认证，默认匿名 Binding 仍回 200。
  本服务默认“配了凭据即对所有 Binding 强制认证”（等价 coturn 常开 `--secure-stun`）；需要在配了
  TURN 长期凭据的同时保留匿名 Binding，可显式开启 `--allow-anonymous-stun`（opt-in）：所有传输
  （明文 UDP/TCP、TURN TLS/DTLS 的 Binding 回退、独立 STUN TLS/DTLS）上的 Binding 都直接按匿名
  处理，返回未签名的 200 + `XOR-MAPPED-ADDRESS` + `SOFTWARE`（仍受 `--mapped-address` /
  `--fingerprint` / `--no-software-attribute` / RFC 5780 影响）；即使请求携带伪造或错误凭据属性
  也按匿名处理（不返回 401/438），且不查凭据、不计 auth 计数。TURN 方法（Allocate/Refresh/
  CreatePermission/ChannelBind/Connect/ConnectionBind）、ChannelData、TURN 鉴权与 REST 完全不变，
  仍强制长期凭据。该开关要求 `--turn`，并与 `--no-stun`、`--alternate-server` /
  `--alternate-allow-anonymous` 互斥；反射防护按实际匿名成功响应估算（不把不会发出的 401 算进
  上限），准入/限速/在途/FINGERPRINT 顺序不变。默认关闭时（含仅配凭据不开此开关）所有既有
  401/438/签名 200 与字节冻结不变。
- **TURN-only**：`--no-stun` 让所有入口上的 STUN Binding 静默无响应（计入 `ignored`，stream
  连接保持打开、后续 TURN 帧照常处理）；TURN 方法、ChannelData、中继/配额/指标完全不变。
  TURN DTLS 上无 magic cookie 的 Binding 请求同样不返回 500（无 cookie 的 TURN 请求仍按
  RFC 8489 §11 返回 500）。详见 [TURN](turn.md)。
- **RFC 5780**：`CHANGE-REQUEST` / `RESPONSE-PORT` 与鉴权正交，带凭据即可正常使用；
  反射防护先于鉴权，所以小于门槛的重定向探针仍可能先被 400/静默丢弃。UDP 上
  `CHANGE-REQUEST` 落在无法换源的 socket 时按 RFC 5780 §6 回 `420` + `UNKNOWN-ATTRIBUTES`
  （认证请求的 420 带单一完整性属性）。
- **`--alternate-server`**：默认严格模式需要已配置任一鉴权方式（长期 `--realm` + `--auth-secret`
  + 用户，或短期 `--auth-user`/`--auth-pass`），且只有通过鉴权、与目标同址族的 Binding
  请求得到**签名**的 300；未配置鉴权时启动失败（先于端口绑定校验）。显式
  `--alternate-allow-anonymous` 保留鉴权前匿名未签名 300 的旧行为（登记为与 RFC 5389 §15.6 /
  RFC 8489 §14.8 MUST 冲突的已知偏离）。
- **`--rfc3489-compat` 与鉴权互斥**：经典 RFC 3489 UDP 兼容只提供未认证基础 STUN，与任何鉴权
  配置（含 `--realm` / `--auth-user` / `--auth-pass` / `--auth-file`）组合会在绑定前启动失败；
  不会出现绕过鉴权的经典路径。
- **安全监听上的 Binding（TLS/DTLS）**：鉴权逻辑与传输无关。独立 STUN 监听
  （`--stun-tls-listen` / `--stun-dtls-listen`，不需要 `--turn` 或凭据）与 TURN 安全监听上的
  Binding 回退都走 `decide_guarded`：配置凭据后同样经受 401 挑战 → 签名 200 / 438 / bid-down
  400；不配凭据时匿名 Binding 直接 200；开启 `--allow-anonymous-stun` 时同一共享决策路径按
  匿名 200 处理（TURN 安全监听上的 TURN 方法仍认证）。TLS/DTLS 的 ALPN（`stun.nat-discovery` /
  `stun.turn`）只表示监听角色，**不改变**鉴权语义；DTLS 不协商 ALPN 也不影响其上的 Binding
  鉴权。`--fingerprint` / `--no-software-attribute` 组合在 TLS/DTLS 上同样生效
  （`decide_guarded` 统一 finalize）；TURN 成功响应仍不受 `--no-software-attribute` /
  `--fingerprint` 影响。真实连接测试：`binding_over_tls_uses_the_stun_auth_path`、
  `binding_over_dtls_uses_the_stun_auth_path`、`stun_over_tls_uses_the_shared_decision_path`、
  `stun_over_dtls_uses_the_stun_auth_path`，以及
  `allow_anonymous_stun_over_tls_answers_unsigned_and_keeps_turn_auth` /
  `allow_anonymous_stun_over_dtls_answers_unsigned_and_keeps_turn_auth`。
