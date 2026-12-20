# Research: RFC 5389 / RFC 8489 / RFC 5780 对照 rstun STUN 侧缺口盘点

- **Query**: 以 RFC 5389（STUN）、RFC 8489（STUN 新版）与 RFC 5780（NAT behavior discovery）为基准，逐项对照当前 `rstun` 的 STUN 侧实现/文档/测试，列出已支持 / 部分支持 / 未实现（刻意不做）/ 真实缺口 / 待验证，并提供证据。
- **Scope**: 外部 RFC（RFC Editor 原文）+ 内部代码/测试/文档；只做 STUN 侧；TURN（RFC 8656 / RFC 6062）只在边界处标注；coturn STUN 侧能力对照未在本文件展开（PRD 的第 3 层，另行研究）。
- **Date**: 2026-12-20

## 摘要

### Top 缺口（真实缺口，按影响排序）

1. **`300 Try Alternate` 未认证即发送、且不带完整性保护**（真实缺口）
   - RFC 5389 §15.6 / §11（同址族见 §15.11）与 RFC 8489 §14.8 均规定：`300` **只能**在请求带了 `USERNAME`/`USERHASH` 与有效 `MESSAGE-INTEGRITY`（或 `MESSAGE-INTEGRITY-SHA256`）时发送，且响应 **MUST** 用同一完整性属性保护；RFC 5389 §15.11 与 RFC 8489 §10 还要求 `ALTERNATE-SERVER` 与请求源地址同址族。
   - 当前：`--alternate-server` 在鉴权检查之前直接对所有 Binding 请求回 300，且永远不签名；测试 `redirect_wins_over_authentication` 明确把该行为固定下来（`src/main.rs:2410-2426`, `src/main.rs:9515-9534`, `src/protocol.rs:705-722`）。本次探针实测：无凭据 20 字节 Binding → `0x0111`，属性仅 `ERROR-CODE(0x0009)` + `ALTERNATE-SERVER(0x8023)`，无 `MESSAGE-INTEGRITY`。
   - 文档 `docs/book/src/protocol.md:66,119-128` 与 `docs/book/src/auth.md:46-48,74` 明写"300 先于鉴权、重定向不需要认证"，但这与两份 RFC 的 MUST 冲突；它**未**被列入 `protocol.md:141-171` 的「未实现（有意）」清单。

2. **RFC 5780 三个合规缺口（均可复现）**（真实缺口）
   - **响应缺 `MAPPED-ADDRESS`**：RFC 5780 §6.1 规定服务器 **MUST include both MAPPED-ADDRESS and XOR-MAPPED-ADDRESS**；`--alt-listen` 下默认只发 `XOR-MAPPED-ADDRESS`，`MAPPED-ADDRESS` 需另开 `--mapped-address`（`src/protocol.rs:601-610`, `src/main.rs:2548-2554`）。本次探针：`--alt-listen` 普通 Binding 响应属性为 `[0x0020, 0x802b, 0x802c, 0x8022]`，**无 `0x0001`**。
   - **没有第二地址时 `CHANGE-REQUEST` 回 200 而不是 420**：RFC 5780 §6 规定不能提供同端口双地址时 **MUST respond with 420** 给任何带 `CHANGE-REQUEST` 的请求（§5 是客户端「MUST be prepared to receive 420」）。当前 `response_route` 在无 plan / 非 plan socket 上把 `CHANGE-REQUEST` 当普通 Binding 忽略，回 200（`src/main.rs:2595-2598`, `docs/book/src/protocol.md:16,18` 引用 §5 作为依据）。本次探针：未开 `--alt-listen` 的 `CHANGE-REQUEST 0x04` → `0x0101`（不是 420）。
   - **TCP 的 `OTHER-ADDRESS` 指向未监听端口**：`Plan::tcp_listeners()` 只在 `ip1:p1` / `ip2:p1` 绑 TCP（`src/rfc5780.rs:141-152`, `src/main.rs:1069-1071`），但 TCP Binding 仍走 `context.addresses()`，`OTHER-ADDRESS` 用 `other_of()` 翻成 `ip2:p2`（`src/main.rs:2612-2616`, 单测 `tcp_ignores_change_request_and_answers_on_the_same_connection` 断言 `127.0.0.2:3479`）。本次探针：TCP 响应 `OTHER-ADDRESS=127.0.0.2:34969`，对该地址 TCP 连接 `ConnectionRefused`。RFC 5780 §3.1 明确映射行为测试可用于 **UDP、TCP 或 TCP/TLS**，§6 要求为 UDP/TCP/TLS 分配两 IP 同端口对，而代码注释/文档写「RFC 5780 只定义在 UDP」（`src/rfc5780.rs:143-146`, `docs/book/src/nat-discovery.md:207`）——与 §3.1 不符。

3. **`MESSAGE-INTEGRITY` 之后的属性没有被忽略**（真实缺口）
   - RFC 5389 §15.4 与 RFC 8489 §9 均要求：除 `FINGERPRINT`（以及 8489 的 `MESSAGE-INTEGRITY-SHA256`）外，代理 **MUST ignore** 所有跟在 `MESSAGE-INTEGRITY` 之后的属性；8489 还要求 `MI-SHA256` 之后（无 MI 时）除 `FINGERPRINT` 外同样忽略。
   - 当前 `unknown_attributes()` 扫描整个 body 直到末尾，`auth::attribute()` 也在整个 body 查找第一个匹配（`src/protocol.rs:472-483`, `src/auth.rs:978-984`），都没有在 MI/MI-SHA256 处截断。本次探针：`MESSAGE-INTEGRITY(20B)` 后跟未知 comprehension-required `0x0033` → 回 **420**（应为忽略后 200）。同理，写在 MI 之后的 `USERNAME`/`REALM`/`NONCE` 也会被认证路径读取。
   - 影响：依赖「MI 后只放 FINGERPRINT」之外扩展属性（或恶意构造）的客户端会得到 420/401，而非规范要求的忽略后成功。

4. **RFC 8489 §9.1 短期凭据的 `MESSAGE-INTEGRITY-SHA256` 未实现；响应完整性属性选择有边缘偏差**（范围外补强；按当前 README 只承诺 §9.2，列为口径决策）
   - `verify_short_term` 只按 `MESSAGE-INTEGRITY`（HMAC-SHA1）校验（`src/auth.rs:387-408`）；只有 `MI-SHA256` 的短期请求会 401，双属性请求只看 MD5。RFC 8489 §9.1.3 要求在 `MI-SHA256` 存在时按 SHA-256 计算，并规定响应只包含与请求匹配的那一个完整性属性。
   - README 范围声明只写「RFC 8489 §9.2 的 SHA256/USERHASH」（`README.md:17-19`），`auth.md:10-12` 也写短期只校验 `MESSAGE-INTEGRITY` —— 因此它不违反现有范围承诺；但从 RFC 8489 完整协议看是 §9.1 机制缺失，是否升级为 P1 取决于是否决定宣称覆盖完整 RFC 8489。建议作为 P2 口径决策（或补齐），不要与已承诺范围内的 P1 MUST 缺口混同。
   - 长期侧：请求同时带 MI+MI-SHA256 时 `select_algorithms` 两者都验、`seal()` 两者都回（`src/auth.rs:520-538, 801-822`）；RFC 8489 §9.2.4 要求「除非按 MD5 处理，否则 MUST include MI-SHA256」，§9.1.3 更直说响应只能是其中一个。属于边缘偏差，需要结合 nonce cookie 一起定口径。

5. **文档已登记的 RFC 8489 MUST 偏离（刻意不做，但不是「无影响」）**
   - **nonce cookie / security-feature bits 未实现**：RFC 8489 §9.2 要求支持本规范的服务器给 NONCE 加 `obMatJos2` + 24 位安全特性编码前缀（§18.1：Bit 0 Password algorithms、Bit 1 Username anonymity；全零也必须编码）；§9.2.4 规定 401/438 若带 `PASSWORD-ALGORITHMS`，MUST 设置对应位；无 cookie 位时接受 `PASSWORD-ALGORITHMS`/`PASSWORD-ALGORITHM` 的 bid-down 校验也无从谈起。当前响应 401/438 发 `PASSWORD-ALGORITHMS` 但 NONCE 仍是纯 `base64url(expiry|HMAC)[..]`，无前缀（`src/auth.rs:661-705, 740-783`），虽在 `docs/book/src/protocol.md:159-163` 明示不做，但与 RFC 8489 的 MUST 直接冲突（注：文档引用为「RFC 8489 §9.2.3」，实际 nonce cookie 在 §9.2 开头与 §18.1）。
   - **nonce 不绑源端口**：RFC 8489 §9.2.4 要求「服务器 MUST NOT 对两个请求选择相同 NONCE，除非它们源 IP 与端口都相同」；当前只绑 client IP（`src/auth.rs:740-783`），文档已在 `protocol.md:159-163` 声明。影响：同 NAT 同 IP 不同端口客户端可互换 nonce。

### 值得做（建议优先级见后文）

- **P1（合规修复，改动面集中在 RFC 5780 与认证入口）**：RFC 5780 的 `MAPPED-ADDRESS` / `CHANGE-REQUEST` 420 / TCP `OTHER-ADDRESS` 三处；`300 Try Alternate` 的鉴权/签名/同址族约束；MI 之后属性忽略规则。
- **P1/P2（产品口径决策，非单纯代码）**：是否补齐 RFC 8489 的 nonce cookie/security-feature 位与 nonce IP:port 绑定（当前是文档明示的刻意不做，但与 MUST 冲突）；是否支持短期 §9.1 `MI-SHA256` 与双完整性响应只回匹配属性（当前 README 只承诺 §9.2，故属范围外补强/P2；若宣称完整 RFC 8489 则升为 P1）；是否支持 OpaqueString/PRECIS 取代文档里的 SASLprep 表述（`auth.rs:21`, `protocol.md:164-166` 仍写 SASLprep；RFC 8489 已改用 OpaqueString）。
- **P2（小项/文档/测试）**：`--alternate-server` 同址族与 `ALTERNATE-DOMAIN`；RFC 5389/8489 长度上限（USERNAME/REALM/SOFTWARE/reason）；`SOFTWARE` 可配置（SHOULD）；不支持的 method 是 400 还是静默丢弃的规范解释；RFC 3489 后向兼容（SHOULD）；补 RFC 8489 Appendix B.1 向量测试；文档中「RFC 5389 服务端全行为 / RFC 5780 全量 / RFC 8489 鉴权扩展」（`protocol.md:57-59`）应随实际支持矩阵收敛。

