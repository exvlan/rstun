# 协议错误路径契约（FINGERPRINT / 300 / 500 / 错误码矩阵）

> 来源：2026-11-19 `rstun-proto-complete`。设计初稿曾把 FINGERPRINT 的 Length 语义写错，
> 实现期用 RFC 5769 向量证伪并纠正 —— 本文记录**正确**语义与可执行断言。

## 1. Scope / Trigger

- 修改 `src/protocol.rs` 的属性编解码、`effective_attributes`、`check_fingerprint`、任何错误响应构造；
- 新增/调整错误码、`--check-fingerprint` / `--fingerprint-action` / `--alternate-server` /
  `--alternate-allow-anonymous`；
- 任何会改变「请求 → 响应类型」的判定顺序（含 MI 后属性忽略、CHANGE-REQUEST 420）。

## 2. Signatures

| 项 | 契约 |
| --- | --- |
| `attributes(body)` | **原始线上顺序**（完整性/指纹字节寻址、测试检查 as-sent 用）；不应用 MI 截断 |
| `effective_attributes(body)` | 首个 `MESSAGE-INTEGRITY` 之后仅保留 `MESSAGE-INTEGRITY-SHA256` 与 `FINGERPRINT`；无 MI 时 MI-SHA256 之后仅保留 `FINGERPRINT`。`unknown_attributes` / `padding_len` / `response_port` / `change_request` / `auth::attribute` 全部走此视图 |
| `check_fingerprint(frame)` | `Absent / Valid / NotLast / Mismatch`；`NotLast` 与「值长度≠4」在**任何模式**下都 400 |
| `append_fingerprint(frame)` | 为 STUN 响应追加末位 `FINGERPRINT`：先校验 `len>=HEADER_LEN`/前导位/cookie/body 4 字节对齐且等于头部 `Length`（否则原样返回，不“修复”畸形帧）；已以合法 `FINGERPRINT` 结尾时原样返回；再把头部 `Length` +8（已计入该属性），CRC 覆盖该属性之前全部字节、`XOR 0x5354554e`；非 STUN/长度溢出原样返回 |
| FINGERPRINT 值 | `CRC32(头部 + 属性区，直到 FINGERPRINT 之前) XOR 0x5354554e`；**头部 Length 已包含该属性（8B），不重算** |
| 响应 FINGERPRINT | 仅 `--fingerprint` 开启时由 `decide_guarded` finalize 追加到该决策路径的所有响应（Binding 200/300/400/401/420/438 及反射 400，以及不支持方法时该 method 自己的 400），恒为**最后属性**（在 `PADDING`/MI 之后）；`500` 与 TURN 响应不追加；默认关。独立 STUN TLS/DTLS 与 TURN 安全监听的 Binding 回退同样经过该 finalize；TLS/DTLS 的 ALPN 选择不改变决策字节 |
| PADDING 预留 | `binding_success_response_reserved(response, reserve)` 为之后追加的**单一**完整性属性（`MI` 24B 或 `MI-SHA256` 36B）+ 响应 `FINGERPRINT` 预留字节并 clamp `PADDING`；`decide` 成功路径按已认证 `Identity.integrity` 精确预留，`reflect_guard` 用 `Auth::response_integrity_overhead` 取保守上界（畸形/篡改 `PASSWORD-*` 实际 bid-down 400 不签名，可高估但不可低估）。默认 `reserve=0` 保持字节冻结 |
| `server_error_for(&io::Error)` | `ConnectionRefused / NetworkUnreachable / AddrNotAvailable → None`；其余（含 `InvalidInput`/EINVAL）→ `500` |
| `alternate_server_response` | `300 Try Alternate` + `ALTERNATE-SERVER`（`0 | family | port | address`）；IPv4 56B / IPv6 68B；严格模式再经 `seal_answer` 按单一完整性属性规则签名（legacy 无 `PASSWORD-*` → `MI`，显式合法协商 → `MI-SHA256`） |
| 开关 | `--check-fingerprint`（默认关，校验请求）、`--fingerprint`（默认关，输出响应指纹）、`--fingerprint-action answer|drop`（`drop` 需前者）、`--no-software-attribute`（默认关，STUN 成功响应省略 SOFTWARE）、`--alternate-server <ip:port>`（默认严格，需鉴权）、`--alternate-allow-anonymous`（显式偏离，需前者）、`--rfc3489-compat`（默认关，仅普通明文 UDP 接受 RFC 3489 经典无 cookie 请求；与鉴权/`--turn`/`--alternate-server` 互斥且先于绑定启动失败）、`--allow-anonymous-stun`（默认关；需 `--turn`；所有传输上 Binding 匿名未签名 200、不查凭据/不计数，TURN 仍认证；与 `--no-stun`/`--alternate-*` 互斥）、`--no-stun`（默认关；需 `--turn`；Binding 无响应并计 `ignored`，stream 连接保持；TURN DTLS 无 cookie Binding 不 500；拒绝 STUN-only 监听/选项） |
| RFC 3489 经典 API | `parse_classic` 校验同 `parse` 结构规则但不要求 magic cookie，`cookie`=bytes[4..8]、`transaction_id`=bytes[8..20]；`classic_binding_success_response` 只带 `MAPPED-ADDRESS` 且原样复制 request bytes[4..8] 与 bytes[8..20]；`classic_error_response` 构造经典 `<method> Error Response` + `ERROR-CODE`（+`UNKNOWN-ATTRIBUTES`）。默认 `parse` 仍对坏 cookie 返回 `BadCookie`，默认字节/行为不变 |
| DTLS 无 cookie | `inspect_cookieless(bytes)` 仅识别结构合法（前导位/4 对齐/帧长/TLV 合法）且 cookie≠MAGIC_COOKIE 的 Request/Indication；DTLS 会话内 Request → 标准 header `500`（带 MAGIC_COOKIE + request bytes[8..20] + 请求 method，固定 40B），Indication 静默计数 ignored；`--rfc3489-compat` 不影响 DTLS |
| 鉴权属性边界 | `USERNAME` < 509 UTF-8 字节；`REALM`/`NONCE`/`SOFTWARE`/reason phrase < 128 字符；运行期越界/非 UTF-8 按值错误 401（保留既有顺序）；启动配置 `--realm` <128 字符、CLI/`--auth-file` 用户名 <509 UTF-8 字节，违反启动失败；服务端生成文案由测试锁定 |

