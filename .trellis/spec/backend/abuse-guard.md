# 抗滥用契约（限速 / 在途 / 反射防护 / 名单）

> 来源：2026-11-19 `rstun-abuse-guard` 四轮实现与冷复核（含 240 组合差分测试）。
> 任何修改这些路径的改动都必须满足本文；默认关闭是硬前提。

## 1. Scope / Trigger

- 修改 `src/limit.rs`（令牌桶/名单/计数）、`src/main.rs` 的准入路径、`script/lab/rstun-abuse.sh`；
- 新增任何「会改变响应大小」的规则（属性省略、PADDING、错误响应）；
- 调整默认阈值或防护开关语义。

## 2. Signatures（可执行契约）

| 项 | 契约 |
| --- | --- |
| `REFLECT_ALLOWANCE` | `48`（`XOR-MAPPED 12 + MAPPED 12 + ORIGIN 12 + OTHER 12` 的固定属性，`SOFTWARE` 不计入）|
| 允许值 | `allowed = max(len_request × ratio, len_request + 48)`；默认 `ratio = 2.0` |
| 最小请求 | `--reflect-min-request` 默认 `20`（STUN 帧最小长度；40 会误杀 28 字节真实探针）|
| 管辖谓词 | `redirect_is_guarded(transport, message, local, context)`：**UDP** 且（有 `RESPONSE-PORT` 或（有 `CHANGE-REQUEST` 且 `context.changed_socket(local, request).is_some()`：该 socket 属于本地 `--alt-listen` plan 或启动校验通过的联邦 plan；无 plan/非 plan socket 的 CHANGE-REQUEST 走 420，不在防护域））|
| 省略 SOFTWARE | 仅当 `redirect_is_guarded` 且 `len_request < 40`；普通 Binding、TCP、非 plan CHANGE-REQUEST（回 420）一律保留。集群联邦仅 UDP 参与 RFC 5780（联邦成员的 TCP Binding 不返回 5780 属性）。`--no-software-attribute` 开启时所有 STUN Binding 成功响应都省略（优先级更高），默认关闭时规则不变 |
| 响应 FINGERPRINT | `--fingerprint` 开启时每个 `decide_guarded` STUN 决策响应末尾 +8B（`FINGERPRINT_ATTRIBUTE_LEN`）；反射估算的 success / `challenge_len` / 300（严格与匿名）与拒绝 400 的长度都必须加上它；超大 `PADDING` 的 builder 预留（单一完整性属性 + FINGERPRINT）与估算用同一路径；`500` 与 TURN 响应不计 |
| 认证完整性开销 | 响应只带一个完整性属性。`Auth::response_integrity_overhead(&Message)` 按响应选择规则返回估算上界 0/24/36（短期按请求是否含 `MI-SHA256`；长期 legacy → 24，显式协商 → 36）；`reflect_guard` 用上界，`decide` 成功路径按已认证 `Identity.integrity` 精确预留/封签；畸形 `PASSWORD-*` 实际 bid-down 400 不签名（估算可高估、不可低估），禁止双属性 60 |
| 300 估算 | 严格模式 `max(300 + Auth::response_integrity_overhead(message), challenge_len())`（+ 响应指纹开销）；匿名 opt-in 模式未签名 300 实际长度（+ 响应指纹开销）；目标与源不同址族时按普通成功/挑战估算 |
| `challenge_len` | 长期 401 为 **108 字节**（realm `example.org`，35 字符 cookie nonce + PASSWORD-ALGORITHMS）；长度与客户端地址无关；反射估算取该长度，与实发挑战一致 |
| 在途上限 | `--max-inflight` 默认**不限**；设置时 UDP 每 datagram `try_acquire` + spawn，未设置走串行（零额外 spawn）|
| 判定顺序 | 名单（deny 优先）→ 在途 → 速率桶 |
| `--rfc3489-compat` 经典 UDP | 仍在 `serve_udp` 既有准入/在途/spawn 计数之内；经典帧可能携带 `RESPONSE-PORT`/`CHANGE-REQUEST`，但经典路径不解析/不执行这些属性、不调用 `reflect_guard`，响应恒回源地址；统计沿用 `received`/`answered`/`ignored`/`dropped`/`error`；默认关闭零变化 |
| 指标/统计 | `rate_limited_ip/port/global`、`inflight_dropped`、`denied`、`reflect_rejected`、`allowlisted` |