### 明确不做（文档已声明，不应当作缺口）

- 小规模定位：ACME/OCSP、租户/数据库/配置文件（`README.md:17-31`, `protocol.md:148-156`）。
- 鉴权侧无用户数据库、无按 realm 路由、无 nonce 黑名单（`protocol.md:157-158`）；`500` 不签名（`protocol.md:71,167-168`）；`FINGERPRINT` 默认不校验（`protocol.md:169`）；`ALTERNATE-SERVER` 只 `ip:port` 单目标（`protocol.md:170`）；`RESPONSE-PORT` 在 TCP 上忽略（`protocol.md:171`）。
- `PADDING` 响应长度回显请求而非按出接口 MTU 的 SHOULD（**有意偏离**，`docs/book/src/nat-discovery.md:94-100`）。
- RFC 5780 联邦只支持 UDP+IPv4、成员单 IP 组成有向置换环、TURN 方法不在 alt socket、联邦 TCP Binding 不带 5780 属性、对端不可达回 500（`nat-discovery.md:125-188,207`）。
- 抗滥用状态仅在本进程内存、不做 DPI/长期审计（`docs/book/src/rate-limit.md:176-181`）。
- TURN / RFC 8656 / RFC 6062 不在本审计范围；STUN over TLS/DTLS（RFC 5389 §13 / RFC 8489 §12 的 MAY）也不在范围声明里（TURN 的 `turns:`/DTLS 是另一条线）。

---

## RFC 5389 / RFC 8489 对照表

> 状态口径：**已支持** / **部分支持** / **未实现（刻意不做）** / **真实缺口** / **待验证**。
> 外部依据列为 RFC 编号+章节（URL 见文末）；仓库证据列给出 `file:line` 与测试名。