## 3. Contracts（判定顺序与响应）

默认判定顺序：**准入（限速/反射）→ FINGERPRINT → （匿名 opt-in 300）→ 鉴权 →（严格 300）→ 420（含无 plan CHANGE-REQUEST）→ PADDING+RESPONSE-PORT 400 → 200**。
`--no-stun` 在 method 检查之后、alternate/鉴权之前对 Binding Request 返回 `Decision::Ignore`（无响应、`ignored` 计数）；`--allow-anonymous-stun` 在鉴权段把 Binding 直接视为匿名 `identity=None`（不校验、不计数），响应不签名。

| 输入 | 默认配置 | `--check-fingerprint` | `--alternate-server`（严格，已配鉴权） |
| --- | --- | --- | --- |
| 合法指纹 Binding | 200 | 200 | 认证通过 → **签名的 300**；未认证 → 401/400/438 |
| 错误值指纹 | 200（不校验）| **400**（`drop` 则静默 + 计数）| 指纹先于鉴权/300：400（合法指纹才进 300）|
| 指纹非末位 / 长度≠4 | 200 | **400**（任何 action）| 400 |
| 未知 comprehension-required | 420 | 420 | 认证通过后 **300**（300 先于 420）；未认证先 401/400 |
| `CHANGE-REQUEST` / `RESPONSE-PORT` | 正常 5780 行为（无 plan/非 plan UDP `CHANGE-REQUEST` → 420） | 同左 | 认证通过后 **300**（重定向优先）|
| `MESSAGE-INTEGRITY` 之后的属性 | 按 RFC 忽略（仅 MI-SHA256/FINGERPRINT 例外）；不触发 420/400；伪造 `PASSWORD-ALGORITHM(S)` 无效 | 同左 | 同左（MI 后伪造凭据/未知属性不生效）|
| 认证请求缺失/无效（长期）| 缺必填 400；nonce 无效 401；bid-down 失败 400；身份/MAC 401；过期+正确 MAC 438；任意签发响应单一完整性属性 | 同左 | 同左（300 单一属性：legacy MI / 显式 MI-SHA256）|
| 非 Binding 方法 | 400（**已登记偏离**：RFC 5389 §7.3 / RFC 8489 §6.3 要求基础检查失败静默丢弃，本服务有意回 `<method> Error Response 400`，旧文档 §7.3.1 引用有误）| 400 | 400 |
| 内部失败（编码/send）| 500（若可编码）| 500 | 500 |
| RFC 3489 classic（仅 `--rfc3489-compat` + 普通明文 UDP 且 `parse` 返回 `BadCookie`）| 经典 Binding 成功（cookie 复制 + 仅 `MAPPED-ADDRESS`）/ 经典 420（RFC 5389 §12.2：`RESPONSE-ADDRESS` 0x0002 与 `CHANGE-REQUEST` 0x0003 均按未知必需属性合并，按存在判定、首见顺序去重）/ 经典非 Binding 400 / indication·response 静默；**不经过** `decide_guarded`/`finalize_decision`，不受 `--mapped-address`/`--fingerprint`/`--no-software-attribute`/RFC 5780 影响；畸形仍走原 ParseError 计数 | 同左（仍仅 UDP）| 同左（启动互斥，不会开启）|
| DTLS 会话内无 cookie STUN Request | 标准 `500`（40B，MAGIC_COOKIE + 请求 bytes[8..20]，method 取自请求）；无 cookie Indication 静默丢弃；畸形走原错误计数；`--rfc3489-compat` 无效 | 同左 | 同左 |