## 3. Contracts（放大算术，必须逐项有测试）

| 场景 | 请求 | 响应 | 放大 | 备注 |
| --- | --- | --- | --- | --- |
| alt-listen，28B 探针 | 28 | **68** | **2.43×** | 省略 SOFTWARE（XOR + MAPPED + 5780 对）|
| 无 alt-listen，28B 探针 | 28 | **32** | 1.14× | 省略 SOFTWARE |
| alt-listen，40B 探针 | 40 | **88** | 2.20× | 含 SOFTWARE，allowed `max(80, 88)=88` |
| 无 alt-listen，20B 普通 Binding | 20 | 52 | 2.60× | **不受防护管辖**（无重定向属性）|
| alt-listen，20B 普通 Binding | 20 | 88 | **4.40×** | 同上；含 MAPPED-ADDRESS，已知无属性放大面，靠每 IP 限速兜底 |
| 24B 未知 comprehension-required | 24 | 56 | 2.33× | `420`，既有行为，不受防护管辖 |
| 无 plan/非 plan 的 28B `CHANGE-REQUEST` | 28 | 56 | 2.00× | 固定 `420` + UNKNOWN-ATTRIBUTES(0x0003)，不受防护管辖 |

> **`--fingerprint` 开启时的边界（+8 字节已进估算，`REFLECT_ALLOWANCE` 仍为 48，不得为数字好看改常数）**：
>
> | 场景 | 请求 | 响应 | `allowed` | 结果 |
> | --- | --- | --- | --- | --- |
> | alt-listen，28B 探针 | 28 | **76**（68+8） | 76 | 放行（压线） |
> | alt-listen，40B 探针 | 40 | **96**（88+8） | 88 | 拒绝（回 48B 的 400+指纹） |
> | 无 alt-listen，28B 探针 | 28 | **40**（32+8） | 76 | 放行 |
> | 拒绝回包严格放大检查（40B 请求，ratio=1.1） | 40 | **48**（40+8） | `40×1.1=44` | 静默丢弃 |
>
> `--no-software-attribute` 开启时估算与实发同步少 `SOFTWARE`（如 alt 40B：88 → 68）。
> 不可兼得：RFC 5780 与「放大 ≤1×」数学冲突。带 alt-listen 的固有下限已含 MAPPED-ADDRESS；
> 靠「省略可选 SOFTWARE」压到这里，禁止为了让数字好看而删除 `XOR-MAPPED`/`MAPPED`/`ORIGIN`/`OTHER`。

## 4. Validation & Error Matrix

| 条件 | 行为 |
| --- | --- |
| 未开任何开关 | 不建表、不建信号量、不 spawn sweeper；响应字节与 `26.410.100` 完全一致 |
| 请求携带重定向属性且 `len < min_request` | 静默丢弃（UDP）/ 关闭连接（TCP），计 `reflect_rejected` |
| 预估/实发响应 > `allowed` | 400（若 400 本身 ≤ `allowed`），否则静默丢弃 |
| 反射拒绝 | `reflect_rejected` 与 `dropped` 同时 +1；发出 400 时 `answered` 也 +1 ⇒ `received = answered + dropped` **不成立** |
| 名单 deny 命中 | 拒绝且记 `denied`（不被记成 `inflight_dropped`）|
| `--allow` 命中 | 跳过每源桶与反射防护；**仍计全局速率与在途** |
| `--allow-anonymous-stun` + 反射防护 | 匿名 Binding 仍受限速/在途/反射防护/FINGERPRINT 顺序约束；估算取匿名成功响应（28B RESPONSE-PORT 探针在 ratio 2.0 下放行，不再按 108B 401 拒绝） |
| `--no-stun` 的 Binding | 无响应；准入通过后计 `ignored`（不进 `answered`/`dropped`/`error`），准入拒绝（限速/在途/反射）仍计 `dropped` 与对应 admission 计数；`received` 已计，退出日志 `received != answered + dropped` 的既有语义不变；malformed 仍走 `error` |