| 条款/属性/行为 | 状态 | 仓库证据 | 外部依据 | 影响/建议 |
| --- | --- | --- | --- | --- |
| 20 字节头：首两位 0、`Message Length` 4 字节对齐、magic cookie `0x2112A442`、96-bit transaction ID；`Message Length` 只计属性 | 已支持 | `src/protocol.rs:80-86,294-370`（`peek_frame_len` / `parse` / `validate_attributes`）；测试 `protocol::tests::malformed_messages_are_rejected`（`src/protocol.rs:1497`）、`bare_binding_request_is_twenty_bytes_of_header_only`（`src/protocol.rs:1063`）、RFC 5769 向量 `tests_interop::rfc5769_*`（`src/tests_interop.rs:96-246`） | RFC 5389 §6；RFC 8489 §5 | 编解码基础符合；畸形包丢弃不 panic 有测试（`src/main.rs:5171` UDP listener 存活） |
| 消息类型编码（class C1/C0、method M11..M0）与附录 A 位运算 | 已支持 | `src/protocol.rs:180-206`；测试 `message_class_and_method_decode_rfc_examples`（`src/protocol.rs:1821`） | RFC 5389 §6 / Appendix A；RFC 8489 §5 / Appendix A | 与 RFC 示例一致 |
| TLV 属性：length 不含 padding、4 字节对齐、sender 零填充、receiver 忽略 padding；重复属性处理第一份 | 已支持 | `src/protocol.rs:371-399,896-902`（`push_attribute` 零填充）；`src/auth.rs:978-984`（first occurrence）；测试 `attributes_are_padded_to_four_byte_boundaries`（`src/protocol.rs:1553`）、`attributes_iterator_stops_at_an_overrun`（`1577`） | RFC 5389 §15 / §6；RFC 8489 §14 | 基本符合；padding 非零未被拒绝（规范要求 receiver 忽略，符合） |
| `XOR-MAPPED-ADDRESS`（IPv4/IPv6 的 cookie/txid XOR 规则） | 已支持 | `src/protocol.rs:906-974`；测试 `ipv4_binding_response_round_trips_the_xor_mapped_address`（`src/protocol.rs:1077`）、`ipv6_...`（`1117`）、`xor_encoding_matches_the_reference_codec`（`1138`）、RFC 5769 §2.2/§2.3（`src/tests_interop.rs:140-206`） | RFC 5389 §15.2；RFC 8489 §14.2 | 已互操作（coturn/pion/webrtc/stun-types，`docs/interop-matrix.md:81-246`） |
| `MAPPED-ADDRESS` | 部分支持（默认关闭，`--mapped-address` 才发） | `src/protocol.rs:601-610`；`src/main.rs:206-209,1853-1862,2548-2554`；测试 `mapped_address_is_off_by_default_and_wired_through_the_flag`（`src/main.rs:6220`）；文档 `protocol.md:94-98` | RFC 5389 §15.1；RFC 8489 §14.1 | RFC 5780 场景下是 MUST（见 RFC 5780 表）；普通 STUN 默认关闭是字节冻结选择 |
| `SOFTWARE` 属性 | 部分支持（输出 `rstun/<version>`；不可配置；开启反射防护且小探针时省略） | `src/main.rs:1763,2341-2360,2551`；测试 `plain_response_bytes_are_frozen`（`src/protocol.rs:1214`）、`software_is_dropped_only_for_small_redirect_probes`（`src/main.rs:6774`）；文档 `rate-limit.md:109-119` | RFC 5389 §15.10, §7.3.1.1, §16.1.2（SHOULD 可配置）；RFC 8489 §14.14, §16.1.2 | 可选属性；省略条件有理由（防放大）。§16.1.2 的"可配置"SHOULD 未实现（无 `--no-software` 之类开关）——低优先级 |
| `ERROR-CODE` 编码（class/number、reason 短语）与错误响应保留请求 method | 已支持 | `src/protocol.rs:649-693`；测试 `error_response_carries_the_error_code`（`1586`）、`error_response_keeps_the_request_method`（`1609`） | RFC 5389 §15.6, §7.3.1.1；RFC 8489 §14.8, §6.3.1.1 | 400/401/420/438/500 已实现；300 见单独行 |
| `UNKNOWN-ATTRIBUTES`（`2×N` 字节，不重复末项，padding 不计 Length）与 420 | 已支持 | `src/protocol.rs:472-483,851-879`；测试 `unknown_attribute_response_is_a_420_with_a_two_byte_per_type_list`（`1392`）、`unknown_comprehension_required_attribute_gets_a_420`（`src/main.rs:6114`）、`protocol.rs:1313` | RFC 5389 §7.3.1, §15.9；RFC 8489 §6.3.1, §14.13 | 与规范一致；鉴权开启时 420 在鉴权之后且签名（`src/main.rs:2482-2498`, 测试 `authenticated_420_and_400_are_signed` `src/main.rs:9184`） |
| `CHANGE-REQUEST` 之外的未知 comprehension-required 属性必须 420；comprehension-optional 忽略 | 已支持（除 MI 后属性规则，见下行） | `src/protocol.rs:406-408,436-483`；测试 `protocol.rs:1313,1386-1388`；`src/main.rs:6114` | RFC 5389 §7.3.1, §15, §18.2；RFC 8489 §6.3.1, §14 | 已知属性表显式收录鉴权簇与 ICE 簇（`protocol.rs:436-463`, 测试 `ice_and_auth_attributes_still_get_a_binding_response` `src/main.rs:6183`） |
| **MI / MI-SHA256 之后的属性必须被忽略**（除 FINGERPRINT，及 8489 的 MI-SHA256 对应规则） | **真实缺口** | `src/protocol.rs:472-483`（扫描全 body）；`src/auth.rs:978-984`（`attribute()` 全 body 取第一）；无截断逻辑；本次探针 `MI + 0x0033` → 420 | RFC 5389 §15.4；RFC 8489 §9（"MUST ignore all attributes that follow MESSAGE-INTEGRITY" / "…follow MESSAGE-INTEGRITY-SHA256…"） | 建议在解析/认证入口按位置截断（MI 后只允许 MI-SHA256 / FINGERPRINT），否则 420/401 误判；影响边缘但属 MUST |
| FINGERPRINT（CRC32 XOR 0x5354554e、必须末位、Length 含自身） | 部分支持（校验存在但默认关闭；`--check-fingerprint` 开启；不添加响应 FINGERPRINT） | `src/protocol.rs:746-826`；`src/main.rs:2675-2707`；测试 `fingerprint_verdict_covers_absent_valid_mismatch_and_position`（`src/protocol.rs:1638`）、`fingerprint_value_is_the_rfc_xor_of_the_crc`（`1703`）、`fingerprint_five_states_over_udp`（`src/main.rs:7514`）；文档 `protocol.md:107-117,169` | RFC 5389 §8, §15.5；RFC 8489 §7, §14.7 | FINGERPRINT 可选、usage 决定；默认不校验已在「刻意不做」中声明；CRC 覆盖范围与 RFC 5769 向量一致 |
| 短期凭据（`USERNAME` + `MESSAGE-INTEGRITY`，key=SASLprep(password)） | 部分支持（RFC 5389 流程已实现；未做 SASLprep；无 RFC 8489 SHA256） | `src/auth.rs:387-408`；`src/main.rs:9443`（缺凭据 400、错口令 401）；文档 `auth.md:10-16` | RFC 5389 §10.1, §15.4；RFC 8489 §9.1 | RFC 5389 短期主流程符合（400/401、响应只带 MI、不带 USERNAME）；见 SASLprep 与 MI-SHA256 两行 |
| 短期凭据 `MESSAGE-INTEGRITY-SHA256`（RFC 8489 §9.1） | **未实现（范围外补强/口径决策；README 只承诺 §9.2 长凭证）** | `src/auth.rs:369-383,387-408`（仅 `verify_integrity(...Md5)`）；`docs/book/src/auth.md:10-12` 明写「只校验 MESSAGE-INTEGRITY」；`README.md:17-19` 仅提 §9.2 | RFC 8489 §9.1.2, §9.1.3 | 只带 MI-SHA256 的 ICE/短期客户端会 401；当前范围声明未覆盖，属 P2 口径决策：补齐，或显式写明只覆盖 §9.2；若宣称完整 RFC 8489 则升为 P1 |
| 长期凭据 401/438 挑战流程（401 + REALM + NONCE + PASSWORD-ALGORITHMS；438 + 新 NONCE/REALM/PASSWORD-ALGORITHMS） | 已支持 | `src/auth.rs:661-705`；`src/main.rs:8828,8992,9064`；探针 `script/lab/rstun-interop-probe.py:332-406` 与 `docs/interop-matrix.md:416-460`；文档 `auth.md:18-48` | RFC 5389 §10.2.2；RFC 8489 §9.2.4 | 未认证 401、缺属性 400、值错 401、过期 438 均有测试；401/438 的 `PASSWORD-ALGORITHMS` 符合 8489 要求（但无 nonce cookie 位，见下） |
| 长期 key 派生 `MD5(username:realm:password)` / `SHA256(...)`，HMAC-SHA1 / HMAC-SHA256，`Length` 调整为到完整性属性末尾 | 已支持 | `src/auth.rs:504-513,873-892,929-957,801-822`；测试 `long_term_keys_and_userhash_follow_the_rfc_definition`（`src/auth.rs:1206`）、`rfc5769_long_term_vector_verifies`（`1255`）、`sha256_algorithm_and_userhash_authenticate`（`src/main.rs:9240`）、`tests_interop::stun_types_signs_a_long_term_request_we_accept_and_can_verify_our_answer`（`src/tests_interop.rs:236`） | RFC 5389 §10.2.2, §15.4；RFC 8489 §9.2.2, §14.5, §14.6 | MD5/SHA256 双向互操作通过；`SHA256` key 派生/摘要与 python hashlib 对照；RFC 5769 §2.4 向量锁校验侧 |
| `USERHASH`（32 字节完整 SHA-256(username:realm)，可替代 USERNAME） | 部分支持（格式/长度/匹配已实现；未做 OpaqueString；USERHASH+MD5 边缘未拒绝） | `src/auth.rs:426-472,578-606,894-905`；测试 `sha256_algorithm_and_userhash_authenticate`（`src/main.rs:9240`）、探针 `rstun-interop-probe.py:378-406`（32 字节 200、16 字节 401）；文档 `auth.md:38-39` | RFC 8489 §14.4（userhash = SHA-256(OpaqueString(username)":"OpaqueString(realm))），§9.2.2/§9.2.4 | 32 字节与截断拒绝符合；哈希未做 OpaqueString（与 SASLprep 同源）；`requested == Some(Md5)` 才拒绝 USERHASH+MD5，若未带 `PASSWORD-ALGORITHM` 而带 `MESSAGE-INTEGRITY` 会走 MD5 接受（`src/auth.rs:466-471,520-538`）——**待验证/边缘** |
| `PASSWORD-ALGORITHM`（0x001D）/ `PASSWORD-ALGORITHMS`（0x8002）：算法协商、401 列出集合、`--auth-require-sha256` | 部分支持（解析请求 `PASSWORD-ALGORITHM`、发送 `PASSWORD-ALGORITHMS`、按算法验证/签名；不解析/校验请求 `PASSWORD-ALGORITHMS`；无 bid-down nonce 位） | `src/auth.rs:442-493,520-538,724-732,963-976`；测试 `password_algorithms_value_lists_the_supported_set`（`src/auth.rs:1589`）、`require_sha256_rejects_md5_credentials`（`src/main.rs:9364`）；协议常量 `src/protocol.rs:118-122`；文档 `auth.md:35-37` | RFC 8489 §9.2.1, §9.2.4, §14.11, §14.12, §18.5 | 默认按 MD5（兼容 coturn）；`--auth-require-sha256` 只列 SHA256；`PASSWORD-ALGORITHMS` 请求侧校验依赖 nonce cookie（未做） |
| nonce cookie / security-feature bits；PASSWORD-ALGORITHMS bit MUST=1；NONCE 不得对同 IP 不同端口复用 | 未实现（刻意不做；但与 RFC 8489 MUST 冲突） | `src/auth.rs:740-783`（`issue_nonce` = `base64url(expiry|HMAC(...[..11]))`，只绑 `client: IpAddr`）；`src/auth.rs:661-673,686-697`（401/438 带 `PASSWORD-ALGORITHMS` 但 nonce 无 `obMatJos2` 前缀）；文档 `protocol.md:159-163`（经查引用 §9.2.3，实际 §9.2/§18.1） | RFC 8489 §9.2（nonce cookie 必须前缀）、§9.2.1（bid-down）、§9.2.4（NONCE 复用规则、带 PASSWORD-ALGORITHMS 必须置位）、§18.1（Bit 0/1） | 文档已登记为非目标；若要宣称 RFC 8489 长期合规须实现；会影响跨客户端防重放/防降级；列为产品口径决策 |
| 缺失必需属性 → 400；值错 → 401（长凭证） | 已支持 | `src/auth.rs:419-433`；测试 `missing_long_term_attributes_are_400_while_wrong_values_are_401`（`src/main.rs:9064`） | RFC 5389 §10.2.2；RFC 8489 §9.2.4 | 行为与两份 RFC 一致 |
| 认证检查顺序（5389：MI 缺→401、缺属性→400、nonce→438、用户→401、MAC→401；8489：用户名→401、MAC→401、nonce→438） | 部分支持（实现顺序：缺属性→400、realm→401、算法/用户→401、nonce→438/401、MAC→401） | `src/auth.rs:426-485`（用户/算法在 nonce 之前；nonce 在 MAC 之前）；注释 `src/auth.rs:451-454` 明写 "unknown user → 401 even when the nonce is stale" | RFC 5389 §10.2.2；RFC 8489 §9.2.4 | 结果状态码在「过期 nonce + 错口令/未知用户」组合下与规范顺序有差；低影响但属逐项核对差异，**待验证/建议记录** |
| 认证成功后的响应完整性：200/420/400 均带请求所用完整性属性；401/438/500 不带（500 登记不签） | 已支持 | `src/main.rs:2369-2378,2548-2560,2482-2497`；测试 `authenticated_420_and_400_are_signed`（`src/main.rs:9184`）、`long_term_401_..._answer_is_signed`（`8828`）；文档 `protocol.md:69,71,167-168` | RFC 5389 §10.2.2；RFC 8489 §9.2.4 | 200/420/400 签名已测；500 未签名是刻意登记；300 未签名是真实缺口（见 300 行）；双完整性属性同时出现边缘见摘要 |
| `PASSWORD-ALGORITHM` 参数忽略（MD5/SHA256 均无参数） | 已支持（参数长度校验后忽略） | `src/auth.rs:21-23,963-976`（length 必须 `4+parameters`） | RFC 8489 §14.11/§14.12, §18.5.1（参数为空） | 当前两个已注册算法无参数，忽略合理 |
| SASLprep（5389）/ OpaqueString·PRECIS（8489）字符串处理 | 未实现（刻意不做，文档明示） | `src/auth.rs:21,398-400`（口令原样）；`src/auth.rs:873-905`（`format!("{username}:{realm}:{password}")` 原样）；文档 `protocol.md:164-166` | RFC 5389 §15.3/§15.4（SASLprep）；RFC 8489 §9.1.1/§9.2.2/§14.3/§14.4/§14.9（OpaqueString/RFC 8265，RFC 8489 已取代 SASLprep） | 非 ASCII 用户名/口令/ realm 可能无法与规范化客户端对齐；文档术语仍写 SASLprep，建议改为 OpaqueString/PRECIS 口径 |
| `ALTERNATE-SERVER` 语义（300 + 同址族 MUST；RFC 8489 可变体 `ALTERNATE-DOMAIN`） | **真实缺口**（300 未认证/未签名/不校址族） | `src/main.rs:2410-2426`（300 在认证之前）；`src/protocol.rs:705-722`（只写 `ERROR-CODE`+`ALTERNATE-SERVER`，不校 family、无签名）；测试 `redirect_wins_over_authentication`（`src/main.rs:9515`）、`alternate_server_answers_every_binding_with_300`（`7593`）；探针输出无 MI；文档 `protocol.md:66,119-128`、`auth.md:46-48,74` | RFC 5389 §15.6（300 MUST only if USERNAME+valid MI；MUST protected with MI）、§11、§15.11（同址族）；RFC 8489 §14.8（USERNAME/USERHASH + valid MI/MI-SHA256；MUST protected）、§10（同址族；TLS/DTLS 且 MI-SHA256 时 `ALTERNATE-DOMAIN`） | 最高优先合规项：至少在同址族、认证门/签名上评估；若维持「不需要凭据的重定向」需明确记录为与 RFC 冲突的产品偏离（当前未列入「刻意不做」） |
| `ALTERNATE-DOMAIN`（0x8003） | 未实现（刻意不做，文档明示只 ip:port） | `src/protocol.rs` 无 0x8003 常量；`is_known_attribute` 未列（但 >0x8000 为 comprehension-optional 会被忽略，`src/protocol.rs:406-408`）；文档 `protocol.md:170` | RFC 8489 §14.16, §10 | 仅影响 TLS/DTLS 重定向或域名验证；STUN 目前无 TLS/DTLS 监听，低优先 |
| 不支持的 method 的请求（除 Binding 外） | 待验证（代码固定回 400；RFC §7.3/§6.3 把它列为 basic check 错误并「silently discarded」） | `src/main.rs:2393-2408`（回 method-specific 400）；测试 `non_binding_request_gets_bad_request`（`src/main.rs:5252`）、`unknown_attributes_only_apply_to_binding_requests`（`6144`）；文档 `protocol.md:25` 引「RFC 5389 §7.3.1」 | RFC 5389 §7.3（"method value is a supported method … If any errors are detected, the message is silently discarded"）；RFC 8489 §6.3 同 | 需确认项目是否有意选择 400（TURN 场景/互操作需要）还是文档引错章节；归类为待验证而非直接判缺口 |
| TCP 分帧（单连接多请求/流水/半帧）、UDP/TCP 基本服务 | 部分支持（分帧/流水/重复请求已支持；TCP 需显式 `--tcp`，默认只 UDP） | `src/main.rs:3331-3466,3468-3484`；测试 `tcp_binding_request_gets_its_own_address_back`（`src/main.rs:5202` 含两请求一次写）；`TCP_READ_TIMEOUT=30s`（`src/main.rs:116-117`）；`--tcp` 开关 `src/main.rs:202-204`，bind `src/main.rs:1063-1092`；测试 `alt_listen_without_tcp_binds_udp_only`（`5919`） | RFC 5389 §7.2.2, §13（MUST support UDP and TCP）；RFC 8489 §6.2.2, §12（MUST UDP and TCP） | 二进制能支持 TCP 但默认不带 `--tcp`；若把「支持」定义成默认部署合规则需评估默认值；读超时/畸形关闭属实现策略 |
| RFC 3489 后向兼容（无 magic cookie 的请求） | 未实现（RFC SHOULD 偏离；当前定位明确选择不做，低优先） | `src/protocol.rs:294-310`（cookie 不匹配 `BadCookie`）、测试 `malformed_messages_are_rejected`（`1497` 含 `bad_cookie`）；`--mapped-address` 只影响响应属性（`src/main.rs:206-209`, `protocol.md:94-98`） | RFC 5389 §12.2, §13（SHOULD）；RFC 8489 §12（引用 §11 的 SHOULD）；RFC 8489 §11（另规定 DTLS 上无 cookie 请求 MUST 回 500） | 文档「for RFC 3489-era clients」措辞容易让人以为经典客户端可用；实际缺 cookie 的 RFC 3489 请求被丢弃。属低优先 SHOULD 偏离，本项目选择不做 |
| `SOFTWARE` 可配置（§16.1.2 SHOULD） | 部分支持（有 SOFTWARE，不可配置） | `src/main.rs:1763,2341-2360`；无 CLI 开关（`src/main.rs:150-230` 参数区）；测试 `software_is_dropped_only_for_small_redirect_probes`（`src/main.rs:6774`） | RFC 5389 §16.1.2；RFC 8489 §16.1.2 | SHOULD 级小项；可选加 `--software`/关闭开关 |
| 属性长度上限：USERNAME <513B(5389)/<509B(8489, 可解析 763)、REALM <128 字符、NONCE <128、SOFTWARE <128、reason <128 | 待验证（源码未见过长校验；NONCE 解码固定 16 字节→超长自然 401，USERNAME/REALM 原样比较；reason 固定短文案） | `src/auth.rs:392-400,426-440,578-606`（无长度检查）；`src/auth.rs:746-767`（nonce 固定解码）；`src/protocol.rs:688-693`（reason 内部常量）；协议常量未定义上限 | RFC 5389 §15.3/§15.7/§15.8/§15.10/§15.6；RFC 8489 §14.3/§14.9/§14.10/§14.14/§14.8 | 超限属性会被接受；属稳健性/合规小项，建议确认是否需显式拒绝/截断 |
| RFC 8489 Appendix B.1 标准测试向量（MESSAGE-INTEGRITY-SHA256 + USERHASH） | 待验证（未找到该向量测试） | 仓库检索无 `obMatJos2` / Appendix B.1 字节；现有测试：`long_term_keys_and_userhash_follow_the_rfc_definition`（`src/auth.rs:1206`）、`sha256_algorithm_and_userhash_authenticate`（`src/main.rs:9240`）、`tests_interop::stun_types_signs...`（`src/tests_interop.rs:236`），以及 `auth` 互操作探针（`docs/interop-matrix.md:416-460`） | RFC 8489 Appendix B.1 | 关键算法有独立实现交叉验证，但缺官方逐字节向量；建议补测试并记录为测试缺口 |
| 反射/DoS 防护（源地址伪造、放大比） | 已支持（可选、默认关闭；开启含每源/全局限速、在途上限、反射防护、allow/deny） | `src/limit.rs:53-123`（默认 `min_request=20`, `ratio=2.0`, `REFLECT_ALLOWANCE=32`）；`src/main.rs:2738-2858`；测试 `reflect_defaults_let_a_real_rfc5780_probe_through`（`src/main.rs:6687`）、`the_guard_actually_rejects_a_padded_redirect_probe`（`6859`）、`reflection_guard_drops_when_even_a_400_would_amplify`（`6985`）；文档 `rate-limit.md:70-139` | RFC 5389 §16.1.2；RFC 8489 §16.1.2；RFC 5780 §10 | 默认关闭时 20 字节普通 Binding 仍 2.6×-3.8× 放大（文档已登记，靠限速兜底）；开启后有实际字节断言 |
| ICE 属性容忍（PRIORITY/USE-CANDIDATE/ICE-CONTROLLED/CONTROLLING 不触发 420） | 已支持 | `src/protocol.rs:124-136,436-463`；测试 `ice_and_auth_attributes_still_get_a_binding_response`（`src/main.rs:6183`）；文档 `protocol.md:60,86` | RFC 8445（usage 层，非 RFC 5389 强制）；RFC 5389 §7.3.1 unknown-required 规则 | 已作为兼容属性；开鉴权后无凭据 ICE 会 401（文档 `auth.md:70-71`）——行为已登记 |
| DNS 发现（STUN URI RFC 7064 / SRV `_stun._udp`）与 STUN over TLS/DTLS（RFC 5389 §13/§8489 §12 MAY） | 待验证 / 不支持（部署层或未列入范围；TURN 另有 `turns:`/DTLS） | 仓库无 STUN 专属 TLS/DTLS listener（只有 TURN `--turn-tls-listen`/`--turn-dtls-listen`）；无 SRV/URI 文档（`docs/book/src/SUMMARY.md` 章节）；`src/main.rs` 只有 `--turn-tls-listen`/`--turn-dtls-listen` | RFC 5389 §9, §13（TLS MAY）；RFC 8489 §8, §8.1, §6.2.3, §12（TLS/DTLS MAY）；RFC 7064 | 均为 MAY/部署层；若仅做 STUN UDP/TCP 则不是缺口；记录边界避免误计 |
| 基础服务器 SHOULD NOT 使用鉴权/ALTERNATE-SERVER（默认路径） | 已支持（默认全部关闭；仅显式 flag 开启） | `src/main.rs:150-230`（默认 `auth=None`, `alternate_server=None`）；`ServerContext::default` `src/main.rs:765-789`；测试 `auth_off_keeps_the_integrity_cluster_ignored`（`src/main.rs:8789`）、`plain_response_bytes_are_frozen`（`src/protocol.rs:1214`） | RFC 5389 §13；RFC 8489 §12 | 默认行为符合基础 STUN server 定位 |