匿名 opt-in（`--alternate-server` + `--alternate-allow-anonymous`）：认证**之前**对所有同址族
Binding 返回未签名 300，优先于认证与 420；目标是已知 RFC 偏离，默认关闭。两种模式都要求
`ALTERNATE-SERVER` 与请求源 IP 同址族（不同族不发送 300，继续普通 Binding）。

### 独立 STUN TLS/DTLS 与 ALPN（2026-12-20）

- 独立监听 `--stun-tls-listen` / `--stun-dtls-listen` 只使用 `decide_guarded` 的 STUN Binding
  决策路径（同一套 FINGERPRINT/`SOFTWARE`/300/401/438/420/400/500 规则），不调用 TURN
  状态机；TURN 方法在无 `--turn` 或 `--turn` 开启时都按既有不支持方法路径回 `400`
  （`<method> Error Response 400` 并受 `--fingerprint` finalize）。
- TLS 上 `CHANGE-REQUEST`/`RESPONSE-PORT` 沿用 TCP 语义忽略并在原连接应答；DTLS 沿用
  DTLS Binding 回退决策语义（UDP-only 重定向不在新监听扩展，`PADDING` 等通用属性照常）。
- ALPN：独立 STUN TLS 通告 `stun.nat-discovery`，TURN TLS 通告 `stun.turn`；匹配协商、无 ALPN
  兼容、仅不匹配握手失败。DTLS 不协商 ALPN（`webrtc-dtls 0.12` 限制，专用端口）。
- `--fingerprint`/`--no-software-attribute`/`--mapped-address`/300/420 等组合在 TLS/DTLS 上
  与明文路径一致；默认无新 flag 行为与字节不变。

