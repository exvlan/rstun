# 设计：P1 STUN 合规修复

## 1. 背景与目标

依据归档研究 `.trellis/tasks/archive/2026-12/12-20-stun-standard-gap-analysis/research/stun-standard-gap-analysis.md`
的 P1 结论，按 `300 Try Alternate → RFC 5780 三处 → MI 后属性` 顺序实施。用户已确认 300 采用
**双模式（默认严格 + 显式匿名 opt-in）**。

硬约束：默认（不带新/旧相关 flag）响应字节不变；鉴权、反射防护、TURN 主路径不退化；不引入依赖。

## 2. 300 Try Alternate 双模式

### 2.1 CLI / 启动校验

- 新增 `--alternate-allow-anonymous`（bool，默认 false）到 `Args`，并加入 `ops::ENV_FLAGS` /
  env overlay（`RSTUN_ALTERNATE_ALLOW_ANONYMOUS`，与其它开关一致）。
- 启动校验（`build_alternate` 或 main 启动段，顺序在 `build_auth` 后）：
  - `alternate_allow_anonymous && alternate_server.is_none()` → 启动失败
    （文案：`--alternate-allow-anonymous needs --alternate-server`）。
  - `alternate_server.is_some() && !alternate_allow_anonymous && auth.is_none()` → 启动失败
    （文案说明 RFC 5389 §15.6 / RFC 8489 §14.8 要求 300 需有效凭据/完整性，需配鉴权或显式
    `--alternate-allow-anonymous`）。
  - 严格模式启用鉴权且未开限速时，沿用既有 auth warn；启动日志标明模式（strict/anonymous）。
- `ServerContext` 保留 `alternate_server: Option<SocketAddr>`，新增
  `alternate_allow_anonymous: bool`（`#[derive(Default)]` 默认 false，既有测试字面量按需补字段）。
- 文档 `--alternate-server` 仍可重复只取第一个；多目标/双族不在本任务。

### 2.2 判定顺序与同址族

- **匿名 opt-in 模式**：保持现有行为——在 method 检查后、认证之前回 300（未签名），优先于
  RFC 5780 与 420；但增加同址族筛选。
- **严格默认模式**：移除认证前 300 分支；在认证通过（`identity = Some`）之后、420 检查之前：
  - 若存在与 `peer.ip()` 同址族的目标 → 构造 `protocol::alternate_server_response` 并经
    `seal_answer(..., identity)` 签名（使用请求已验证的完整性 key，与 200/420 同机制）。
  - 若无同址族目标 → 不发送 300（记 debug 日志），继续普通 Binding 处理（不发
    `ALTERNATE-SERVER`；不得生成违反 §15.11 的跨族属性）。未认证请求在此之前已被认证分支
    返回 400/401/438。
- 同址族判断统一 helper：`alternate_target_for(peer.ip(), target)` 或
  `target.is_ipv4() == peer.is_ipv4()`；匿名/严格共用。
- `seal()` 现有行为可能同时写入请求携带的 MI/MI-SHA256；本任务不改双完整性属性语义（P2 口径），
  只保证 300 用认证 identity 签名。

### 2.3 反射防护同步

`reflect_guard` 现按 `context.alternate_server.is_some()` 预估 300 并跳过 unknown/PADDING 分支。
需按模式修正为：
- 仍把 `alternate` 视为 true（严格模式未认证时实际是 401/400，也属大响应；未知属性也先走鉴权）。
- 估算：
  - 匿名模式：未签名 300 长度（同现有）。
  - 严格模式：`max(300 + auth::integrity_overhead(message), auth::challenge_len())`，
    与成功响应估算同一「取上界」口径，且与实发一致（认证后 signed 300 或 401/400）。
- `answer_software` / `redirect_is_guarded` 保持同一判定域；如 300 现在可能带 SOFTWARE/PADDING？
  当前 300 响应固定 ERROR-CODE+ALTERNATE-SERVER，不含 SOFTWARE/PADDING；维持不变以控制放大面。
- 更新 `abuse-guard` 文档/测试中的 300 估算断言。

## 3. RFC 5780 三处

### 3.1 必带 MAPPED-ADDRESS

- `decide` 构造 `SuccessResponse` 时：`mapped_address = context.mapped_address || addresses.is_some()`。
  `addresses.is_some()` 仅出现在有效 RFC 5780 响应（四 socket/联邦 UDP；联邦 TCP 已被
  `is_federated()` 置 None）。普通监听路径继续默认不发，`plain_response_bytes_are_frozen` 不变。
