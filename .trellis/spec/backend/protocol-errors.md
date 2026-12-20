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
| FINGERPRINT 值 | `CRC32(头部 + 属性区，直到 FINGERPRINT 之前) XOR 0x5354554e`；**头部 Length 已包含该属性（8B），不重算** |
| `server_error_for(&io::Error)` | `ConnectionRefused / NetworkUnreachable / AddrNotAvailable → None`；其余（含 `InvalidInput`/EINVAL）→ `500` |
| `alternate_server_response` | `300 Try Alternate` + `ALTERNATE-SERVER`（`0 | family | port | address`）；IPv4 56B / IPv6 68B；严格模式再经 `seal_answer` 加请求所用 MI/MI-SHA256 |
| 开关 | `--check-fingerprint`（默认关）、`--fingerprint-action answer|drop`（`drop` 需前者）、`--alternate-server <ip:port>`（默认严格，需鉴权）、`--alternate-allow-anonymous`（显式偏离，需前者） |

## 3. Contracts（判定顺序与响应）

默认判定顺序：**准入（限速/反射）→ FINGERPRINT → （匿名 opt-in 300）→ 鉴权 →（严格 300）→ 420（含无 plan CHANGE-REQUEST）→ PADDING+RESPONSE-PORT 400 → 200**。

| 输入 | 默认配置 | `--check-fingerprint` | `--alternate-server`（严格，已配鉴权） |
| --- | --- | --- | --- |
| 合法指纹 Binding | 200 | 200 | 认证通过 → **签名的 300**；未认证 → 401/400/438 |
| 错误值指纹 | 200（不校验）| **400**（`drop` 则静默 + 计数）| 指纹先于鉴权/300：400（合法指纹才进 300）|
| 指纹非末位 / 长度≠4 | 200 | **400**（任何 action）| 400 |
| 未知 comprehension-required | 420 | 420 | 认证通过后 **300**（300 先于 420）；未认证先 401/400 |
| `CHANGE-REQUEST` / `RESPONSE-PORT` | 正常 5780 行为（无 plan/非 plan UDP `CHANGE-REQUEST` → 420） | 同左 | 认证通过后 **300**（重定向优先）|
| `MESSAGE-INTEGRITY` 之后的属性 | 按 RFC 忽略（仅 MI-SHA256/FINGERPRINT 例外）；不触发 420/400 | 同左 | 同左（MI 后伪造凭据/未知属性不生效）|
| 非 Binding 方法 | 400 | 400 | 400 |
| 内部失败（编码/send）| 500（若可编码）| 500 | 500 |

匿名 opt-in（`--alternate-server` + `--alternate-allow-anonymous`）：认证**之前**对所有同址族
Binding 返回未签名 300，优先于认证与 420；目标是已知 RFC 偏离，默认关闭。两种模式都要求
`ALTERNATE-SERVER` 与请求源 IP 同址族（不同族不发送 300，继续普通 Binding）。

## 4. Validation & Error Matrix

| 条件 | 行为 |
| --- | --- |
| 默认（两个协议开关都关）| 与旧版本**逐字节一致**（51 组对照已验证）；RFC 5780 路径新增 `MAPPED-ADDRESS` 但普通路径冻结不变 |
| `--alternate-server` 无鉴权（严格默认）| **启动失败**（先于端口绑定校验），提示配置凭据（长期或短期）或显式 `--alternate-allow-anonymous` |
| `--alternate-allow-anonymous` 无 `--alternate-server` | **启动失败** |
| FINGERPRINT 结构错误 | 400，不受 `--fingerprint-action drop` 影响 |
| FINGERPRINT 值不匹配 + `drop` | 无响应；`dropped` 与 `fingerprint_rejected` 各 +1 |
| 500 | 固定 40B、固定文案 `Server Error`，**不写 errno/路径/backtrace**（只进日志）|
| `300` 放大面 | 匿名 opt-in 未签名 IPv4 56B / IPv6 68B；严格模式签名 MI 80B、MI-SHA256 92B（IPv6 92B/104B）；无重定向属性时**不在 abuse-guard 比例规则防护域**，靠每 IP 桶兜底；带重定向属性时估算取签名 300 与 401 挑战较大者（匿名按未签名 300）|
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
4. 300 双模式：严格默认需认证且响应签名（MI/MI-SHA256）、无凭据 401/400、同址族筛选、
   目标不同族不发 300；`--alternate-allow-anonymous` 保留未签名 pre-auth 300 且需
   `--alternate-server`；启动校验拒绝半配置。
5. RFC 5780：`--alt-listen`/联邦响应含 `MAPPED-ADDRESS` + `XOR-MAPPED-ADDRESS`；无 plan/非 plan
   UDP `CHANGE-REQUEST` → 420 + UNKNOWN-ATTRIBUTES(0x0003)（认证后签名）；TCP 忽略并 200；
   `--alt-listen --tcp` 四 listener 可达、`OTHER-ADDRESS` 可连。
6. MI 后属性：`MI + 未知必需属性` → 200（认证时签名）；MI 后伪造 `USERNAME`/`REALM`/`NONCE`/
   `PASSWORD-ALGORITHM` 与 `PADDING`/`RESPONSE-PORT`/`CHANGE-REQUEST` 不生效；MI-SHA256/FINGERPRINT
   例外保持；`effective_attributes` 单测覆盖截断与例外。
7. 500：映射表单测 + 真实触发（`RESPONSE-PORT 0` → EINVAL）+ 固定 40B。
8. 新旧二进制字节对照（至少 17 请求 × 3 配置）全部一致。
9. `cargo +nightly fuzz build parse` 必须可编译（`#[path]` 引入的模块要一并声明，见 §7）。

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