## 4. Validation & Error Matrix

| 条件 | 行为 |
| --- | --- |
| 默认（协议开关都关、不给 `--fingerprint` / `--no-software-attribute`）| 与旧版本**逐字节一致**（51 组对照已验证）；RFC 5780 路径新增 `MAPPED-ADDRESS` 但普通路径冻结不变 |
| 三个运维模式开关默认关闭 | `--allow-anonymous-stun` 只改变“配凭据时 Binding 是否认证”，`--no-stun` 只让 Binding 静默计 `ignored`，`--no-udp` 只影响启动绑定；默认时与旧版字节/指标/监听集合一致 |
| `--allow-anonymous-stun` 开启 | Binding（含带伪造/错误凭据属性）一律未签名 200，不返回 401/438；TURN 方法仍 401/200；反射估算按匿名成功响应 |
| `--no-stun` 开启 | 所有入口现代 Binding 无响应并计 `ignored`；TURN DTLS 无 cookie Binding 不 500（无 cookie TURN 仍 500）；stream 连接保持；畸形仍计 `error` |
| `--fingerprint` 开启 | `decide_guarded` 决策响应统一 finalize：Binding 200/300/400/401/420/438 与反射 400，以及不支持方法的 `<method> Error Response 400`，最后一个属性是有效 `FINGERPRINT`；顺序 `… MI(-SHA256) [PADDING] FINGERPRINT`（认证响应最多一个完整性属性）；`--check-fingerprint` 400（或 drop）同样按 finalize；`Decision::Ignore` / TURN `Bind`/`BoundRemote` 不变 |
| `--fingerprint` + 超大 PADDING | builder 为单一完整性属性（MI 24B 或 MI-SHA256 36B）+ FINGERPRINT 预留（clamp PADDING 到仍能编码），响应可编码、末位指纹有效；合法认证路径预留=实发，MI(-SHA256) 与 FINGERPRINT 同时存在时仍可验签 |
| `--fingerprint` + 反射防护 | 估算与实发都把 +8 计入（成功 / 401 挑战 / 300 严格与匿名 / 400 拒绝）；28B alt-listen 探针 68+8=76 压线放行，40B 探针 88+8=96 超 `allowed(40)=88` 拒绝；拒绝 400 的严格放大检查按 48B 计 |
| `--no-software-attribute` 开启 | STUN Binding 成功响应省略 `SOFTWARE`（优先级高于小探针省略逻辑）；错误响应/TURN 响应不变（TURN 成功响应仍带 `SOFTWARE`）；默认字节冻结不变 |
| `--alternate-server` 无鉴权（严格默认）| **启动失败**（先于端口绑定校验），提示配置凭据（长期或短期）或显式 `--alternate-allow-anonymous` |
| `--alternate-allow-anonymous` 无 `--alternate-server` | **启动失败** |
| FINGERPRINT 结构错误 | 400，不受 `--fingerprint-action drop` 影响 |
| FINGERPRINT 值不匹配 + `drop` | 无响应；`dropped` 与 `fingerprint_rejected` 各 +1 |
| 500 | 固定 40B、固定文案 `Server Error`，**不写 errno/路径/backtrace**（只进日志）；即使 `--fingerprint` 开启也不追加 FINGERPRINT |
| `300` 放大面 | 匿名 opt-in 未签名 IPv4 56B / IPv6 68B；严格模式按单一响应属性签名 MI 80B、MI-SHA256 92B（IPv6 92B/104B；legacy 请求→MI，显式协商→MI-SHA256）；401 挑战 108B（realm example.org，35 字符 nonce）；无重定向属性时**不在 abuse-guard 比例规则防护域**，靠每 IP 桶兜底；带重定向属性时估算取签名 300 与 401 挑战较大者（匿名按未签名 300）|
| RFC 5780 成功响应 | 有效 5780 路径（四 socket/联邦 UDP）**必带 `MAPPED-ADDRESS` + `XOR-MAPPED-ADDRESS`**（+12B，影响反射余量）|
| UDP `CHANGE-REQUEST` 无 plan / 非 plan socket | `420` + `UNKNOWN-ATTRIBUTES(0x0003)`（认证后签名）|
| TCP `CHANGE-REQUEST` / `RESPONSE-PORT` | 忽略，沿原连接回 200；`--alt-listen --tcp` 绑定四个 TCP listener（`OTHER-ADDRESS` 可达）；联邦 TCP 不返回 5780 属性 |
| 500 放大面 | 28B → 40B = 1.43×，低于普通 Binding 2.60× 基线 |

