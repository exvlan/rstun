# 协议行为

本页是协议的**唯一真源**：请求 → 响应表、RFC 覆盖子集、错误码矩阵、420 的「已知属性」表，
以及默认关闭的协议与运维模式开关（`--mapped-address` / `--rfc3489-compat` / `--no-software-attribute` /
`--check-fingerprint` / `--fingerprint` / `--alternate-server` / `--allow-anonymous-stun` /
`--no-stun` / `--no-udp`）。README 只保留摘要与链接。改行为时先改这里，再跑
`bash script/ci/check-docs.sh`。

> 鉴权见 [鉴权](auth.md)，NAT 行为发现见 [RFC 5780](nat-discovery.md)，
> 限速与反射防护见 [抗滥用](rate-limit.md)，中继见 [TURN](turn.md)，
> 运维面（`/metrics` / 环境变量 / 优雅退出）见 [README](https://github.com/exvlan/rstun/blob/main/README.md#运维面readiness--metrics--env--优雅退出--部署清单)。

| 输入                                                                                                | 输出                                                                                                                                                                                        |
| --------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Binding Request`（method `0x001`，任意 transaction id）                                            | `Binding Success Response`（`0x0101`）+ `XOR-MAPPED-ADDRESS` + `SOFTWARE: rstun/<version>`                                                                                                  |
| 同上，且**启用了 `--no-software-attribute`**                                                         | 成功响应**不带** `SOFTWARE`（其余属性不变；错误响应本就不带，TURN 成功响应仍带 `SOFTWARE`）                                                                                                 |
| 同上，且**启用了 `--fingerprint`**                                                                   | `decide_guarded` 决策路径的所有响应（200/300/400/401/420/438 及反射拒绝 400，以及不支持方法时该 method 自己的 `400` 错误响应）追加 `FINGERPRINT`（`0x8028`）为**最后一个属性**（在 `SOFTWARE`/`PADDING`/`MESSAGE-INTEGRITY` 之后）；`500 Server Error` 与 TURN 响应**不追加** |
| 同上，且**启用了 `--mapped-address`**                                                               | 额外带 `MAPPED-ADDRESS`（`0x0001`，RFC 5389 §15.1 的**非 XOR** 形式），位置紧跟 `XOR-MAPPED-ADDRESS` 之后；**只影响现代响应**，不接受无 magic cookie 的 RFC 3489 客户端（后者用 `--rfc3489-compat`）                  |
| `Binding Request`（现代路径），且**启用了 `--allow-anonymous-stun`** | 无论是否配置凭据或携带伪造/错误凭据属性，均按匿名请求处理：未签名 200 + `XOR-MAPPED-ADDRESS` + `SOFTWARE`（仍受 `--mapped-address` / `--fingerprint` / `--no-software-attribute` / RFC 5780 影响）；不查凭据、不计 auth 计数，不返回 401/438。仅 `--turn` 下可用；TURN 方法仍强制长期凭据 |
| `Binding Request`（现代路径），且**启用了 `--no-stun`** | **无响应**；准入通过后计入 `ignored`（不经 200/300/401/420），准入拒绝仍计 `dropped`。stream（TCP/TLS/DTLS）连接保持打开，后续 TURN 帧照常处理；畸形帧仍按既有错误路径计数。TURN 仅模式，要求 `--turn` |
| `Binding Request`（现代路径），且**启用了 RFC 5780** 并落在**四 socket** 之一                     | 额外带 `MAPPED-ADDRESS`（`0x0001`，RFC 5780 §6.1 要求它与 `XOR-MAPPED-ADDRESS` 同时出现）+ `RESPONSE-ORIGIN`（本响应发出的 `IP:端口`）+ `OTHER-ADDRESS`（另一个 IP + 另一个端口）。其余地址（多 `--listen`、所有 `--listen-v6`）**不带**这些属性。集群 `--alt-peer` 联邦下仅 UDP 的联邦 socket 如此（见下方联邦例外） |
| `Binding Request` + `CHANGE-REQUEST`（仅 UDP，且落在四 socket 之一）                                | 从**被请求的那个 socket** 发出响应（换 IP / 换端口 / 两者），仍带 `XOR-MAPPED-ADDRESS` + `MAPPED-ADDRESS` + `RESPONSE-ORIGIN` + `OTHER-ADDRESS`；UDP 上落在没有第二地址/端口的 socket（未启 `--alt-listen`/联邦，或普通 `--listen`/`--listen-v6`、联邦非环地址）时按 RFC 5780 §6 回 `420` + `UNKNOWN-ATTRIBUTES` 列出 `CHANGE-REQUEST`（0x0003） |
| `Binding Request` + `RESPONSE-PORT`（仅 UDP）                                                       | 响应**发往**「请求的源 IP + `RESPONSE-PORT` 端口」：只改**目的端口**，**源 IP/源端口不变**（仍从收到请求的 socket 发出，`RESPONSE-ORIGIN` 也仍是它）；端口无需已绑定，任意 `0–65535` 都照发 |
| RFC 3489 classic `Binding Request`（无 magic cookie，**仅 `--rfc3489-compat` + 普通明文 UDP**）     | 经典 `Binding Success Response`（`0x0101`）：请求 `bytes[4..8]` 原样复制到响应同位置、`bytes[8..20]` 原样回显，**只带 `MAPPED-ADDRESS`**（不输出 `XOR-MAPPED-ADDRESS`/`SOFTWARE`/`FINGERPRINT`/RFC 5780 属性）。未知必需属性 → 经典 `420` + `UNKNOWN-ATTRIBUTES`（RFC 5389 §12.2：`RESPONSE-ADDRESS` 0x0002 与 `CHANGE-REQUEST` 0x0003 均按未知必需属性处理）；非 Binding → 经典 `<method> Error Response 400`；经典 indication/response 静默丢弃；畸形仍按现有错误路径丢弃计数 |
| 落在**普通监听地址**上的 `Binding Request`（多 `--listen` 里非 primary 的地址、全部 `--listen-v6`） | 普通 5389 响应（`XOR-MAPPED-ADDRESS` + `SOFTWARE`）：**不带** `RESPONSE-ORIGIN`/`OTHER-ADDRESS`；UDP 上的 `CHANGE-REQUEST` 回 `420` + `UNKNOWN-ATTRIBUTES(0x0003)`（TCP 上仍忽略并沿原连接回 200）                                                  |
| `Binding Request`（**配置了凭据**，无完整性属性 / 口令错 / 用户未知 / realm 不符 / nonce 无效）    | `401 Unauthorized`（长期凭据带 `REALM` + `NONCE(35 字符，nonce cookie + payload)` + `PASSWORD-ALGORITHMS`；短期凭据只有 `ERROR-CODE`）；失败响应**不签名**。nonce 无效包含 cookie/安全特性/广告算法列表/源 `IP:port` 不匹配与旧 22 字符格式 |
| 同上，且长期请求带 `PASSWORD-ALGORITHMS` / `PASSWORD-ALGORITHM` 但违反 bid-down 校验（缺任一、列表与服务端广告不一致、算法未知/畸形/不在列表） | `400 Bad Request`（RFC 8489 §9.2.1/§9.2.4；不降级、不返回 401 挑战）                                                                                                             |
| 同上，且 `NONCE` 是本服务签发但已过期（且 MAC 正确）                                                | `438 Stale Nonce` + 新 `NONCE` + `REALM` + `PASSWORD-ALGORITHMS`（RFC 8489 §9.2.4）；过期但 MAC 不符先回 `401`                                                                                  |
| 同上，且凭据有效                                                                                    | 普通 200，只带**一个**完整性属性：短期与请求的完整性属性匹配（`MI-SHA256` 或 `MI`）；长期 legacy（无 `PASSWORD-*`）回 `MESSAGE-INTEGRITY`，显式协商（`PASSWORD-*`）回 `MESSAGE-INTEGRITY-SHA256`；响应不带 `USERNAME` |
| `Binding Request` + `PADDING`（RFC 5780 §7.6）                                                      | 响应**带同样长度**的 `PADDING`（永远不超过请求长度），用于 MTU / 分片探测；`PADDING` 恒为最后一个属性（启用 `--fingerprint` 时 `FINGERPRINT` 追加在其后；鉴权时单一 `MESSAGE-INTEGRITY`/`MESSAGE-INTEGRITY-SHA256` 插入在 `PADDING` 之前；超大 `PADDING` 会为它们预留字节，见下方）                                            |
| `Binding Request` + `RESPONSE-PORT` + `PADDING`                                                     | `400 Bad Request`（RFC 5780 §6："the server MUST return an error response of type 400"；§7.5 `MUST NOT process` 与 §10 `are rejected` 同指这条）                                            |
| `Binding Request` + 未知的 **comprehension-required** 属性（如 `0x0033`）                           | `420 Unknown Attribute`（`0x0111`）+ `ERROR-CODE 420` + `UNKNOWN-ATTRIBUTES`（`0x000A`，每个类型 2 字节，值长度恰为 `2×N`；不足 4 字节的由通用 TLV padding 补齐且**不计入** Length，§15.9） |
| 其它 method 的 **request**（如 TURN `Allocate` `0x003`，且**未开** `--turn`）                                         | 该 method **自己的** `400 Bad Request` 错误响应（`<method> Error Response 400`）。**已登记偏离**：RFC 5389 §7.3 / RFC 8489 §6.3 要求基础检查失败（未知/不支持的 method）静默丢弃；本服务为可观测性与 TURN/`--fingerprint` 一致性**有意返回 400**（旧文档的 §7.3.1 引用有误）。开 `--turn` 时 TURN 方法由 TURN 状态机处理（见「[TURN](turn.md)」）                            |
| `Binding Request` + `FINGERPRINT`（**`--check-fingerprint` 开启**）                                  | 合法 → 普通 200；CRC 不符 → `400`（`--fingerprint-action drop` 时静默丢弃并计数）；**不在末位 → 一律 `400`**。默认关闭：不开开关时 `FINGERPRINT` 照旧被忽略，字节与 `26.410.100` 一致 |
| **任意** `Binding Request`（**默认严格模式**：配置了 `--alternate-server <ip:port>` 且已配置鉴权）            | 只有**通过鉴权**的请求回 `300 Try Alternate` + `ALTERNATE-SERVER`（`0x8023`，明文地址布局），并按 RFC 8489 §9.2.4 的单一完整性属性规则签名（legacy 无 `PASSWORD-*` → `MESSAGE-INTEGRITY`，显式合法协商 → `MESSAGE-INTEGRITY-SHA256`）；目标与请求源**同址族**才发（不同族不发 300，继续普通 Binding）；**重定向优先于 RFC 5780 与 420**（带 `CHANGE-REQUEST`/`RESPONSE-PORT`/未知必需属性也回 300）；未认证请求按鉴权分支回 400/401/438；非 Binding 方法仍是 400 |
| **任意** `Binding Request`（显式 `--alternate-server` + `--alternate-allow-anonymous`）                     | 保留旧行为：鉴权**之前**对所有 Binding 请求回**未签名**的 `300` + `ALTERNATE-SERVER`（仍做同址族筛选；优先于 RFC 5780 与 420）。这是与 RFC 5389 §15.6 / RFC 8489 §14.8 MUST 冲突的**已知偏离**，默认关闭 |
| `Binding Request` 在 `MESSAGE-INTEGRITY` / `MESSAGE-INTEGRITY-SHA256` 之后又带其它属性（见下方「MI 之后属性」） | 按 RFC 5389 §15.4 / RFC 8489 §9 **忽略**这些属性（例外：MI 后的 `MESSAGE-INTEGRITY-SHA256` 与 `FINGERPRINT`；无 MI 时 MI-SHA256 之后只保留 `FINGERPRINT`）——不触发 420、不参与鉴权查找、`PADDING`/`RESPONSE-PORT`/`CHANGE-REQUEST` 也不生效 |
| 内部失败（`send_to` 失败，且错误不属于客户端地址问题）                                              | `500 Server Error`（固定文案、固定 **40 字节**），`io::Error` 细节只进日志；即使开了 `--fingerprint` 也**不追加** `FINGERPRINT` |
| DTLS 会话内无 magic cookie 的**结构合法** STUN 请求（独立 STUN DTLS / TURN DTLS）                    | `500 Server Error`（标准 STUN header：带 magic cookie + 请求 `bytes[8..20]` 的 12 字节 transaction id，method 取自请求；固定 40 字节）。无 cookie indication 静默丢弃；无法识别为 STUN 或畸形报文维持现有错误计数/丢弃路径；`--rfc3489-compat` **绝不**作用于 DTLS。TURN DTLS 上开启 `--no-stun` 时无 cookie **Binding** 请求改为静默并计 `ignored`，无 cookie TURN 方法仍回 500 |
| indication / response                                                                               | 静默丢弃（服务端不是客户端）                                                                                                                                                                |
| 畸形包（短于头部、magic cookie 错、长度不对齐、属性越界）                                            | 丢弃并计数，**不 panic、不打挂监听**（默认路径 cookie 错仍为 `BadCookie` 丢弃；`--rfc3489-compat` 开启时仅普通明文 UDP 上无/错 cookie 的结构合法经典帧走经典路径）                                                                                                                                                        |

- UDP 与 TCP 都是同一套编解码；TCP 按 RFC 5389 §7.2.2 用头部长度分帧，单连接可流水多条请求。
  独立 STUN over TLS（`--stun-tls-listen`）复用同样的流分帧，DTLS（`--stun-dtls-listen`）一
  datagram 一条消息；见「独立 STUN over TLS / DTLS」。
- **TCP 上 `CHANGE-REQUEST` 与 `RESPONSE-PORT` 都被忽略**（回包只能沿原连接返回；RFC 5780 §3.2 的过滤测试只定义在 UDP 上），但 RFC 5780 §3.1 的映射测试可以走 TCP：单实例 `--alt-listen` + `--tcp` 会绑定**四个 TCP listener**（两个 IP × 两个端口），TCP 响应里的 `RESPONSE-ORIGIN` / `OTHER-ADDRESS` 与实际监听地址一致、`OTHER-ADDRESS` 可达。`PADDING` 在 TCP 上照常回声。
- **联邦例外（集群 `--alt-peer`）**：跨实例联邦只支持 **UDP** 行为发现；联邦成员的 TCP Binding
  **不返回** `RESPONSE-ORIGIN` / `OTHER-ADDRESS` / `MAPPED-ADDRESS`（仍然只做普通 RFC 5389 Binding），也不会新增联邦 TCP alt listener。单实例 `--alt-listen` 的四 TCP listener 行为不变。
- **MI 之后属性（RFC 5389 §15.4 / RFC 8489 §9）**：请求里跟在首个 `MESSAGE-INTEGRITY` 之后的属性被忽略
  （仅 `MESSAGE-INTEGRITY-SHA256` 与 `FINGERPRINT` 例外；没有 `MESSAGE-INTEGRITY` 而只有
  `MESSAGE-INTEGRITY-SHA256` 时，其后只保留 `FINGERPRINT`）。因此 `MI + 未知必需属性` 不再 420、
  MI 后伪造的 `USERNAME`/`REALM`/`NONCE`/`PASSWORD-ALGORITHM` 不参与认证、MI 后的
  `PADDING`/`RESPONSE-PORT`/`CHANGE-REQUEST` 不生效；`verify_integrity` 与 `FINGERPRINT` 的原始字节扫描保持不变。
- IPv6 监听地址以 **v6-only** 绑定，可与 `--listen 0.0.0.0:3478` 并存（不会抢占端口）。
- **向后兼容**：不给 `--alt-listen` / `--mapped-address`，且请求不带 `PADDING` 时，响应字节被
  `protocol::tests::plain_response_bytes_are_frozen`（48 字节逐字节断言）冻结，升级不会悄悄改变
  客户端看到的内容。
- **抗滥用默认关闭**：不给 `--rate-limit` 族参数时不建表、不起后台任务、不改任何字节；
  开启后超限请求在 `decide()` **之前**被丢弃（UDP）或关连接（TCP），协议语义不变。
  参数、默认值推导与 NAT 误伤排查见「[抗滥用](rate-limit.md)」。
- 退出：Ctrl-C 与 Unix `SIGTERM`（systemd / `docker stop` 都走 SIGTERM）。SIGTERM 先**优雅
  drain**（停收新包 → 等在途，上限 `--drain-timeout`，默认 5s），再打印
  `received / answered / dropped` 统计并退出 0；开了抗滥用时前面还有一行
  `abuse guard counters`。第二个 SIGTERM 立即退出。详见「[运维面](https://github.com/exvlan/rstun/blob/main/README.md#运维面readiness--metrics--env--优雅退出--部署清单)」。
- 日志只走 stdout/stderr（`tracing`）：`RUST_LOG` 优先，否则 `--verbose` → `debug`，
  默认 `info`。**不写滚动文件**（容器/systemd 自己采集）。

## RFC 支持子集

| RFC | 覆盖 | 说明 |
| --- | --- | --- |
| **RFC 5389** | 服务端全行为 | Binding、`XOR-MAPPED-ADDRESS`、`SOFTWARE`（可用 `--no-software-attribute` 省略）、`MAPPED-ADDRESS`（普通路径可选；RFC 5780 路径必带）、`ERROR-CODE`（300/400/401/420/438/500）、`UNKNOWN-ATTRIBUTES`、`FINGERPRINT`（`--check-fingerprint` 校验请求；`--fingerprint` 在 Binding 响应输出）、`ALTERNATE-SERVER`（`--alternate-server`：默认严格，仅认证请求且签名/同址族）、`MESSAGE-INTEGRITY` 后属性忽略、**鉴权 §10**（短期 / 长期凭据，`--auth-user` / `--realm`，默认关闭）。**登记偏离**：`--alternate-allow-anonymous` 允许匿名未签名 300（§15.6 MUST 要求凭据+MI）；`500` 不签名/不追加 `FINGERPRINT`；不支持的 method **有意回 400**（§7.3 要求基础检查失败静默丢弃）；`FINGERPRINT` 的响应输出/TURN 边界见「协议闭环」 |
| **RFC 3489** | **opt-in**（`--rfc3489-compat`，仅普通明文 UDP） | 无 magic cookie 的经典 Binding：响应复制请求 `bytes[4..8]` 与 `bytes[8..20]` 并只带 `MAPPED-ADDRESS`；未知必需属性经典 `420` + `UNKNOWN-ATTRIBUTES`，非 Binding 经典 `400`，indication/response 丢弃。仅未认证基础 STUN（与鉴权/`--turn`/`--alternate-server` 互斥）；默认关闭，TCP/TLS/DTLS 不适用 |
| **RFC 5780** | 全量（UDP + TCP 映射） | `MAPPED-ADDRESS` + `XOR-MAPPED-ADDRESS`、`CHANGE-REQUEST`（无 plan/非 plan socket 的 UDP 请求回 420）、`RESPONSE-ORIGIN` / `OTHER-ADDRESS`（单实例四 UDP + 四 TCP；`OTHER-ADDRESS` 可达）、`RESPONSE-PORT` / `PADDING`（§3.1 映射可走 TCP，§3.2 过滤测试仅 UDP；集群 `--alt-peer` 联邦仅 UDP、成员各自只绑一个 IP、联邦 TCP 不返回 5780 属性） |
| **RFC 8489** | 鉴权扩展 + DTLS 边缘 | 短期 `MESSAGE-INTEGRITY-SHA256`（§9.1，响应只回与请求匹配的单一完整性属性）；长期 `MESSAGE-INTEGRITY-SHA256` / `PASSWORD-ALGORITHM(S)` 协商 / `USERHASH`（§14.4，32 字节，无 `USERNAME` 的长凭证；**legacy MD5 分支可认证**，显式 MD5 协商仍 401）；长期响应按 §9.2.4 选择单一完整性属性（legacy → `MI`，显式协商 → `MI-SHA256`；`MI-SHA256` 只接受完整 32 字节，不声明截断）；nonce cookie（`obMatJos2` + 24 位安全特性，勘误 6290 位序）与源 `IP:port`/广告算法列表绑定（§9.2/§18.1）；`PASSWORD-ALGORITHMS` bid-down 校验失败 → 400（§9.2.1/§9.2.4）；`PASSWORD-ALGORITHM` 缺省按 MD5 派生（coturn 兼容）；§14 长度边界（`USERNAME` < 509 UTF-8 字节，`REALM`/`NONCE`/`SOFTWARE`/reason phrase < 128 字符；运行期无效值 401、配置启动拒绝）；**§11 DTLS 无 magic cookie 请求 → 500**；§16.1.2「`SOFTWARE` 使用可配置」SHOULD 已由 `--no-software-attribute` 满足（值固定 `rstun/<version>`，无自定义字符串开关）；`MESSAGE-INTEGRITY` 后属性忽略（保留 MI-SHA256 / FINGERPRINT 例外，§9）。**未实现** 完整 RFC 8265 OpaqueString/PRECIS Unicode 规范化（按 UTF-8 字节原样使用，见「未实现（有意）」）；未实现 domain 形式 `ALTERNATE-SERVER` / `ALTERNATE-DOMAIN` |
| **RFC 8445（ICE）** | 属性容忍 | `PRIORITY` / `USE-CANDIDATE` / `ICE-CONTROLLING` / `ICE-CONTROLLED` 不触发 420；**开鉴权后**无凭据的 ICE 探测会收到 401（见「鉴权」） |
| **RFC 7443（ALPN）** | TLS 角色标识 | TURN TLS 通告 `stun.turn`；独立 STUN TLS 通告 `stun.nat-discovery`；匹配则协商、无 ALPN 兼容握手、仅不匹配则握手失败。DTLS 监听不协商 ALPN（`webrtc-dtls 0.12` 限制，专用端口） |

## 错误码矩阵

| 码 | 触发 | 备注 |
| --- | --- | --- |
| `300` | 默认严格模式：已配置 `--alternate-server` 且请求通过鉴权（目标与源同址族） | 带 `ALTERNATE-SERVER` + **单一**完整性属性签名（legacy 请求 → `MI`，显式协商 → `MI-SHA256`）；**不带** `XOR-MAPPED-ADDRESS`；优先于 RFC 5780 与 420；未认证请求回 401/400/438；目标不同址族时不发 300 |
| `400` | 非 Binding 方法（**已知偏离**：RFC 5389 §7.3 / RFC 8489 §6.3 要求基础检查失败静默丢弃，本服务有意回 `<method> Error Response 400`）；`PADDING` + `RESPONSE-PORT`；`FINGERPRINT` 不在末位 / 值不匹配（默认）；**凭据请求缺必需属性**（短期：`USERNAME` 或两种完整性属性；长期：`REALM`/`NONCE`/`USERNAME` 与 `USERHASH` 两者皆缺）；**长期 bid-down 校验失败**（`PASSWORD-*` 缺一、列表与签发 nonce 时广告值不一致、算法未知/畸形/不在列表） | 不带 `UNKNOWN-ATTRIBUTES`；**只表示"消息不完整/协商被篡改"**，值错（身份/MAC/nonce，含超长/非 UTF-8 的 `USERNAME`/`REALM`/`NONCE`）一律 401；400 不签名 |
| `401` | 配置了凭据但请求未通过鉴权（无完整性属性、错口令、未知用户、`USERHASH` 长度≠32、`USERNAME` ≥509 UTF-8 字节或非 UTF-8、`REALM` ≥128 字符或非 UTF-8、`NONCE` ≥128 字符或非 UTF-8、realm 不符、nonce 不是本服务签发的/被篡改/特性或算法列表不符/源端口不符/旧格式、MAC 不符、`--auth-require-sha256` 拒绝 MD5、`USERHASH` + 显式 MD5、`MI-SHA256` 截断长度 16/24/28 字节） | 长期凭据时带 `REALM` + `NONCE(35 字符)` + `PASSWORD-ALGORITHMS`；短期凭据只有 `ERROR-CODE`；失败响应不签名 |
| `420` | 请求带未知 comprehension-required 属性（`MI` 之后的忽略）；或 UDP `CHANGE-REQUEST` 落在没有 alternate 地址/端口的 socket（未启 `--alt-listen`/联邦或普通 socket）；`--rfc3489-compat` 的经典请求按**经典帧**回 420 | 带 `2N` 字节的 `UNKNOWN-ATTRIBUTES`（含 `CHANGE-REQUEST` 0x0003）；**在鉴权之后**（未认证客户端探测不到这张表）；已认证请求的 420 **带单一完整性属性**（`MI` 或 `MI-SHA256`） |
| `438` | nonce 是本服务签发的但已过期（`--nonce-lifetime`；MAC 必须正确，过期且 MAC 错先回 401） | 带新 `NONCE` + `REALM` + `PASSWORD-ALGORITHMS`（RFC 8489 §9.2.4 对 401/438 同样要求）；不签名 |
| `500` | 响应编码不变量被破坏、`send_to` 失败、内部不可恢复错误；**DTLS 已建立会话内的无 magic cookie STUN 请求**（RFC 8489 §11） | 固定文案 `Server Error`，固定 **40 字节**，不泄露 `io::Error`；**不签名**（在 `decide` 之下、identity 已不可得，已登记）；DTLS 项为**标准 header**（带 magic cookie 与请求后 12 字节 transaction id，method 取自请求） |

`--check-fingerprint` / `--fingerprint` / `--no-software-attribute` / `--alternate-server` /
`--rfc3489-compat` / `--allow-anonymous-stun` / `--no-stun` / `--no-udp` 开关**默认关闭**：
不给它们时，任何请求的响应字节与 `26.410.100` 完全一致（`plain_response_bytes_are_frozen` 与 68 组
「旧二进制 vs 新二进制」逐字节对照：17 个请求 × 默认 / `--mapped-address` / `--alt-listen` /
`--check-fingerprint`）。其中三个运维模式开关默认关闭时：`--allow-anonymous-stun` 只改变“配了凭据时
Binding 是否要求认证”的判定，`--no-stun` 只让 Binding 静默（计 `ignored`），`--no-udp` 只影响启动时
是否绑定普通 UDP 监听；三者默认关闭时监听集合、响应字节、指标与环境变量行为均不变。默认
`protocol::parse` 仍以 `BadCookie` 拒绝无/错 magic cookie 请求。

## 420 与「已知属性」表

RFC 5389 §7.3.1 要求：请求里出现**服务端没实现的 comprehension-required 属性**（类型 `< 0x8000`）时，
必须回 `420` 而不是硬着头皮应答。实现里这张「已知属性」表（`protocol::is_known_attribute`）是**判定的唯一依据**，
除了自己实现的属性，还显式收录了两类「理解但不用」的属性：

| 类别           | 属性                                                                                                                                                                           | 为什么不能算未知                                               |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------- |
| 鉴权（默认关） | `USERNAME` `0x0006`、`MESSAGE-INTEGRITY` `0x0008`、`MESSAGE-INTEGRITY-SHA256` `0x001C`、`REALM` `0x0014`、`NONCE` `0x0015`、`PASSWORD-ALGORITHM` `0x001D`、`USERHASH` `0x001E` | RFC 5389 §10.2.2 允许客户端主动带；不开鉴权时必须忽略而不是 420 |
| ICE 连通性检查 | `PRIORITY` `0x0024`、`USE-CANDIDATE` `0x0025`、`ICE-CONTROLLED` `0x8029`、`ICE-CONTROLLING` `0x802A`                                                                           | ICE 的 Binding 请求**标配**这些属性；回 420 等于打死打洞       |

把它们当作未知，会把正常客户端打成 420 —— 这比「少一条合规检查」危险得多。反过来，真的没实现的
（比如 `0x0033`）必须回 420，客户端才知道该换实现。

**经典路径例外（RFC 5389 §12.2）**：`--rfc3489-compat` 的经典请求按对应条款把
`RESPONSE-ADDRESS`（`0x0002`）与 `CHANGE-REQUEST`（`0x0003`）都视为未知必需属性回经典 `420`；
因此即使 `CHANGE-REQUEST` 在上表是「现代已知」的 RFC 5780 属性，也不会被经典路径执行。

`UNKNOWN-ATTRIBUTES` 的值长度**恰为 `2×N`**，不足 4 字节的尾项由通用 TLV padding 补齐
（padding 不计入 Length，**不重复末项** —— RFC 5389 §15.9 没有 RFC 3489 的那条规则）。

## 兼容性开关：`--mapped-address` 与 RFC 5780 必带

`MAPPED-ADDRESS`（`0x0001`）是 `XOR-MAPPED-ADDRESS` 之前的旧形式（RFC 3489），只有很老的客户端读它。
**普通监听路径默认关闭**：开启会让每个响应多 12 字节，对现代客户端毫无意义。开启后属性顺序为
`XOR-MAPPED-ADDRESS` → `MAPPED-ADDRESS` → （RFC 5780 两个）→ `SOFTWARE`（`--no-software-attribute`
时省略）→ `PADDING`（若有）→ `FINGERPRINT`（`--fingerprint` 时，恒为最后一个属性）。
**注意区别**：`--mapped-address` 只是让**现代响应**多带一个旧属性，**不接受**没有 magic cookie 的
RFC 3489 客户端（这类请求仍按 `BadCookie` 丢弃）；需要服务经典客户端请显式开启
`--rfc3489-compat`（下一节）。

**RFC 5780 路径例外**：RFC 5780 §6.1 要求 NAT 行为发现响应同时包含 `MAPPED-ADDRESS` 与
`XOR-MAPPED-ADDRESS`，因此落在有效 RFC 5780 响应路径（四 socket / 联邦 UDP）的成功响应**总是**
同时带 `XOR-MAPPED-ADDRESS` + `MAPPED-ADDRESS`（无论 `--mapped-address` 是否开启）；
普通路径的字节冻结不受影响。

## RFC 3489 经典客户端兼容（`--rfc3489-compat` / `RSTUN_RFC3489_COMPAT`）

**默认关闭**；开启后只在**普通明文 UDP 监听**上接受结构合法的 RFC 3489 请求（无正确 magic
cookie，按经典 128-bit transaction id 解析）。（`RSTUN_RFC3489_COMPAT` 遵循既有 CLI 优先/空值忽略/
switch 拼写规则。）

- **经典成功响应**（Binding Request，method `0x0001`）：`Binding Success Response` 把请求位于
  `magic cookie` 位置的 4 字节（`bytes[4..8]`）**原样复制**到响应同一位置（RFC 5389 §12.2），并
  原样回显请求 `bytes[8..20]`（经典事务 id 剩余 12 字节）；**只带 `MAPPED-ADDRESS`**（非 XOR
  地址布局）。**不输出** `XOR-MAPPED-ADDRESS`、`SOFTWARE`、`FINGERPRINT` 或 RFC 5780 属性：
  `--mapped-address`、`--fingerprint`、`--no-software-attribute` 与 RFC 5780 只作用于现代路径
  （经典响应也不经过响应 `FINGERPRINT` finalize）。
- **经典错误/忽略**：未知 comprehension-required 属性 → 经典帧 `420 Unknown Attribute` +
  `UNKNOWN-ATTRIBUTES`（RFC 5389 §12.2 明确要求把经典客户端可能带的 `RESPONSE-ADDRESS`
  `0x0002` 与 `CHANGE-REQUEST` `0x0003` 都视为未知必需属性；`CHANGE-REQUEST` 在现代已知表中，
  经典路径按属性存在并入列表）；非 Binding 的经典 request → 经典帧 `<method> Error Response 400`；
  经典 indication/response → 静默丢弃；畸形包仍按现有错误路径丢弃并计数（与默认 `BadCookie`
  计数口径一致）。
- **互斥（启动校验，先于绑定）**：经典兼容是**未认证的基础 STUN server 能力**，与任何鉴权配置、
  `--turn` 或 `--alternate-server`（含 `--alternate-allow-anonymous`）组合时**启动失败**并说明
  原因，绝不会绕过已配置的鉴权/重定向。现代非鉴权开关（`--tcp`、限速/反射防护、
  `--no-software-attribute`、`--fingerprint` 等）可共存；`--tcp` 开时经典兼容仍只作用于 UDP。
- **传输边界**：TCP/TLS/DTLS 上无 cookie 请求**不**按 RFC 3489 处理（TCP/TLS 仍按 `BadCookie`
  错误/关连接计数；DTLS 按 RFC 8489 §11 回 500，见下文）。`--rfc3489-compat` 对 DTLS 完全无效。
- **准入与统计**：经典路径在 `serve_udp` 的既有准入/限速/在途计数之内，统计沿用
  `received`/`answered`/`ignored`/`dropped`/`error`；默认关闭时响应字节、监听集合、指标与
  `BadCookie` 行为完全不变。

## 协议闭环：`--check-fingerprint` / `--fingerprint` / `--no-software-attribute` / `--alternate-server`

四个开关都**默认关闭**；关闭时既不二次解析、也不改任何字节（68 组「旧二进制 vs 新二进制」逐字节
对照覆盖 17 个请求 × 默认 / `--mapped-address` / `--alt-listen` / `--check-fingerprint`：普通 Binding、
SOFTWARE、FINGERPRINT、ICE 簇、鉴权簇、420、`PADDING`、`RESPONSE-PORT`、`CHANGE-REQUEST`、
非 Binding 方法）。`--check-fingerprint` 管**请求校验**，`--fingerprint` 管**响应输出**，两者独立
可组合（开启响应输出不会校验请求；开启请求校验不会自动输出响应指纹）。

**`--check-fingerprint`**（RFC 5389 §15.5）

- 只校验**请求**（indication / response 本来就不回）。`FINGERPRINT` 必须**是最后一个属性**、值恰好
  4 字节，且等于 `CRC32(消息中该属性之前的字节) XOR 0x5354554e`。
  CRC 的覆盖范围**包含**「Length 已计入 FINGERPRINT」的头部——这是 §15.5 的原意
  （"this value must be correct and include the CRC attribute as part of the message length"），
  与 RFC 5769 §2.1–§2.3 的标准字节一致。
- 不匹配 → `400`；`--fingerprint-action drop` 时静默丢弃并计入 `fingerprint_rejected`（同时 +1 `dropped`）。
- **结构错误**（`FINGERPRINT` 后面还有属性、或值不是 4 字节）永远 `400`：客户端连消息边界都算错了，
  静默丢弃只会让它以为路径不通。
- TCP 上同样校验；drop 模式下该帧不回包，连接保持（后续帧照常处理）。

**`--fingerprint`**（响应输出，coturn 同名语义）

- 开启后，`decide_guarded` 决策路径的所有成功/错误响应（Binding 的 200、300、400、401、420、438，
  以及反射防护产出的 400；不支持方法时该 method 自己的 `<method> Error Response 400`）在全部
  属性/签名/`PADDING` 完成之后追加 `FINGERPRINT (0x8028)`，保证它是**最后一个属性**：认证响应
  顺序为 `… MESSAGE-INTEGRITY(-SHA256) [PADDING] FINGERPRINT`（符合 RFC 8489 §9 的 MI 后例外；
  认证响应只带一个完整性属性），HMAC 覆盖范围与校验逻辑不变。
- 超大 `PADDING`（接近 `u16::MAX`）时响应编码器会为之后追加的属性预留字节（`--fingerprint` 的
  8 字节，以及认证响应的 `MESSAGE-INTEGRITY`/`MESSAGE-INTEGRITY-SHA256`）：`PADDING` 被 clamp 到
  仍能编码的长度，响应末尾仍带有效 `FINGERPRINT`；反射防护的完整性估算取保守上界（畸形/被篡改的 `PASSWORD-*` 请求实际回未签名 400，估算可高于实发但不会低估），合法认证路径的预留与实发一致。
  `append_fingerprint` 只处理结构合法（长度与头部 `Length` 一致、4 字节对齐、尚无末位
  `FINGERPRINT`）的帧，畸形帧原样返回（不“修复”）。
- CRC 规则与请求侧相同：头部 `Message Length` 先加 8（已计入 FINGERPRINT），CRC 覆盖该属性之前的
  全部字节，`CRC32(...) XOR 0x5354554e`。
- **`500 Server Error` 不追加**：它在 `decide` 之下的编码/发送失败路径产生，保持固定 40 字节
  （`Server Error` 文案）；**TURN 响应不追加**：TURN 状态机自有响应构造，`--fingerprint` 只覆盖
  `decide_guarded` 决策路径（见 [TURN](turn.md)）。
- 反射防护的估算与实发对齐（开启时每个候选响应 +8 字节；鉴权完整性按保守上界，畸形 bid-down 400 未签名可能高估）：28 字节 `--alt-listen` 探针 68+8=76
  仍在默认 `allowed(28)=76` 内；40 字节探针 88+8=96 超过 `allowed(40)=88`，按真实估算拒绝（回调
  `--reflect-ratio` / `--allow` 调整），`rate-limit.md` 有边界表。
- `--check-fingerprint` 与 `--fingerprint` 组合：合法请求指纹 → 200 + 响应指纹；错误/非末位请求
  指纹 → 400（或 drop）且 400 响应同样带响应指纹。

**`--no-software-attribute`**（coturn 4.6.1 同名语义）

- 开启后 STUN Binding **成功**响应省略 `SOFTWARE`（含反射防护小探针路径；优先级高于“小探针省略”
  逻辑）。错误响应本来就不带 `SOFTWARE`，不受影响。
- **只覆盖 STUN Binding**：TURN 成功响应仍按 RFC 8656 §14.10 SHOULD 带 `SOFTWARE`（与 coturn 全局
  隐藏的差异登记为边界）；TURN 语义不变。
- **RFC 8489 §16.1.2 的「`SOFTWARE` 使用可配置」SHOULD 已满足**：本开关让部署方选择是否使用
  `SOFTWARE`；属性值固定为 `rstun/<version>`，**不新增自定义字符串开关**（值 <128 字符约束由
  测试锁定）。
- 默认关闭时 `SOFTWARE` 规则与冻结字节完全不变；可与 `--fingerprint` / `--mapped-address` /
  RFC 5780 组合（顺序：`XOR/MAPPED/ORIGIN/OTHER → SOFTWARE(可省) → PADDING → FINGERPRINT`）。

**`--alternate-server <ip:port>`**（RFC 5389 §15.6/§15.11、RFC 8489 §14.8/§10）

- 可重复，**只取第一个**（其余在启动日志里告警）。
- **默认严格模式**：`--alternate-server` 需要已配置任一鉴权方式（长期 `--realm` + `--auth-secret`
  + 用户，或短期 `--auth-user`/`--auth-pass` + 可选 `--auth-file`），
  未配置时**启动失败**（文案提示补凭据或显式 `--alternate-allow-anonymous`；配置校验先于
  端口绑定）。只有**通过鉴权**的
  Binding 请求会得到 `300 Try Alternate` + `ALTERNATE-SERVER`，响应按 RFC 8489 §9.2.4 的单一
  完整性属性规则签名（legacy 无 `PASSWORD-*` → `MESSAGE-INTEGRITY`，显式合法协商 →
  `MESSAGE-INTEGRITY-SHA256`）；未认证请求按鉴权分支回 400/401/438。
- `ALTERNATE-SERVER` 必须与请求源 **IP 同址族**：目标不同址族时**不发 300**（记 debug 日志），
  继续普通 Binding 处理（不会生成违反 RFC 5389 §15.11 / RFC 8489 §10 的跨族属性）。
- 300 仍优先于 RFC 5780 路由属性与 420（对通过鉴权的请求）：`CHANGE-REQUEST` / `RESPONSE-PORT`
  被忽略，回包始终从收到请求的 socket 发往请求源。非 Binding 方法仍是 400。
- **显式匿名 opt-in**：`--alternate-allow-anonymous`（需配合 `--alternate-server`）保留旧行为：
  鉴权**之前**对所有同址族 Binding 请求回**未签名**的 300。**这是与 RFC 5389 §15.6 /
  RFC 8489 §14.8 MUST（请求须带有效凭据与完整性，响应须受完整性保护）冲突的已知偏离**，
  仅用于兼容无法提供凭据的重定向客户端；默认关闭。
- 响应大小：未签名 IPv4 **56 字节**（20 头 + 24 `ERROR-CODE` + 12 地址），IPv6 68 字节；
  严格模式签名后按单一响应完整性属性再加 24（legacy 请求回 `MESSAGE-INTEGRITY`）或 36（显式
  协商回 `MESSAGE-INTEGRITY-SHA256`）字节；响应固定不含 `SOFTWARE`/`PADDING`。反射防护对带
  重定向属性的请求估算严格模式 300 时取「签名后的 300」与「401 挑战」的较大者（匿名模式按
  未签名 300）。非重定向请求（20 字节普通 Binding）不在比例规则防护域：严格模式无凭据得
  **108 字节 401（5.40×）**、通过鉴权得 **80 字节（MI）/ 92 字节（MI-SHA256）签名 300**，
  匿名 opt-in 得 **56 字节（2.80×）** —— 与其它「非重定向应答」同属已知放大面，靠每源 IP
  令牌桶兜底（见「反射防护」的边界与已知项）。

**`500 Server Error`**（RFC 5389 §15.6）

- 只在「请求已解析、原本要回包，但发送/编码失败」时出现：`server_error_for` 对
  `ConnectionRefused` / `NetworkUnreachable` / `AddrNotAvailable` **不映射**（那是客户端地址问题，
  回 500 既不准也没用），其余错误映射为 500。
- 固定 `Server Error` 文案、固定 **40 字节**（20 头 + 20 `ERROR-CODE`）；`io::Error` 只进 `warn` 日志。
  `RESPONSE-PORT 0` 触发 500 时最大 `40/28 ≈ 1.43×`，仍低于既有普通 Binding `2.60×` 基线。
- 发送 500 本身失败时只记 `debug`，不会重试成环。
- UDP 的 `send_to` 失败会回 500；TCP 上「写失败」意味着连接已不可用（没有可回包的信道），
  只有**编码不变量**失败才会在同一条连接上回 500。
- **DTLS 无 magic cookie 请求（RFC 8489 §11）**：独立 STUN DTLS（`--stun-dtls-listen`）与 TURN
  DTLS（`--turn-dtls-listen`）在**已建立的 DTLS 会话**内收到无 magic cookie、header 结构合法且
  class 为 Request 的 STUN 报文时，返回标准 header 的 `500 Server Error`（带 magic cookie、请求
  `bytes[8..20]` 的 transaction id，method 取自请求；固定 40 字节）；无 cookie 的 indication
  静默丢弃（计数 `ignored`）；无法识别为 STUN 或畸形报文维持现有错误计数/丢弃路径。
  `parse` 本身仍拒绝 `BadCookie`；正常带 Cookie 的请求/鉴权/TURN 语义与默认响应对字节不变。
  `--rfc3489-compat` 不适用于 DTLS（即使打开，DTLS 无 cookie 请求仍回本项 500）。

**鉴权相关属性长度/UTF-8 边界（RFC 8489 §14）**

- `USERNAME` 必须**少于 509 UTF-8 字节**；`REALM` / `NONCE` / `SOFTWARE` / reason phrase 必须
  **少于 128 字符**。实现仍能解析帧到最大属性长度，但在认证判定中把越界或非 UTF-8 的值按
  **值错误**处理（`401`，不是 400/420/丢弃），保留既有缺失→400、nonce 无效→401、bid-down→400、
  MAC→401、过期→438 的判定顺序。
- 启动配置校验：`--realm` 非空且 <128 字符；`--auth-user` / `--auth-file` 的每个用户名
  <509 UTF-8 字节；违反则**启动失败**并给出明确错误，不静默截断。
- 服务端生成的 `SOFTWARE` 与 `ERROR-CODE` reason 文案满足 <128 字符（测试锁定）。
  `USERHASH` 长度固定 32 字节；`MESSAGE-INTEGRITY-SHA256` 只接受完整 32 字节（本服务未声明允许
  截断，16/24/28 字节一律 401）。详见[鉴权](auth.md)。

## 独立 STUN over TLS / DTLS（`--stun-tls-listen` / `--stun-dtls-listen`）

独立于 TURN 的 STUN 加密监听：**不需要 `--turn`，也不需要配置鉴权**（匿名 Binding 可用；配置了
凭据时走下方同一套鉴权路径）。

```bash
# 独立 STUN over TLS（TCP 流分帧，ALPN stun.nat-discovery）
rstun server --listen 0.0.0.0:3478 \
  --stun-tls-listen 0.0.0.0:5349 --stun-dtls-listen 0.0.0.0:5349 \
  --tls-cert /etc/rstun/cert.pem --tls-key /etc/rstun/key.pem
```

- **flags 与 feature**：`--stun-tls-listen <ADDR>` / `--stun-dtls-listen <ADDR>` 均可重复。分别需要
  `tls` / `dtls` 构建 feature；lean（或 `tls` 构建给 DTLS flag）会**启动失败**并指出
  `` `tls` ``/`` `dtls` `` feature 与 `--features tls,dtls`，绝不静默降级为明文。环境变量映射
  `RSTUN_STUN_TLS_LISTEN` / `RSTUN_STUN_DTLS_LISTEN`（逗号分隔列表、CLI 优先、空值忽略、非法值启动失败）。
- **材料与热加载**：四类安全监听（`--turn-tls-listen` / `--turn-dtls-listen` / `--stun-tls-listen` /
  `--stun-dtls-listen`）共享 `--tls-cert` + `--tls-key` 成对材料与 `--tls-cert-poll`（无任一安全监听
  时给 materials/poll 仍启动失败）。启动时解析失败/半对 → 启动失败（不降级明文）。`SIGHUP` 与
  `--tls-cert-poll` 轮询对新监听同样生效：新连接用新材料、已建立会话保持旧材料；失败保留旧材料。
  DTLS 的 PKCS#8 / ECDSA P-256 或 Ed25519 规则**仅当本次启动配置了任一 DTLS 监听**
  （TURN 或 STUN）时应用；仅 TLS 监听仍接受 RSA。
- **传输与分帧**：TLS 监听使用 STUN 流分帧（RFC 8489 §6.2.2/§7.2.2，4 字节前缀 + 头部长度）；
  DTLS 监听使用 DTLS 1.2 datagram 分帧（**一个 datagram = 一个 STUN 消息**）。
- **只做 STUN Binding 决策**：两条新监听都复用 `decide_guarded`：鉴权（短期/长期/401/438/bid-down）、
  300 严格/匿名、FINGERPRINT 校验/输出、`SOFTWARE` 开关、`MAPPED-ADDRESS`、420/400/500 等与
  现有 STUN 路径一致；请求计数沿用 `transport="tcp"`（TLS）与 `transport="udp"`（DTLS）口径。
  不提供 TURN 中继方法（即使 `--turn` 开启，TURN 方法在这两个监听上也按既有「不支持方法」路径
  回 `400`），TLS 上不解析 `ChannelData`，DTLS 上不提供 TURN/ChannelData。
- **RFC 5780 边界**：UDP 专用的重定向行为不在新监听上扩展。TLS 上 `CHANGE-REQUEST` /
  `RESPONSE-PORT` 沿用 TCP 语义被忽略并在原连接应答；DTLS 沿用既有 DTLS Binding 回退的决策语义
  （不向其他 UDP socket 发响应），`PADDING` 等通用属性仍按既有规则处理。
- **限速/在途/握手**：TLS 连接占用连接级 `--max-inflight` 槽位并在每帧检查速率桶（超限关闭连接）；
  DTLS 会话占用一个 `--max-inflight` 槽位、每 datagram 检查速率桶；超限拒绝连接/关闭 DTLS 会话；
  TLS/DTLS 握手均为 **5 秒**超时（失败只记 debug 日志，不新增高基数指标）。
- **ALPN（RFC 7443）**：独立 STUN TLS 监听通告 `stun.nat-discovery`；TURN TLS 监听通告
  `stun.turn`。客户端提供匹配 ALPN → 握手协商成功并选中对应标识；客户端**不提供 ALPN** → 保持
  兼容并允许握手（普通 `openssl s_client` / 现有客户端）；客户端仅提供不匹配 ALPN → 握手因
  `no_application_protocol` 失败（不会误协商成另一个角色的协议）。
  **DTLS 不协商 ALPN**：当前 `webrtc-dtls 0.12` 不支持 ALPN 扩展协商；独立 STUN DTLS 与 TURN DTLS
  监听保持专用端口（不按 ALPN 嗅探/复合同端口）；后续依赖升级支持后再补，不修改上游。
- **集群边界**：`--stun-tls-listen` / `--stun-dtls-listen` 不加入 TURN 集群端口集合/ownership 校验
  （`--cluster-listen` 等集群配置可与之共存，
  但集群成员不需要声明它们；端口冲突由 bind 失败启动失败）。
- **观测**：仅配置 STUN 安全监听时新增 `rstun_stun_tls_reload_total{result=ok|failed}` 与
  `rstun_stun_tls_cert_expires_seconds`；`rstun_turn_tls_*` 仅在配置 TURN 安全监听时输出；
  两者都配置时两族都出现且共享同一计数与到期值；默认无安全监听时不出现任何证书指标。
- **默认行为不变**：不带新 flag 时监听集合、响应字节、指标族与 `RSTUN_*` 行为完全不变。

## 未实现（有意）

TURN 侧能做的都已经做了（UDP/TCP/`turns:`/DTLS 中继、REST 临时凭据、带宽配额，见
「[TURN](turn.md)」），**RFC 6062 TCP allocation 双向**也已支持（`--turn-tcp-relay`，默认关：
出站 `Connect` + `ConnectionBind` 与被动 `ConnectionAttempt`）。独立 STUN over TLS/DTLS 监听与
ALPN 角色协商也已支持（见上一节；DTLS ALPN 扩展受 `webrtc-dtls 0.12` 上游限制暂不协商）。
真正缺的是下面这几项，且都是**刻意**不做：

- **ACME / OCSP stapling**：签发与续期交给宿主的 certbot/acme.sh 等工具；本进程不做 ACME。
  证书本身可热加载：原地覆盖 `--tls-cert`/`--tls-key` 后 `kill -HUP`（unix）或等文件轮询
  （默认 30s，`--tls-cert-poll` 可调、`0` = 只认 `SIGHUP`），无需重启
  （详见「[TURN](turn.md)」的部署注意）。
- **多实例共享 allocation**：状态只在归属进程内存里（重启清零，不复制/不持久化）。默认未启用
  集群时，多实例部署靠 LB 一致性哈希/源地址亲和（allocation 建立后，同一 5 元组的后续请求
  必须落到该实例）；启用 `--cluster-listen` 后由静态成员表 + 一致性哈希定归属并跨实例转发
  控制面/数据面，见 [TURN · 多实例](turn.md#多实例--cluster-listen-等)。`--auth-secret` 与
  `--rest-secret` 可以共享（nonce 与 REST 凭据都是无状态的）。
- 鉴权的**服务端状态**部分：没有用户数据库、没有按 realm 路由、没有 nonce 黑名单
  （nonce 无状态，靠 HMAC + 过期时间；要吊销就换 `--auth-secret`）。
- **nonce 绑定**：`NONCE` 为 35 字符 = `obMatJos2` + 4 字符安全特性（`0x000003` → `AAAD`）+ 22
  字符 base64url payload（5 字节 expiry + 11 字节 tag）。tag 绑定服务端安全特性、源
  `IP:port`、广告算法列表，因此同一 IP 不同源端口不可互换、配置变更后旧 nonce 失效（401）；
  仍无服务端状态、跨共享 `--auth-secret` 的实例互认。**不做** nonce 黑名单/一次性 nonce（靠短
  `--nonce-lifetime` 缩小窗口）。升级后旧版 22 字符 nonce 一律失效，合规客户端收到 401 自动重试。
- 不做完整的 RFC 8265 `OpaqueString`/PRECIS Unicode 规范化：RFC 8489 的口径已从 SASLprep 改为
  OpaqueString，本实现当前按 UTF-8 字节原样使用 `--auth-user`/`--auth-pass`/`--auth-file` 与
  `REALM`；非 ASCII 凭据需客户端先规范化。`--auth-file` **只去掉行尾 `CR/LF`**，口令里的
  首尾空格是数据、不会被 trim。
- 鉴权开启时 `500 Server Error` **不签名**：它在 `decide` 之下的编码/发送失败路径上产生，
  那里拿不到本次请求的 identity；客户端应按「内部错误」处理而不是验签。
- `FINGERPRINT` 默认**不校验、也不输出**（保持字节兼容），需要显式 `--check-fingerprint`（请求校验）
  或 `--fingerprint`（响应输出）。响应输出只覆盖 `decide_guarded` 的 STUN 决策路径（Binding 成功/
  错误响应与不支持方法的 `<method> Error Response 400`；`500` 与 TURN 响应除外）。
- `ALTERNATE-SERVER` 只接受 `ip:port` 形式，且只用一个目标（RFC 也允许 domain 形式）；未实现
  domain 形式 `ALTERNATE-SERVER` 与 `ALTERNATE-DOMAIN`。TLS/DTLS 上的重定向（`--alternate-server`）
  假设目标与当前监听处于**同一证书域**，不做跨域证书校验/提示。
- `RESPONSE-PORT` 在 **TCP** 上忽略（回包只能沿原连接返回；§5 的这套机制只定义在 UDP 上）。