---

## RFC 5780 对照表

| 条款/属性/行为 | 状态 | 仓库证据 | 外部依据 | 影响/建议 |
| --- | --- | --- | --- | --- |
| 四地址布局（两个 IP × 两个端口）；一个地址一个 socket，不依赖 `IP_PKTINFO` | 已支持 | `src/rfc5780.rs:30-198`（`Plan`、`sockets()`、`changed()`、`other_of()`）；`src/main.rs:1059-1107`（`bind` 绑定四 UDP）；文档 `nat-discovery.md:9-14,60-84`；测试 `the_four_sockets_are_the_two_ips_on_the_two_ports`（`src/rfc5780.rs:323`）、`rfc5780_answers_with_origin_and_other_address`（`src/main.rs:5321`） | RFC 5780 §3, §6, §7.1 | 设计贴合 RFC；wildcard 拒绝启动（`nat-discovery.md:37-47`, `src/rfc5780.rs:68-118`，测试 `src/main.rs:7871`） |
| `--alt-listen`/`--alt-port` 参数校验（具体 IP、同族、不同 IP/端口） | 已支持 | `src/rfc5780.rs:62-118`；`src/main.rs:1006-1039`；测试 `cli_validation_refuses_what_rfc5780_cannot_serve`（`src/rfc5780.rs:470`）、`alt_listen_without_any_ipv4_listen_is_refused`（`src/main.rs:7947`）、`alt_port_without_alt_listen_is_refused`（`7982`） | RFC 5780 §6（两独立公网 IP）、§7.2/§7.4 | 比 RFC 更早拒绝不可服务配置，符合「不静默降级」 |
| `CHANGE-REQUEST`（0x0003）4 字节标志 A=0x04 换 IP、B=0x02 换端口；四 socket 的 4 种翻转，按来源 `local` 对称 | 已支持 | `src/protocol.rs:161-163,544-554`（`CHANGE_IP=0x04`,`CHANGE_PORT=0x02`，忽略未知位/错长度）；`src/rfc5780.rs:173-198`；`src/main.rs:2580-2617`；测试 `rfc5780_change_port_answers_from_the_other_port`（`5343`）、`rfc5780_change_ip_answers_from_the_other_ip`（`5369`）、`rfc5780_change_both_answers_from_the_diagonal_socket`（`5394`）、`rfc5780_entering_on_the_other_address_still_reports_a_useful_pair`（`5419`）、`primary_socket_serves_all_three_change_request_combinations`（`5585`）、`change_request_decodes_the_two_flag_bits`（`src/protocol.rs:1873`） | RFC 5780 §6 Table 1, §7.2 | 四条 change 路径 + 对角入口 + 回包真实源地址均有单测/互操作（`docs/interop-matrix.md:81-145,147-202`）；coturn `stunclient` 3 响应 exit=0 |
| **无第二地址/非 plan socket 上收到 `CHANGE-REQUEST` 应回 420** | **真实缺口** | `src/main.rs:2595-2598`（`filter(any).and_then(changed_socket).unwrap_or(local)` 回 200）；`docs/book/src/protocol.md:16,18` 与 `docs/book/src/nat-discovery.md:31-33` 引用 §5 说「忽略」；本次探针无 alt-listen 时 `CHANGE-REQUEST 0x04` 得到 `0x0101` | RFC 5780 §6（无法提供同端口双地址时 MUST NOT include OTHER-ADDRESS，且对带 CHANGE-REQUEST 的请求 **MUST respond 420**）；§5 是对客户端「MUST be prepared to receive 420」 | 客户端会误判「服务器支持 change 并正常应答」；修复只需在无 plan socket 且请求带有效 CHANGE-REQUEST 时回 420（注意与既有忽略测试/文档口径同步） |
| **Binding Response 必须同时含 MAPPED-ADDRESS 与 XOR-MAPPED-ADDRESS** | **真实缺口** | `src/protocol.rs:594-643`（`MAPPED-ADDRESS` 仅 `if response.mapped_address`）；`src/main.rs:2548-2554`（`mapped_address: context.mapped_address` 仅 `--mapped-address` 开启）；本次探针 `--alt-listen` 响应仅 `0x0020/0x802b/0x802c/0x8022`；文档 `protocol.md:13-15,96-98`、`nat-discovery.md:58` 却标 RFC 5780「全量」 | RFC 5780 §6.1（"The server MUST include both MAPPED-ADDRESS and XOR-MAPPED-ADDRESS in its Response."） | 严格 RFC 5780 客户端会因缺 MAPPED-ADDRESS 判不合规；可在 RFC 5780 模式下无条件加 MAPPED-ADDRESS（注意字节冻结只影响未开 5780 的默认路径） |
| `RESPONSE-ORIGIN`（0x802b，明文地址布局，服务器实际发送源地址） | 已支持 | `src/protocol.rs:611-618,979-1010`；`src/main.rs:879-904`（`addresses()`）；测试 `rfc5780_answers_with_origin_and_other_address`（`5321`）、`rfc5780_attributes_decode_with_the_reference_codec`（`src/protocol.rs:2063`）；互操作 pion/webrtc（`docs/interop-matrix.md:147-202`） | RFC 5780 §6.1, §7.3 | 符合；联邦模式由目标成员 socket 填自己本地地址（文档 `nat-discovery.md:154-160`，测试 `src/main.rs:9747`） |
| `OTHER-ADDRESS`（0x802c，相对该 socket「换 IP+换端口」；无第二 IP 不得发） | 已支持（四 socket/联邦；无 plan socket 不发） | `src/protocol.rs:619-623`；`src/main.rs:879-904`（非 plan socket 返回 `None`），测试 `wildcard_v6_listen_stays_plain_when_rfc5780_is_on`（`5748`）、`plain_v4_listen_answers_plain_binding_only`（`5701`） | RFC 5780 §6.1, §7.4 | 四 socket 正确；普通额外地址明确不带（文档 `nat-discovery.md:31-35`） |
| 多地址 / `--listen-v6` 共存时的普通 socket 行为 | 部分支持（按文档「普通 Binding、忽略 CHANGE-REQUEST」；与 §6 的 420 要求存在前述偏差） | `src/main.rs:879-904,2589-2598`；测试 `plain_v4_listen_answers_plain_binding_only`（`5701`）、`wildcard_v6_listen_stays_plain_when_rfc5780_is_on`（`5748`）；文档 `nat-discovery.md:31-35,49-58` | RFC 5780 §6（无 alternate 时 420）；§7.4 | 额外地址作为普通 STUN 可接受，但「带 CHANGE-REQUEST 回 200」同第 4 行缺口 |
| `RESPONSE-PORT`（0x0027）：响应发往请求源 IP + 指定目的端口，源 IP/端口不变；任意 0-65535 端口 | 已支持 | `src/protocol.rs:497-528`（只取前 2 字节，错值/短值容忍）；`src/main.rs:2599-2605`；测试 `udp_response_port_delivers_to_the_named_port`（`6302`）、`response_port_is_a_destination_port_even_when_nothing_listens`（`6344`，含 0 与 65535）；互操作 P5/W5（`docs/interop-matrix.md:147-202`） | RFC 5780 §6.1, §7.5 | 目的端口语义与「无需已绑定」正确；RFC 原文「0-65536」按 16 位字段实际为 0-65535 |
| `RESPONSE-PORT` + `PADDING` 同现 → `400 Bad Request` | 部分支持（默认路径回 400；开启 `--reflect-ratio`/`--reflect-min-request` 反射防护时可能按「拒绝不许放大」降级为静默丢弃） | `src/main.rs:2503-2528`（决定路径固定 400）；`src/main.rs:2777-2781,2861-2895`（反射防护先判，40B 400 若超过严格 `request×ratio` 则 drop）；测试 `udp_response_port_with_padding_gets_a_400`（`6381`）、`padding_plus_response_port_refusal_goes_through_the_guard`（`7009`）；文档 `nat-discovery.md:88-90`, `rate-limit.md:104-107` | RFC 5780 §6.1（MUST return 400）、§7.5（MUST NOT process）、§10 | 无防护时符合；启用可选防护时偏离 MUST 400（文档已解释拒绝不放大）；建议在合规表注明条件 |
| `PADDING`（0x0026）：响应回显同长度（不超过请求）、可单独使用、与 `RESPONSE-PORT` 互斥 | 部分支持（回显**有意偏离** §6 的 MTU SHOULD；长度/放大安全已保证） | `src/protocol.rs:490-495,628-640`（`room` 截断保证 16 位长度与不放大）；`src/main.rs:2503-2528,2548-2555`；测试 `udp_padding_is_echoed_back_with_the_same_length`（`6278`，128B 回显）；互操作 P4/W4（`docs/interop-matrix.md:147-202`）；文档 `nat-discovery.md:86-100` | RFC 5780 §6.1（response SHOULD 取出接口 MTU 向上对齐 4 字节）, §7.6（PADDING 自由填充、上限 64K） | 文档明确说明「回显请求长度」的取舍；客户端做 MTU 探测精度略低，但无放大且确定性好；按「有意偏离」记录 |
| `PADDING` 上限与内存安全（不得长于 64K；服务器不按长度分配超过 datagram） | 已支持 | `src/main.rs:109-113`（`UDP_RECV_BUFFER=65535`）；`src/protocol.rs:628-640`（按 u16 上限截断）；`docs/rate-limit.md:70-139` | RFC 5780 §7.6, §10 | 读缓冲为最大 UDP 载荷；无超长分配路径 |
| TCP 上的 RFC 5780：映射测试与 `OTHER-ADDRESS` 可达性 | **真实缺口** | `src/rfc5780.rs:141-152`（`tcp_listeners()` 只 `ip1:p1`/`ip2:p1`；注释称「RFC 5780 only defines behaviour discovery over UDP」）；`src/main.rs:1069-1071,2612-2616`（TCP 仍发 `OTHER-ADDRESS=other_of(local)`）；测试 `tcp_ignores_change_request_and_answers_on_the_same_connection`（`5952` 断言 `127.0.0.2:3479`）；本次探针 TCP 响应 `OTHER-ADDRESS=127.0.0.2:34969`，TCP 连接被拒 | RFC 5780 §3.1（映射行为测试适用于 UDP、TCP、TCP/TLS）、§6（为 UDP/TCP/TCP-TLS 分配双 IP 同端口对；TCP 与 TCP/TLS 端口不同）、§7.3/§7.4 | 要么在 TCP 绑定四 socket 并通告可达地址，要么 TCP Binding 不发 5780 属性/明确只支持 UDP 映射（当前发不可达地址最易误导）；同时修正文档「RFC 5780 只走 UDP」表述 |
| `CHANGE-REQUEST`、`RESPONSE-PORT` 在 TCP 上忽略，响应沿原连接返回 | 已支持（符合 UDP-only 变更语义；文档明示） | `src/main.rs:2530-2533,2587-2588`；测试 `tcp_ignores_change_request_and_answers_on_the_same_connection`（`5952`）、`response_port_is_udp_only`（`6411`）；文档 `protocol.md:32-35`、`nat-discovery.md:171` | RFC 5780 §3/§3.2（过滤测试仅 UDP）；§7.2/§7.5 均为 UDP 语义 | 忽略本身合理（TCP 不能换源/不能另开连接）；问题在「仍宣告 5780 属性」的上一行 |
| `ALTERNATE-SERVER` 不得与 RFC 5780 其他属性混发 | 已支持（配置 `--alternate-server` 时只回 300：`ERROR-CODE`+`ALTERNATE-SERVER`） | `src/main.rs:2414-2426`；`src/protocol.rs:705-722`；测试 `alternate_server_answers_every_binding_with_300`（`src/main.rs:7593`，含 `CHANGE-REQUEST 0x02` 仍从入口 socket 回 300） | RFC 5780 §6.1（"An ALTERNATE-SERVER attribute MUST NOT be included with any other attribute defined in this specification."） | RFC 5780 属性混用规则符合；但 300 本身的认证问题按 RFC 5389/8489 表为真实缺口 |
| 认证要求在 RFC 5780 处理之前完成 | 已支持 | `src/main.rs:2438-2502`（认证 → 420 → PADDING/RESPONSE-PORT → response_route）；测试 `auth_makes_the_reflection_estimate_cover_the_401`（`9152`）、`authenticated_420_and_400_are_signed`（`9184`） | RFC 5780 §6.1（"After performing all authentication and verification steps…"） | 顺序符合；401/438 不响应 `RESPONSE-PORT`（文档 `auth.md:62-66`） |
| 放大与反射安全（`PADDING` 内存、`RESPONSE-PORT`/`CHANGE-REQUEST` 伪造源反射） | 已支持（可选、默认关闭；开启有字节级放大比/最小请求/限速/在途上限） | `src/limit.rs:53-123`；`src/main.rs:2738-2858`；`script/lab/rstun-abuse.sh`（`reflect`/`reflect-reject` 组，`script/lab/README.md:63-84` 相关段落）；文档 `rate-limit.md:70-139`；测试 `src/main.rs:6687,6735,6859,6985,7009,7098,7139` | RFC 5780 §10；RFC 5389 §16.1.2 | 默认关闭时普通 20B Binding 仍有 2.6×/3.8× 放大（文档登记），开启后 `max(req×2, req+32)` 与 28/40 字节实测断言覆盖；`--allow` 豁免反射防护（文档） |
| 集群 `--alt-peer` 联邦替代单机双 IP | 已支持（有明确约束：仅 UDP+IPv4、有向置换环、成员 `listen IP == cluster-peer IP`、共享显式 `--alt-port`、与 `--alt-listen`/`--cluster-listen` 互斥；对端不可达 500；alt socket 只服务 STUN Binding；联邦 TCP Binding 不带 5780 属性） | `src/rfc5780.rs:201-300`（`FederationPlan`）、`src/rfc5780.rs:572-661`（联邦测试）；`src/main.rs:982-1003,1600-1660`（校验）、`9747`（`federated_rfc5780_ring_answers_all_paths_and_peer_down_is_500`）、`10076,10132,10167`；文档 `nat-discovery.md:125-207`；`docs/interop-matrix.md` 未直接列联邦（lab 脚本 `script/lab/rstun-turn.sh --only rfc5780-federation`/`-ring`，`script/lab/README.md:19-20,52-53`） | RFC 5780 §2.3（实验目标：允许两个节点分担双地址角色）、§6（四地址）；§7.2–§7.5 | 与实验目标一致，覆盖文档写明限制；注意 `--alt-peer` 目前要求集群全员可达 + HELLO v4 校验（非 RFC 要求，属实现约束） |
| RFC 5780 SRV 发现（`_stun-behavior._udp/_tcp`、`_stun-behaviors._tcp`）与端口 5349 | 待验证（服务器侧不发布 DNS；仓库未见 SRV 文档/代码；`--listen` 默认 3478） | `src/main.rs:107-108`（默认 3478）；无 SRV 相关源码/文档；文档 `nat-discovery.md` 未提 SRV | RFC 5780 §5.1, §9.2 | 属部署/客户端发现层；记录为待验证/非缺口，避免误计 |
| `CACHE-TIMEOUT`（0x8027）仅出现在 RFC 5780 §9.1 IANA 清单、正文未定义 | 未实现（忽略；comprehension-optional） | `src/protocol.rs:436-463`（未列 0x8027，但 `>0x8000` 不触发 420）；`src/protocol.rs:406-408,472-483` | RFC 5780 §9.1（仅注册表条目） | 无需实现；记录以免误报为缺属性 |
| 服务端单 IP 不得通过 SRV `stun-behavior` 宣传 | 待验证（无 DNS/SRV 发布能力） | 无相关代码/文档；单机无 `--alt-listen` 时仍可服务普通 Binding（`src/main.rs:971-1014`） | RFC 5780 §6（single IP MUST NOT advertised via SRV） | 部署建议；可写入文档但非协议代码缺口 |