## 5. Good / Base / Bad

- **Good**：CRC 覆盖到 FINGERPRINT 之前、Length 不改写（与 RFC 5769 三个向量一致）。
- **Base**：只在单测里断言「值存在且长度 4」。
- **Bad**：为算 CRC 而把 Length 改成「去掉 FINGERPRINT」的值 —— 会让**所有真实客户端**的指纹失效。

## 6. Tests Required（断言点）

1. RFC 5769 §2.1/§2.2/§2.3 的 `crc32` 向量（`e57a3bcf` / `c07d4c96` / `c8fb0b4c`）。
2. FINGERPRINT 五态（缺席/合法/错值/非末位/drop），含 TCP 与 UDP。
3. 默认关闭：带错值指纹的请求与裸请求**逐字节相同**。
4. 300 双模式：严格默认需认证且响应**单一**完整性属性签名（legacy→MI / 显式协商→MI-SHA256）、
   无凭据 401/400、同址族筛选、目标不同族不发 300；`--alternate-allow-anonymous` 保留未签名
   pre-auth 300 且需 `--alternate-server`；启动校验拒绝半配置。
5. RFC 5780：`--alt-listen`/联邦响应含 `MAPPED-ADDRESS` + `XOR-MAPPED-ADDRESS`；无 plan/非 plan
   UDP `CHANGE-REQUEST` → 420 + UNKNOWN-ATTRIBUTES(0x0003)（认证后签名）；TCP 忽略并 200；
   `--alt-listen --tcp` 四 listener 可达、`OTHER-ADDRESS` 可连。
6. MI 后属性：`MI + 未知必需属性` → 200（认证时签名）；MI 后伪造 `USERNAME`/`REALM`/`NONCE`/
   `PASSWORD-ALGORITHM` 与 `PADDING`/`RESPONSE-PORT`/`CHANGE-REQUEST` 不生效；MI-SHA256/FINGERPRINT
   例外保持；`effective_attributes` 单测覆盖截断与例外。
7. 500：映射表单测 + 真实触发（`RESPONSE-PORT 0` → EINVAL）+ 固定 40B。
8. 新旧二进制字节对照（至少 17 请求 × 3 配置）全部一致。
9. `cargo +nightly fuzz build parse` 必须可编译（`#[path]` 引入的模块要一并声明，见 §7）。
10. 响应 FINGERPRINT（`--fingerprint`）：`append_fingerprint` 单测（Valid、Length+8、硬编码
    zlib.crc32 向量、PADDING 后仍末位、头部长度不符/非 4 对齐/已含 FINGERPRINT 原样返回、最大合法
    长度与溢出）；`decide_guarded` 出口 200/300/400/401/420/438/反射 400 与非 Binding 方法 400 末位
    指纹；签名 200/300 与 `PADDING` 组合 MI 仍可验签；`--check-fingerprint` 组合（合法 200 / 错 400
    都带响应指纹）；`500` 固定 40B 不追加、`Decision::Bind`/`BoundRemote`/`Ignore` 字节不变；TURN
    Allocate 成功响应在 `hide_software` + `respond_fingerprint` 下仍带 SOFTWARE、无 FINGERPRINT；
    最大 PADDING 下有/无鉴权的预留与 clamp；默认关闭字节不变。