- 属性顺序沿用现有 `XOR-MAPPED-ADDRESS → MAPPED-ADDRESS → RESPONSE-ORIGIN → OTHER-ADDRESS → SOFTWARE → PADDING`。
- 反射防护估算复用 `response_route` + 同一 `SuccessResponse`，`mapped_address` 条件必须同步
  （最好抽成 helper 或就地用同一表达式），避免估算与实发字节不一致。

### 3.2 CHANGE-REQUEST → 420

- 新增 protocol helper（或复用 attributes 过滤视图）：判断请求是否携带可解析的
  `CHANGE-REQUEST`（4 字节值；`protocol::change_request(body).is_some()`）。
- 在 `decide` 认证（+ 300 检查）之后、构造 420 的未知属性列表处：
  - 条件：`transport == Transport::Udp` 且请求含 `CHANGE-REQUEST` 且
    `context.changed_socket(local, request_parsed).is_none()`（覆盖未启 plan/联邦、plan 外
    `--listen`/`--listen-v6` 普通 socket、联邦非 ring 地址）。
  - 将 `ATTR_CHANGE_REQUEST (0x0003)` 加入 420 的未知属性列表（去重；它本身在已知表里，不会
    重复出现），沿用 `unknown_attributes_response` + `seal_answer`。若请求同时带未知必需属性，
    一次 420 列表同时列出。
  - TCP 不触发该 420（RFC 5780 §3.2 过滤测试仅 UDP；TCP 忽略 CHANGE-REQUEST 沿原连接返回）。
  - 非 plan socket 的普通 Binding（无 CHANGE-REQUEST）仍正常 200/冻结字节。
- 反射防护：CHANGE-REQUEST 无 plan 不再被 `redirect_is_guarded` 管辖（420 很小、原样回源）；
  带 RESPONSE-PORT 仍受防护；估算/拒绝路径无需为 420 特判（与现有 unknown 420 同域）。
- 更新文档 `protocol.md`（请求表、RFC 支持子集）、`nat-discovery.md`（不再说「忽略」，改为 420；
  注明 TCP 与联邦例外）；同步既有测试（如无 plan 的 CHANGE-REQUEST 断言）。

### 3.3 TCP OTHER-ADDRESS 可达

- `rfc5780::Plan::tcp_listeners()` 返回四地址 `[ip1:p1, ip2:p1, ip1:p2, ip2:p2]`（与 UDP 布局一致），
  移除「TCP 只绑两主端口/RFC 5780 只走 UDP」的过时注释。
- `bind()` 的 `tcp_addresses` 自然绑定四个监听；`other_of(local)` 给出的 `OTHER-ADDRESS` 在 TCP
  上可达。`--alt-listen --tcp` 的四地址由 `plan.is_plan_socket` 覆盖；普通 `--listen`/`--listen-v6`
  仍只加普通 TCP listener（已去重逻辑保持）。
- 联邦 TCP 行为不变：`response_route` 中 `transport == Tcp && context.is_federated()` 仍返回
  `addresses = None`（不返回 5780 属性）；联邦仍只绑自身监听（不新增联邦 TCP alt socket）。
- TCP 上 `CHANGE-REQUEST` / `RESPONSE-PORT` 继续忽略（`response_route` TCP 分支不动）；文档明确
  RFC 5780 §3.1 映射测试可走 TCP、§3.2 过滤测试仅 UDP。
- 更新 `bind`/TCP 相关单测的 listener 数量断言，新增/调整真实 TCP 连接 `OTHER-ADDRESS` 可达测试。

## 4. MI 后属性忽略

### 4.1 protocol 视图

- 保留 `attributes(body)` 原始线性迭代（用于出站编解码无关场景、`verify_integrity` 原始字节寻址、
  `check_fingerprint` 末位结构校验）。
- 新增有效处理视图（命名如 `effective_attributes(body)` / 内部自定义迭代器，零分配或小代价）：
  - 在首个 `MESSAGE-INTEGRITY (0x0008)` 之前：全部产出；
  - 产出 `MESSAGE-INTEGRITY` 后：仅继续产出 `MESSAGE-INTEGRITY-SHA256 (0x001C)` 与
    `FINGERPRINT (0x8028)`，其余忽略；
  - 无 MI 而遇到 `MESSAGE-INTEGRITY-SHA256`：产出后仅继续产出 `FINGERPRINT`，其余忽略；
  - 未知/重复属性按原有 first-occurrence 语义保持不变。