---

## 真实缺口 vs 刻意不做 vs 待验证清单

### 真实缺口（有可复核证据，且与 RFC 的 MUST / SHOULD 不符；非「刻意不做」清单）

1. **300 Try Alternate 认证与完整性违规**：`--alternate-server` 在认证前对任意 Binding 回 300，且不签完整性；RFC 5389 §15.6/§11、RFC 8489 §14.8 要求仅对带有效凭据的请求发送并用 MI/MI-SHA256 保护。RFC 5389 §15.11 与 RFC 8489 §10 还要求 ALTERNATE-SERVER 与请求同址族（当前未校验）。证据：`src/main.rs:2410-2426`、`src/protocol.rs:705-722`、测试 `redirect_wins_over_authentication`（`src/main.rs:9515`）、本次探针 `Case C` 输出无 MI；文档 `protocol.md:66,119-128` / `auth.md:46-48,74` 记录现状但与 RFC 冲突。
2. **RFC 5780 响应缺 MAPPED-ADDRESS**（§6.1 MUST）：`src/protocol.rs:601-610` + `src/main.rs:2548-2554`；本次探针 `Case A` 输出无 `0x0001`；文档 `protocol.md:57-58` 却称 RFC 5780「全量」。
3. **RFC 5780 无第二地址时 CHANGE-REQUEST 回 200 而非 420**（§6 MUST）：`src/main.rs:2595-2598`；本次探针 `Case B` 得到 `0x0101`；文档 `protocol.md:16,18`/`nat-discovery.md:31-33` 引 §5（客户端要求）而非 §6（服务器要求）。
4. **RFC 5780 TCP `OTHER-ADDRESS` 指向未监听端口**（§3.1 映射测试含 TCP、§6 双 IP 同端口对）：`src/rfc5780.rs:141-152`、`src/main.rs:2612-2616`、测试 `tcp_ignores_change_request_and_answers_on_the_same_connection`（`src/main.rs:5952`）；本次探针 `Case D` `ConnectionRefused`；文档/注释 `nat-discovery.md:207`、`rfc5780.rs:143-146` 称 RFC 5780 只走 UDP，与 §3.1 不符。
5. **MI/MI-SHA256 之后属性未按 MUST 忽略**：`src/protocol.rs:472-483`（扫描到末尾）、`src/auth.rs:978-984`（全文取第一）；本次探针 `MI + 0x0033` 回 420（`src/main.rs` 中 `unknown_attributes` 先于后续处理）。违反 RFC 5389 §15.4、RFC 8489 §9。
6. **RFC 8489 §9.1 短期凭据 `MESSAGE-INTEGRITY-SHA256` 未实现；响应完整性属性选择边缘偏差**（范围外补强/口径决策）：`src/auth.rs:387-408`（短期只 HMAC-SHA1）、`src/auth.rs:520-538,801-822`（长凭证双属性时响应带两个）；`README.md:17-19` 范围只声明 §9.2，因此不构成对现有承诺的违约；按 RFC 8489 完整协议属 §9.1 缺失，列 P2 口径决策（若宣称完整 RFC 8489 则升 P1）；双属性响应边缘需与 §9.2.4/§9.1.3 对齐。
7. **RFC 3489 无 magic cookie 共存（SHOULD）未实现**：`src/protocol.rs:294-310` 以 `BadCookie` 拒绝；`--mapped-address` 不处理无 cookie 请求（`protocol.md:94-98` 措辞易误解）。RFC 5389 §12.2/§13 与 RFC 8489 §12 为 SHOULD（RFC 8489 §11 另规定 DTLS 上无 cookie 请求 MUST 回 500）。属低优先 SHOULD 偏离，当前定位选择不做。
8. **SOFTWARE 可配置（SHOULD）未实现**：RFC 5389 §16.1.2 / RFC 8489 §16.1.2；`src/main.rs:1763` 固定 `rstun/<version>`，无 CLI 开关（`src/main.rs:150-230`）；另有防护开启小探针省略 SOFTWARE（已文档化，非本条）。
9. **标准未做但仍记为待验证的规范边缘**（在待验证列详述）：不支持的 method 回 400 vs §7.3 静默丢弃、认证检查顺序、属性长度上限、USERHASH+MD5 未显式拒绝。这些暂不直接定性为「确定缺口」，需要主会话/实现前定口径。