11. 反射估算含 `--fingerprint` 的 +8：成功 / 401 挑战（108+8）/ 严格与匿名 300 / 拒绝 400；28B alt probe
    76 通过、40B 88+8 拒绝、`ratio` 严格拒绝检查按 48B；认证成功/300 按单一属性 24/36 估算。
12. 鉴权相关错误码顺序：缺必填 400、nonce 无效（cookie/特性/列表/端口/旧格式）401、bid-down
    失败 400、身份/MAC 401、过期+有效 MAC 438、过期+错 MAC 401；401/438 不签名，认证响应
    200/420/400/300 最多一个完整性属性。
13. `--no-software-attribute`：默认字节不变；开启后 STUN Binding 200 无 `SOFTWARE`（含 40B alt
    探针），与 `--fingerprint`/`--mapped-address`/RFC 5780 组合；env 映射 `RSTUN_NO_SOFTWARE_ATTRIBUTE`。
14. 独立 STUN TLS/DTLS 决策与 ALPN：TLS/DTLS 上匿名 200 + `XOR-MAPPED-ADDRESS`、鉴权 401→200、
    `--fingerprint` 末位 + `--no-software-attribute`、TURN `Allocate` 400；TLS ALPN
    `stun.nat-discovery` 协商/无 ALPN 兼容/不匹配失败；TURN TLS `stun.turn` 协商且拒绝
    `stun.nat-discovery`；DTLS 不协商 ALPN（文档边界 + 真实连接测试）。
15. RFC 3489 经典兼容：协议层 `parse_classic`/经典响应字节/未知属性编码；UDP 开启 `--rfc3489-compat`
    后无 cookie Binding 200（复制 bytes[4..20]、仅 MAPPED-ADDRESS、无 XOR/SOFTWARE/FINGERPRINT，
    与 `--mapped-address`/`--fingerprint` 不叠加）、经典 420（含 RFC 5389 §12.2 的
    `CHANGE-REQUEST` 0x0003 与 `RESPONSE-ADDRESS` 0x0002，`CHANGE-REQUEST` 按属性存在判定且去重/
    保持首见顺序）、非 Binding 400、indication 忽略、畸形计数、默认关闭丢弃、`--mapped-address`
    单独不接纳、`--tcp` 时 TCP 不接纳；启动互斥鉴权/`--turn`/`--alternate-server` 先于绑定。
16. DTLS 无 cookie：`inspect_cookieless` 单测；独立 STUN DTLS 与 TURN DTLS 真实会话内无 cookie
    Request 回标准 40B `500`（cookie/transaction id/method 匹配）、无 cookie Indication 无响应、
    正常带 cookie 请求与鉴权/TURN 路径不回归；`--rfc3489-compat` 不改变 DTLS 结果。
17. 鉴权属性边界：`USERNAME` 508/509 字节与非 UTF-8、`REALM`/`NONCE` 127/128 字符与非 UTF-8
    的 401/启动失败；`USERHASH`+legacy MD5 200/MI、显式 MD5 401、MI-SHA256 16/24/28 字节 401；
    服务端 `SOFTWARE`/reason phrase <128 字符。

## 7. Wrong vs Correct

#### Wrong
```rust
// 设计初稿的错误写法：去掉 FINGERPRINT 后重算 Length
let len = frame_len - 8;
let crc = crc32(&with_length(frame, len)) ^ 0x5354554e;
```
```rust
// fuzz target 只引入 protocol，不引入新模块 → 编译失败
#[path = "../../src/protocol.rs"] mod protocol;
```

#### Correct
```rust
// CRC 覆盖到属性之前；头部 Length 不改（已包含 FINGERPRINT）
let crc = crc32(&frame[..HEADER_LEN + offset]) ^ 0x5354554e;
```
```rust
#[path = "../../src/crc32.rs"] mod crc32;
#[path = "../../src/protocol.rs"] mod protocol;
```