- 改用有效视图的消费方：
  - `protocol::unknown_attributes`（MI 后未知必需属性不触发 420）；
  - `protocol::padding_len`、`protocol::response_port`、`protocol::change_request`（及新增的
    CHANGE-REQUEST 存在性判断）；
  - `auth::attribute`（`USERNAME`/`USERHASH`/`REALM`/`NONCE`/`PASSWORD-ALGORITHM`/MI/MI-SHA256
    查找只看有效前缀；`password_algorithm` 经它自动生效）；
  - `auth::integrity_overhead` 等若遍历属性计数，需确认只统计有效完整性属性（避免 MI 后重复
    MI-MI-SHA256 干扰估算）；`verify_integrity` / `check_fingerprint` 原始扫描保持不动。
- `FINGERPRINT` 校验仍能在 MI 后合法位置通过（exception），`NotLast`/CRC 语义不变。

### 4.2 认证/响应行为

- `MI + 未知必需属性`：未开鉴权 → 200；开鉴权且请求签名有效 → 200 并签名（不再 420）。
- MI 后伪造 `USERNAME`/`REALM`/`NONCE`/`PASSWORD-ALGORITHM`：不参与认证判定；若有效前缀缺失
  必需属性则按既有 400/401 返回。
- MI 后 `MI-SHA256`（RFC 8489 双属性场景）仍被识别/校验，保持现有互操作。
- `PADDING`/`RESPONSE-PORT`/`CHANGE-REQUEST` 写在 MI 之后不生效（按忽略）。
- 默认字节冻结与既有 420/鉴权测试预期同步评估（既有测试若锁定旧 420 行为需更新为新合规断言）。

## 5. 文档与规格更新点

- `docs/book/src/protocol.md`：请求→响应表（CHANGE-REQUEST 无 plan 420、RFC 5780 MAPPED-ADDRESS、
  TCP 四端口/属性可达、300 双模式与签名/同址族）、错误码矩阵 300/420 行、兼容开关与 RFC 支持子集、
  MI 后忽略段落、`--mapped-address` 说明。
- `docs/book/src/auth.md`：判定顺序（严格 300 在鉴权后并签名；匿名 opt-in 例外）、`--alternate-server`
  影响条目、放大面说明（300 签名后大小变化）。
- `docs/book/src/nat-discovery.md`：CHANGE-REQUEST 420、TCP 四监听与映射/过滤差异、MAPPED-ADDRESS。
- `docs/book/src/cli.md`：`--alternate-server` 新语义、新 flag `--alternate-allow-anonymous`、
  env 变量说明；检查 `script/ci/check-docs.sh` 的 help 片段/参数名断言。
- `.trellis/spec/backend/{protocol-errors,auth,abuse-guard}.md`：更新 300 契约/判定顺序/估算公式、
  RFC 5780 行为与 MI 后忽略规则。
- 文档唯一真源原则：改行为先改 `protocol.md`（或与该提交同一批），README 只留摘要链接。

## 6. 测试与回滚

- 单测分层：
  - `protocol`：有效属性视图截断/例外、未知属性 420、padding/response_port/change_request 忽略；
  - `auth`：MI 后伪造字段不生效、签名 200、双完整性属性保持；
  - `main`：300 严格/匿名/同址族/启动校验、反射估算、RFC5780 MAPPED-ADDRESS、CHANGE-REQUEST 420、
    TCP 四监听与可达、冻结字节、已有测试更新；
  - 文档/配置：`check-docs.sh --no-build`（如需构建 lean 二进制则按脚本参数）、`ops` env 测试。
- 手动只读探针：复跑缺口报告 `/tmp/opencode/gap_probe.py`、`gap_probe2.py`（按新语义预期更新
  断言/输出）确认 Case A-D 与 MI 探针不再复现；cargo test/clippy/fmt 全绿。
- 回滚按显式文件清单（禁止工作区级 `git restore .`）；每个子项独立可回退：300 双模式、RFC 5780
  三处、MI 截断分别提交或至少独立测试覆盖。
- 质量门禁：`cargo test --all-features`（若环境允许）、`cargo clippy --all-targets --all-features`、
  `cargo fmt --check`、`git diff --check`、CI 成功；任务完成更新 spec 并归档。