### 未实现（刻意不做，文档已声明）

- 项目范围：ACME/OCSP、租户/数据库/配置文件（`README.md:17-31`）；小规模 STUN/TURN 定位。
- 鉴权状态：无用户数据库、无按 realm 路由、无 nonce 黑名单（`protocol.md:157-158`）。
- RFC 8489 nonce cookie / security-feature bits（`0x80`/`0x40`）与 nonce 只绑 IP 不绑源端口（`protocol.md:159-163`；但注意与 RFC 8489 §9.2/§9.2.4 MUST 冲突，见摘要）。
- SASLprep 不实现（`protocol.md:164-166`、`src/auth.rs:21`；RFC 8489 已改 OpaqueString/PRECIS，文档术语滞后）。
- `500 Server Error` 不签名（`protocol.md:71,167-168`）。
- `FINGERPRINT` 默认不校验（`protocol.md:169`；可选机制，usage 决定）。
- `ALTERNATE-SERVER` 仅 `ip:port` 单目标、不实现 `ALTERNATE-DOMAIN`（`protocol.md:170`、RFC 8489 §14.16；当前无 STUN TLS/DTLS，影响低）。
- `RESPONSE-PORT` 在 TCP 忽略（`protocol.md:171`、`nat-discovery.md:171`）。
- RFC 5780 `PADDING` 响应回显请求长度（有意偏离 §6.1 SHOULD，`nat-discovery.md:94-100`）。
- RFC 5780 联邦限制（UDP+IPv4、有向置换环、成员单 IP 且 `listen IP == cluster-peer IP`、对端不可达 500、alt socket 仅 STUN Binding、联邦 TCP Binding 不带 5780 属性；`nat-discovery.md:125-207`）。
- 抗滥用状态仅进程内存、不做 DPI/长期审计（`rate-limit.md:176-181`）。
- 边界：TURN（RFC 8656 / RFC 6062）与非 STUN 能力不在本审计范围；STUN over TLS/DTLS 属 MAY 且未在范围声明与代码中提供（仅有 TURN `turns:`/DTLS）。