## 5. Good / Base / Bad

- **Good**：`answer_software`（实发）与 `reflect_guard`（预估）调用**同一个** `redirect_is_guarded`，
  且 `mapped_address` 条件共用 `has_mapped_address`；省略域 == 防护域。
- **Base**：只在一处判断「是否省略 SOFTWARE」，另一处按最大值估算。
- **Bad**：预估按「省略」算、实发按「不省略」写（或反之）⇒ 每个 ratio 边界都能被 1 字节绕过。

## 6. Tests Required（断言点）

1. 算术表的响应字节数与 SOFTWARE 有无（68/32/88/52/88/56/56）。
2. `allowed` 边界：`allowed(28)=76`、`allowed(40)=88`、`allowed(48)=96`、`allowed(49)=98`、`allowed(1000)=2000`。
3. 「确实会拒」：40B `CHANGE-REQUEST+PADDING8` → 目标口 0 包、`reflect_rejected=1`；60B（PADDING28）→ 120 = allowed 压线放行。
4. 默认关闭：`plain_response_bytes_are_frozen`（48B 十六进制）+ 与旧二进制 33 请求 × 3 配置逐字节一致。
5. `--max-inflight 1` + 300 包 → 应答显著少于 300 且 `inflight_dropped > 0`。
6. 脚本反向验证：把 `allowed_response_len()` 改成恒 1 → 脚本必须 FAIL 且 exit 1；`--only <未知>` → exit 2。
7. 300 估算：严格模式 signed 300 与 401 challenge 上界；匿名 opt-in 按未签名 300；同址族不匹配按普通成功估算。
8. `--fingerprint` 估算与实发一致：alt 28B→76 通过、40B→96 拒绝且实际 400 为 48；严格 300/401 路径
   同样 +8；`ratio=1.1` 下 48B 拒绝 400 被静默丢弃；`--no-software-attribute` 下 alt 40B 实发 68 与估算一致；
   超大 `PADDING` 时 builder 预留与估算同步 clamp，响应可编码且末位为有效 FINGERPRINT。
9. 认证路径估算与实发：401 挑战 `challenge_len()==108`；legacy 响应预留/seal 24B、显式协商 36B
   （显式 MD5 KDF + MI 请求也仍只 36B 且用 MD5 key 做 HMAC-SHA256）；28B RESPONSE-PORT 探针在
   auth 开启时被 108B 挑战估算拒绝（400/40B），与实发一致。估算接口是保守上界：畸形
   `PASSWORD-*` 实际回未签名 400（可高估），合法认证路径才保证估算=实发。
10. `--allow-anonymous-stun` 估算：auth 开启 + 该开关时 28B RESPONSE-PORT 探针按匿名成功响应放行（未签名 200，`reflect_rejected==0`），不把不会发出的 401 挑战算进上限；默认不开时仍按 401 拒绝。
11. `--no-stun` 统计：Binding 计 `ignored`、不增 `ok`/`dropped`/`error`；malformed 仍计 `error`；限速/在途仍生效（`no_stun_binding_still_obeys_admission_limits`：超限计 `dropped` + `rate_limited_ip` 且无响应）。

## 7. Wrong vs Correct

#### Wrong
```rust
// 预估处省略，实发处不省略（或条件不一致）
let estimate = encode(response_without_software).len();
let actual   = encode(response_with_software).len();
```

#### Correct
```rust
let software = answer_software(len, &message, context, transport); // 两处共用
let estimate = encode(response { software }).len();
let actual   = encode(response { software }).len();
```