### 待验证（证据不足、仅文档或仅代码走读，需补验证/补测试）

1. **RFC 8489 Appendix B.1 标准字节向量**：仓库未找到该向量的测试（无 `obMatJos2` 等匹配）；现有 `long_term_keys_and_userhash_follow_the_rfc_definition`、`sha256_algorithm_and_userhash_authenticate`、`tests_interop` 与 `auth` 互操作探针覆盖算法但对「官方逐字节向量」仍属**测试缺口**。
2. **不支持的 method 的规范口径**：代码固定回 method-specific `400`（`src/main.rs:2393-2408`, 测试 `5252`），文档引 §7.3.1；而 RFC 5389 §7.3 / RFC 8489 §6.3 将「method value is a supported method」列为 basic check，错误应 silently discarded。需确认是否有意偏离（及是否为了 TURN 互操作），否则属于规范偏差。
3. **认证检查顺序**：实现顺序（realm→算法/用户→nonce→MAC）与 RFC 5389 §10.2.2（nonce→用户→MAC）及 RFC 8489 §9.2.4（用户→MAC→nonce）不完全一致；对「过期 nonce + 错口令/未知用户」返回码可能不同（`src/auth.rs:426-485`）。单测未覆盖该组合；低影响，待确认。
4. **USERHASH + MD5 组合**：RFC 8489 将 USERHASH 与 SHA-256 绑定；实现只在显式 `PASSWORD-ALGORITHM=MD5` 时拒绝（`src/auth.rs:466-471`），未带 `PASSWORD-ALGORITHM` 时 `select_algorithms` 会按 `MESSAGE-INTEGRITY` 选 MD5 并可能接受（`src/auth.rs:520-538`）。无测试覆盖；**待验证**（与 nonce cookie 未实现耦合）。
5. **属性长度上限**（USERNAME `<513`/`<509`、REALM `<128`、NONCE `<128`、SOFTWARE `<128`、reason `<128`）：源码未见过长校验（`src/auth.rs:392-400,426-440,578-606`；`src/protocol.rs:688-693` 为固定短 reason）；是否需拒绝/截断待确认。
6. **`MI-SHA256` 截断值（16/24/28 字节）**：实现要求恰好 32 字节（`src/auth.rs:84-85,929-957`）；RFC 8489 §14.6 允许 usage 明示时截断，默认完整 32 字节。当前未声明任何 usage 允许截断，故按默认 32 合理，但无其他长度测试，记待验证。
7. **`--alternate-server` 同址族/多目标/`ALTERNATE-DOMAIN`**：当前只接受 `SocketAddr` 且只取第一个（`src/main.rs:221-226,1178-1188`），未按请求源族筛选；无相关测试（`src/main.rs:7593,7632,7671` 只测 300 行为和字节估算）；与 TLS/DTLS/域名场景的契约待定。
8. **RFC 5780 SRV 发现与 TCP 行为发现互操作**：仓库无 SRV 文档/代码（`_stun-behavior._udp/_tcp`、`_stun-behaviors._tcp` 未提及）；互操作矩阵的 `stunclient`/pion/webrtc 用例只覆盖 UDP RFC 5780（`docs/interop-matrix.md:81-202`），TCP 映射发现未验证（且现有 TCP `OTHER-ADDRESS` 不可达，见真实缺口 4）。
9. **coturn STUN 侧能力对照（PRD 第 3 层）**：本文件按子任务范围只做 RFC 5389/8489/5780 基准；`docs/interop-matrix.md:81-145` 仅记录 coturn 4.6.1 `turnutils_stunclient` 互操作（RFC 5780 三响应），未做 coturn 配置能力逐项对照，需另行补齐。
10. **测试覆盖形态**：大量行为由 `decide()` 纯函数单测 + `script/lab/` 黑盒验收覆盖；本次未重新运行全量 `cargo test`/lab 脚本，只运行了只读临时探针（见文末输出）。对未重新跑的项目按代码走读标注。

---

## 建议优先级与后续实现候选

> 本节按 PRD 要求给出「建议做 / 可选 / 不建议」及候选任务，不实施任何改动。

### P1（建议做，优先进入后续实现任务）

1. **RFC 5780 合规三连**（改动集中、证据明确）：
   - RFC 5780 模式下响应加 `MAPPED-ADDRESS`（仅影响 `--alt-listen`/联邦路径，不动默认字节冻结路径）。
   - 无第二地址/非 plan socket 上收到 `CHANGE-REQUEST` → 按 §6 回 `420 Unknown Attribute` + `UNKNOWN-ATTRIBUTES`（需同步更新 `protocol.md:16,18`、`nat-discovery.md:31-33` 及既有「忽略」测试）。
   - 统一 TCP 与 RFC 5780：要么按 §3.1/§6 在 TCP 绑四地址并让 `OTHER-ADDRESS` 可达；要么 TCP Binding 不再发送 `OTHER-ADDRESS`/`RESPONSE-ORIGIN`（并修正「RFC 5780 只走 UDP」表述）。
2. **`300 Try Alternate` 认证/完整性合规**：
   - 依 RFC 5389 §15.6/§11/§15.11 与 RFC 8489 §14.8/§10 收敛：只在请求带有效 `USERNAME`/`USERHASH` + 有效 MI/MI-SHA256 后回 300，并用请求的完整性属性签名；`ALTERNATE-SERVER` 同址族；若「无需认证重定向」是明确产品需求，则作为显式偏差登记（当前文档未按 RFC 偏差登记，且测试锁定违例）。
3. **MI 之后属性忽略规则**：
   - `unknown_attributes()` 与认证属性查找在 `MESSAGE-INTEGRITY` 后截断（保留 `FINGERPRINT`、`MI-SHA256` 例外），并补单测（含认证开启时的签名 420/200 对照）。
4. **RFC 8489 短期 `MI-SHA256` 与响应完整性属性（P2 口径决策；若宣称完整 RFC 8489 则升 P1）**：
   - 短期路径按 §9.1.3 支持 `MESSAGE-INTEGRITY-SHA256`（存在则按 SHA-256 校验）；响应只回与请求匹配的一个完整性属性；或明确把「仅 §9.2 长凭证」写进支持矩阵并在文档修正 `auth.md:10-12`。

### P1/P2（产品口径决策，先定「做/不做」）

5. **RFC 8489 nonce cookie / security-feature bits / nonce per IP:port**：
   - 当前在「未实现（有意）」中登记，但与 §9.2、§9.2.4、§18.1 的 MUST 冲突，且 `PASSWORD-ALGORITHMS` 已发送却无 feature bit。建议明确：补齐（nonce cookie 前缀 + 两个 feature bit + IP:port 绑定 + bid-down 校验）或维持并在文档中明确标注「与 RFC 8489 MUST 冲突的已知偏离」。
6. **OpaqueString/PRECIS（RFC 8265）与 SASLprep 术语**：非 ASCII 用户名/口令/ realm 的行为；至少把文档从 SASLprep 更新为 RFC 8489 的 OpaqueString 口径，并说明未实现的影响。

### P2（可选/小项）

7. `--alternate-server` 同址族筛选、多目标/双族、`ALTERNATE-DOMAIN`（可与 P1-2 一并评估）。
8. RFC 5389/8489 属性长度上限校验（USERNAME/REALM/NONCE/SOFTWARE/reason）。
9. `SOFTWARE` 配置开关（§16.1.2 SHOULD）与反射防护下省略策略的文档对齐。
10. 不支持的 method 行为（400 vs 静默丢弃）定口径并修正文档引用章节。
11. RFC 3489 无 cookie 后向兼容（RFC 5389 §12.2/§13、RFC 8489 §12 SHOULD）：低优先且本项目选择不做；至少明确修正 `--mapped-address` 文档措辞（只加属性、不接纳经典客户端）。
12. 补 RFC 8489 Appendix B.1 向量测试、USERHASH+MD5 边缘测试、认证检查顺序测试；lab 补 TCP RFC 5780 映射互操作测试。
13. 文档收敛：把 `protocol.md:57-59` 的「RFC 5389 服务端全行为 / RFC 5780 全量 / RFC 8489 鉴权扩展」改成事实矩阵，并标注本条列出的偏离（300、nonce cookie、SASLprep、PADDING 长度、忽略 CHANGE-REQUEST 行为等）。

### 不建议做（在当前「小规模 STUN/TURN」定位下）

- 不把 TURN（RFC 8656/6062）审计混入本 STUN 差距表（PRD 明确 Out of Scope；`README.md:17-31`）。
- 不做 ACME/OCSP、多租户/数据库/配置文件（`protocol.md:148-156`）。
- 不做 nonce 黑名单/服务端状态化认证（`protocol.md:157-158`）。
- 不为 STUN 增加 TLS/DTLS listener（RFC 5389 §13 / 8489 §12 仅 MAY；TURN `turns:`/DTLS 已另线支持）。
- 不在服务器进程内实现 DNS/SRV 发布（部署层）；不实现 `CACHE-TIMEOUT`（RFC 5780 正文未定义，comprehension-optional）。
- 不按出接口 MTU 精确填充 `PADDING`（既有「有意偏离」的取舍合理，保持回显策略）。
- 不做完整 `ALTERNATE-SERVER` 域名/DNS 解析重定向（除非决定支持 STUN over TLS/DTLS 证书验证）。

---

## 本次只读验证记录（可复现）

### 临时探针（本次运行，不改仓库代码）

脚本位于 `/tmp/opencode/gap_probe.py`（只绑定 `127.0.0.1` / `127.0.0.2` 的高位端口，进程 SIGINT 退出；使用当前树构建的 `target/debug/rstun`）。原始输出：

```text
--- Case A: RFC5780 enabled: MAPPED-ADDRESS present? ---
type=0x0101 len=76 attrs=['0x20', '0x802b', '0x802c', '0x8022']
MAPPED-ADDRESS(0x0001) present: False
XOR-MAPPED-ADDRESS present: True
change-port reply src=('127.0.0.1', 34979) type=0x0101
--- Case B: RFC5780 disabled: CHANGE-REQUEST result (200 vs 420)? ---
type=0x0101 attrs=['0x20', '0x8022']
--- Case C: --alternate-server unauthenticated 300: signed? error? ---
type=0x0111 attrs=['0x9', '0x8023']
has MESSAGE-INTEGRITY(0x0008): False
--- Case D: RFC5780 + --tcp: OTHER-ADDRESS and TCP reachability ---
TCP type=0x0101 attrs=['0x20', '0x802b', '0x802c', '0x8022']
attr 0x802b = 127.0.0.1:34968
attr 0x802c = 127.0.0.2:34969
TCP connect OTHER-ADDRESS failed: ConnectionRefusedError [Errno 111] Connection refused
TCP connect 127.0.0.1:alt_port failed: ConnectionRefusedError [Errno 111] Connection refused
```

`/tmp/opencode/gap_probe2.py`（MI 后未知属性）：

```text
MI-then-unknown-attr: type=0x0111 attrs=['0x9', '0xa'] error=(4, 20)
```

说明：`Case A` 证明 `--alt-listen` 响应缺 `MAPPED-ADDRESS`；`Case B` 证明未开 RFC 5780 时 `CHANGE-REQUEST` 得到 `0x0101`（非 420）；`Case C` 证明 300 未认证/未签名；`Case D` 证明 TCP `OTHER-ADDRESS` 指向未监听 TCP 端口；`gap_probe2` 证明 MI 后未知 comprehension-required 属性触发 420。以上与源码行号及单测名交叉一致。

### 可复核的仓库测试名（按主题）

- 协议编解码/冻结：`protocol::tests::plain_response_bytes_are_frozen`、`protocol::tests::malformed_messages_are_rejected`、`protocol::tests::unknown_attribute_response_is_a_420_with_a_two_byte_per_type_list`、`protocol::tests::change_request_ignores_unknown_bits_and_wrong_lengths`、`protocol::tests::rfc5780_attributes_decode_with_the_reference_codec`。
- RFC 5780：`rfc5780_answers_with_origin_and_other_address`、`rfc5780_change_port_answers_from_the_other_port`、`rfc5780_change_ip_answers_from_the_other_ip`、`rfc5780_change_both_answers_from_the_diagonal_socket`、`rfc5780_entering_on_the_other_address_still_reports_a_useful_pair`、`primary_socket_serves_all_three_change_request_combinations`、`udp_response_port_delivers_to_the_named_port`、`udp_response_port_with_padding_gets_a_400`、`udp_padding_is_echoed_back_with_the_same_length`、`tcp_ignores_change_request_and_answers_on_the_same_connection`、`federated_tcp_binding_omits_rfc5780_attributes_while_udp_keeps_them`、`federated_rfc5780_ring_answers_all_paths_and_peer_down_is_500`（均在 `src/main.rs`）。
- 鉴权/RFC 8489：`auth::tests::long_term_keys_and_userhash_follow_the_rfc_definition`、`auth::tests::rfc5769_long_term_vector_verifies`、`auth::tests::error_responses_carry_the_documented_attributes`、`long_term_401_carries_realm_nonce_and_algorithms_then_the_answer_is_signed`、`expired_nonce_gets_438_with_a_fresh_nonce`、`missing_long_term_attributes_are_400_while_wrong_values_are_401`、`authenticated_420_and_400_are_signed`、`sha256_algorithm_and_userhash_authenticate`、`short_term_answers_400_without_credentials_and_401_for_a_bad_password`、`redirect_wins_over_authentication`、`tests_interop::stun_types_signs_a_long_term_request_we_accept_and_can_verify_our_answer`（`src/tests_interop.rs:236`）。
- 互操作/评测入口：`bash script/lab/rstun-interop.sh probe`、`... auth`、`... coturn`（`docs/interop-matrix.md:343-454`）；`bash script/lab/rstun-turn.sh --only rfc5780-federation`、`... --only rfc5780-federation-ring`（`script/lab/README.md:52-53`）；`bash script/lab/rstun-abuse.sh --only reflect`（`script/lab/README.md:63-84`）。

---

## 来源清单

### RFC（RFC Editor 原文；本次已下载并核对）

- **RFC 5389** — *Session Traversal Utilities for NAT (STUN)*, October 2008. <https://www.rfc-editor.org/rfc/rfc5389.txt>
  - 引用章节：§6（消息结构）、§7（基础流程/§7.2.2 TCP、§7.3–§7.3.4）、§8（FINGERPRINT）、§9（DNS）、§10（§10.1 短期、§10.2 长期）、§11（ALTERNATE-SERVER）、§12（RFC 3489 兼容）、§13（Basic Server Behavior）、§15.1–§15.11（属性）、§16.1.2（SOFTWARE/反射）、§18.2（属性注册表）。
- **RFC 8489** — *Session Traversal Utilities for NAT (STUN)*, February 2020. <https://www.rfc-editor.org/rfc/rfc8489.txt>
  - 引用章节：§5、§6.1、§6.2.2、§6.3–§6.3.4、§7、§8、§9（MI 后属性忽略规则）、§9.1（短凭证 §9.1.1–9.1.3）、§9.2（§9.2.1 bid-down、§9.2.2 HMAC Key、§9.2.3 请求、§9.2.4 服务端接收、§9.2.5 响应）、§10（ALTERNATE-SERVER / ALTERNATE-DOMAIN）、§11、§12、§14.3–§14.16、§16.1.2、§18.1（Security Features Registry：Bit 0 Password algorithms / Bit 1 Username anonymity）、§18.3.2（新属性 0x001C/0x001D/0x001E/0x8002/0x8003）、§18.5（Password Algorithms）、Appendix B.1（SHA256+USERHASH 测试向量）。
- **RFC 5780** — *NAT Behavior Discovery Using Session Traversal Utilities for NAT (STUN)*, May 2010（Experimental）. <https://www.rfc-editor.org/rfc/rfc5780.txt>
  - 引用章节：§2.3（Experimental Goals，双节点分担角色）、§3.1（映射测试 UDP/TCP/TCP-TLS）、§5/§5.1/§5.2、§6/§6.1（服务器行为/响应、MAPPED+XOR、420、Table 1、PADDING 400）、§7.1–§7.6（地址格式、CHANGE-REQUEST、RESPONSE-ORIGIN、OTHER-ADDRESS、RESPONSE-PORT、PADDING）、§9.1（IANA 属性表，含 0x8027 CACHE-TIMEOUT）、§9.2（SRV 名称）、§10（安全考虑）。

### 仓库证据（文件与行号）

- `README.md:17-31`（范围声明）、`64-68`（协议文档入口）。
- `docs/book/src/protocol.md:13-40`（请求→响应表与 TCP 行为）、`55-92`（RFC 子集/错误码/已知属性）、`94-171`（开关/闭环/未实现有意）。
- `docs/book/src/auth.md:10-48`（短期/长期/顺序）、`50-74`（放大面与影响）。
- `docs/book/src/nat-discovery.md:9-100`（四地址/实现要点/PADDING 偏离）、`125-207`（联邦限制/Helm/示例）、`171`（RESPONSE-PORT TCP）。
- `docs/book/src/rate-limit.md:43-54`（判定顺序）、`70-139`（反射防护）、`176-181`（局限明确不做）。
- `docs/interop-matrix.md:81-246`（coturn/pion/webrtc/RFC5769/stun-types）、`343-460`（复现命令、协议闭环、auth）。
- `script/lab/README.md:19-20,52-53,63-84,175-184`（TURN 联邦/抗滥用/判据）。
- `src/protocol.rs:80-206`（常量/类型编码）、`294-483`（解析/已知属性/未知属性/5780 解析）、`594-879`（响应/错误/fingerprint/420 编码）、`881-1010`（编码/XOR/地址）、测试 `1063-2120` 所列。
- `src/auth.rs:1-29`（模块范围/无 SASLprep）、`83-151`（常量/算法）、`361-539`（校验/长短期/算法选择）、`578-606`（用户/USERHASH 查找）、`661-783`（401/438/nonce）、`801-905`（seal/overhead/key/userhash）、`929-984`（integrity/算法/属性）、测试 `1169-1720` 所列。
- `src/main.rs:109-123`（UDP 缓冲/TCP 超时）、`150-230`（CLI 开关）、`765-904`（ServerContext/地址/路由）、`1059-1107`（bind）、`1763-1862`（启动与 context）、`2310-2858`（decide/guard/reflection）、`3264-3484`（TCP 服务）、测试 `5171-10198` 所列。
- `src/rfc5780.rs:30-300`（Plan/FederationPlan）、`323-661`（相关单测）。

### 本次执行命令与输出

- 只读探针：`python3 /tmp/opencode/gap_probe.py`、`python3 /tmp/opencode/gap_probe2.py`（输出全文见「本次只读验证记录」；脚本位于 `/tmp/opencode/`，不在仓库内）。
- 静态检索/核对：`grep -rn` 对 `src/`、`docs/`、`script/lab/`；读取 RFC 文本 `/tmp/opencode/rfcs/rfc5389.txt`、`rfc8489.txt`、`rfc5780.txt`（RFC Editor 下载）。

### 未验证/边界说明

- 未在本次重新运行完整 `cargo test` / `script/lab/rstun-interop.sh` / `rstun-abuse.sh` / `rstun-turn.sh`（只做了静态源码/测试名核对与上述临时探针）；因此「测试名存在」以外的整仓回归结果仍待 CI/任务复核确认。
- 未做 coturn STUN 能力逐项文档对照（PRD 第 3 层）——本文件仅以 RFC 基准为范围；`docs/interop-matrix.md:81-145` 提供 coturn 4.6.1 互操作证据作为背景。
- TURN 侧（RFC 8656/6062）只在边界处引用，未逐项审计。
