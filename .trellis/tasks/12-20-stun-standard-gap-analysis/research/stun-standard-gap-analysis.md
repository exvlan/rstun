# 标准 STUN server 缺口盘点（RFC 5389/8489 + RFC 5780 + coturn 分层）

- **Date**: 2026-12-20
- **Base**: 当前工作树（`26.410.111` 后；`Cargo.toml` 为 `26.410.111`，`target/debug/rstun --version` 探针记录为 `rstun 26.410.110` 系构建时版本串滞后、未重新编译，源码行为与当前树一致）
- **范围**: 只读研究；STUN Binding / NAT behavior discovery 侧；TURN（RFC 8656/6062）仅做边界标注
- **详细子报告**：
  - [RFC 5389 / RFC 8489 / RFC 5780 对照](rfc-stun-gap-analysis.md)（完整逐项表、RFC 章节、源码/测试证据、探针原始输出）
  - [coturn STUN 侧能力对照](coturn-stun-gap-analysis.md)（coturn 4.6.1 / master `d7b717e` 版本差异、配置/行为对照表）

## 1. 结论摘要

当前 `rstun` 的 STUN 基础能力完整、默认路径有字节冻结与大量测试保护；但**对照 RFC 标准并非完全合规**：
存在若干可复现的 MUST 级缺口（P1），主要集中在 `300 Try Alternate` 安全语义、RFC 5780 三个细节、
`MESSAGE-INTEGRITY` 后属性处理；另有 RFC 8489 短期 `MESSAGE-INTEGRITY-SHA256` 属当前范围声明（仅 §9.2）外的补强（P2 口径决策）。
相对 coturn 的功能面差距较小，主要是可选的兼容/运维开关（响应 `FINGERPRINT`、`SOFTWARE` 可关闭、
独立 STUN over TLS/DTLS、`secure-stun` 解耦等），不是 P0 级正确性问题。

### Top（建议优先处理）

| 优先级 | 缺口 | 关键证据 | 建议 |
| --- | --- | --- | --- |
| **P1** | `300 Try Alternate` 在鉴权前对任意 Binding 发送、且不带完整性保护，也不校验地址族 | `src/main.rs:2410-2426`、`src/protocol.rs:705-722`、测试 `redirect_wins_over_authentication`（`src/main.rs:9515`）；RFC 5389 §15.6/§11/§15.11、RFC 8489 §14.8/§10 | RFC 要求请求带有效凭据 + MI/MI-SHA256，300 必须签名且与请求同址族；若产品坚持匿名重定向，应显式登记为 RFC 冲突的已知偏离（当前未登记） |
| **P1** | RFC 5780 三处：`--alt-listen` 响应缺 `MAPPED-ADDRESS`；无第二地址时 `CHANGE-REQUEST` 回 200 而非 420；TCP `OTHER-ADDRESS` 指向未监听端口 | `src/protocol.rs:601-610`、`src/main.rs:2595-2598`、`src/rfc5780.rs:141-152`、`src/main.rs:2612-2616`；测试 `tcp_ignores_change_request...` 固化不可达地址；RFC 5780 §6/§3.1/§6.1 | 按 RFC 5780 补齐（仅影响 alt/联邦与显式 CHANGE-REQUEST 路径，可保护默认冻结字节）；TCP 要么补四地址监听，要么不发不可达 5780 属性并修正文档 |
| **P1** | `MESSAGE-INTEGRITY` / `MESSAGE-INTEGRITY-SHA256` 之后的属性未按 MUST 忽略 | `src/protocol.rs:472-483`、`src/auth.rs:978-984`；本次探针 `MI + 0x0033` → 420；RFC 5389 §15.4、RFC 8489 §9 | 在解析/认证查找处按 MI/MI-SHA256 位置截断（保留 FINGERPRINT），补认证开启场景单测 |
| **P2（口径决策；若宣称完整 RFC 8489 则升 P1）** | RFC 8489 短期凭据 `MESSAGE-INTEGRITY-SHA256` 未实现；双完整性属性响应选择有边缘偏差 | `src/auth.rs:387-408`（短期仅 HMAC-SHA1）、`src/auth.rs:520-538,801-822`；RFC 8489 §9.1.3/§9.2.4；README 只承诺 §9.2（`README.md:17-19`） | 当前范围声明未覆盖，不构成对现有承诺的违约；补齐短期 SHA256 与响应只回匹配属性的语义，或明确把支持矩阵缩到「仅 §9.2 长凭证」并改文档 |
| **P1/P2（口径决策）** | 文档已登记「刻意不做」的 RFC 8489 MUST 偏离：nonce cookie/security-feature 位、nonce 不绑源端口 | `src/auth.rs:740-783`、`docs/book/src/protocol.md:159-163`；RFC 8489 §9.2/§9.2.4/§18.1 | 与 `300` 同属「是否宣称 RFC 8489 合规」决策：补齐，或在协议文档明确标为「与 RFC MUST 冲突的已知偏离」 |
| **P2（coturn 对等/可选）** | coturn STUN 兼容/运维项：响应 `FINGERPRINT`、`SOFTWARE` 可关闭、STUN over TLS/DTLS 独立能力/ALPN、`secure-stun` 解耦、`--no-stun`/传输开关等 | 见 [coturn 对照 §2–§3](coturn-stun-gap-analysis.md) | 多数非 RFC MUST；优先小改动：响应 `FINGERPRINT`（opt-in）、`SOFTWARE` 开关（opt-in 保持默认字节冻结）、补 Binding over TLS/DTLS 测试 |

> 说明：RFC 5389 §8 / RFC 8489 §7 的 `FINGERPRINT` 是**可选机制**（usage 决定何时使用），
> 因此「响应不输出 FINGERPRINT」是 coturn 对等/互操作候选，不是 MUST 违规；当前缺口清单优先按
> RFC MUST 排序，再列 coturn 对等项。

## 2. 分层对照摘要

### 2.1 RFC 5389 / RFC 8489（STUN 协议标准）

已支持并有证据的主干：20 字节头/类型编码/TLV 裁剪、`XOR-MAPPED-ADDRESS`、`ERROR-CODE` 与
300/400/401/420/438/500、未知属性 420、短期/长期/REST 认证、长期 `MD5`/`SHA256` key 派生、
`USERHASH`/`PASSWORD-ALGORITHM(S)` 基础、`FINGERPRINT` 校验（opt-in）、RFC 5769 向量、UDP/TCP
分帧、反射防护等（完整表见 [rfc-stun-gap-analysis.md](rfc-stun-gap-analysis.md#rfc-5389--rfc-8489-对照表)）。

真实缺口/待验证项（摘要）：

| 状态 | 项目 | 证据与依据 |
| --- | --- | --- |
| 真实缺口（P1） | `300 Try Alternate` 未鉴权/未签名/不同址族 | 上文 Top 表；RFC 5389 §15.6/§11/§15.11、RFC 8489 §14.8/§10 |
| 真实缺口（P1） | MI 后属性未忽略 | 上文 Top 表；RFC 5389 §15.4、RFC 8489 §9 |
| 范围外补强 / 口径决策（P2；宣称完整 RFC 8489 则升 P1） | 短期 `MI-SHA256` 缺失；双完整性响应选择 | 上文 Top 表；RFC 8489 §9.1/§9.2.4；README 仅承诺 §9.2 |
| 刻意不做但与 MUST 冲突（P1/P2） | nonce cookie/security-feature 位、nonce 仅绑 IP 不绑 port | `docs/book/src/protocol.md:159-163`、`src/auth.rs:740-783`；RFC 8489 §9.2/§9.2.4/§18.1。文档引用的 §9.2.3 与原文位置有偏差 |
| 刻意不做（术语滞后） | SASLprep 未实现；RFC 8489 已改 OpaqueString/PRECIS | `docs/book/src/protocol.md:164-166`、`src/auth.rs:21`；建议至少改文档口径并说明影响 |
| 真实缺口（RFC SHOULD 低优先 / 可选） | RFC 3489 无 magic cookie 共存未实现（当前定位选择不做）；`SOFTWARE` 不可配置 | `src/protocol.rs:294-310`；`src/main.rs:1763` 无 CLI 开关；RFC 5389 §12.2/§13/§16.1.2、RFC 8489 §11/§12/§16.1.2（§11 为 DTLS 上无 cookie MUST 500，§12 为 RFC 3489 SHOULD） |
| coturn 对等（RFC 可选，非缺口） | 响应 `FINGERPRINT` 不支持输出（仅请求校验） | `src/protocol.rs:594-643`；RFC 5389 §8/§15.5、RFC 8489 §7/§14.7 为 optional/MAY，非 MUST；coturn 4.6.1 `--fingerprint` 实测会加 `0x8028` |
| 待验证 | 不支持的 method 回 400 vs RFC §7.3 静默丢弃；认证检查顺序；USERHASH+MD5 边缘；属性长度上限；Appendix B.1 标准向量测试 | 见 [rfc-stun-gap-analysis.md §待验证](rfc-stun-gap-analysis.md#待验证证据不足仅文档或仅代码走读需补验证补测试) |

### 2.2 RFC 5780（NAT 行为发现）

已支持：四 socket 布局与 `--alt-listen`/`--alt-port` 校验、四条 `CHANGE-REQUEST` 翻转路径、
`RESPONSE-ORIGIN`/`OTHER-ADDRESS`（四 socket/联邦；普通 socket 不发）、`RESPONSE-PORT`、
`PADDING` 回显与安全上限、反射防护；集群 `--alt-peer` 联邦（有明确 UDP+IPv4/有向环/成员约束）。

| 状态 | 项目 | 证据与依据 |
| --- | --- | --- |
| 真实缺口（P1） | `--alt-listen` Binding 响应缺 `MAPPED-ADDRESS`（需 `--mapped-address` 才发） | `src/protocol.rs:601-610`、`src/main.rs:2548-2554`；RFC 5780 §6.1 MUST include both `MAPPED-ADDRESS` and `XOR-MAPPED-ADDRESS`；本次探针确认 |
| 真实缺口（P1） | 无第二地址/非 plan socket 的 `CHANGE-REQUEST` 回 200 而非 420 | `src/main.rs:2595-2598`；RFC 5780 §6；本次探针确认 |
| 真实缺口（P1） | TCP `OTHER-ADDRESS` 指向未监听 TCP 的 alt 端口 | `src/rfc5780.rs:141-152`、`src/main.rs:2612-2616`；RFC 5780 §3.1/§6；本次探针 TCP 连接被拒 |
| 有意偏离（已文档化） | `PADDING` 回显请求长度而非按出接口 MTU；反射防护开启时 `PADDING+RESPONSE-PORT` 400 可能降级丢包 | `docs/book/src/nat-discovery.md:94-100`、`docs/book/src/rate-limit.md:104-107`；RFC 5780 §6.1 SHOULD / §10；保留需在合规矩阵显式说明 |
| 范围/边界 | `--alt-peer` 联邦仅 UDP+IPv4、有向置换环、成员 `listen IP == cluster-peer IP`、对端不可达 500、联邦 TCP Binding 不带 5780 属性 | `docs/book/src/nat-discovery.md:125-207`、`src/rfc5780.rs`；非 RFC 完整实现，属明确约束 |
| 待验证/部署层 | SRV 发现、客户端 `CACHE-TIMEOUT`（正文未定义）、单 IP 不应经 SRV 宣传 | 见 [rfc-stun-gap-analysis.md RFC 5780 表](rfc-stun-gap-analysis.md#rfc-5780-对照表) |

### 2.3 coturn STUN 侧能力对照

coturn 基准：本机 `coturn 4.6.1-2` 运行时探测 + 官方 master 快照 `d7b717e`（文档记录；
master 未在本地运行，相关行为为待验证）。**无 P0 STUN 正确性缺口**。

| 状态 | 能力/项 | rstun 现状与证据 | 建议 |
| --- | --- | --- | --- |
| coturn 对等（RFC 可选，非缺口） | 响应侧 `FINGERPRINT`（`-f/--fingerprint`） | rstun 仅 `--check-fingerprint` 校验请求；`src/protocol.rs:594-643` 响应构造不含 FP；coturn 4.6.1 实测响应带 `0x8028` | P2 可选：加 opt-in 发送开关，并与 `--check-fingerprint` 关系写清 |
| RFC SHOULD 小项（coturn 对等） | `SOFTWARE` 关闭/隐藏（coturn 4.6.1 `--no-software-attribute`，master 默认关） | rstun 默认总带 `SOFTWARE: rstun/<version>`（`src/main.rs:1763,2551`），仅防护小探针省略 | P2：opt-in 关闭，默认保持冻结字节 |
| 部分支持/定位相关 | STUN over TLS/DTLS 独立部署与 ALPN | rstun TLS/DTLS 只在 `--turn` + full 构建 + 长期凭据下附带，无 ALPN/同端口嗅探；Binding over TLS/DTLS 缺专门测试（`src/main.rs:1275-1371,3892,4771`；`docs/book/src/turn.md:61-63`） | P2/P3：若要独立加密 STUN 则补；否则至少补测试并保持边界说明 |
| 部分支持（运维） | `secure-stun` 解耦（匿名 STUN + 认证 TURN） | rstun 配置凭据即对所有 Binding 强制认证（`src/main.rs:2438-2475`）；coturn 默认匿名、需 `--secure-stun` 才认证（4.6.1 实测） | P2/P3：可选开关；另修正 `docs/book/src/auth.md:70`/`faq.md:17` 的「与 coturn 一致」措辞 |
| 低频运维缺口 | `--no-stun`（TURN-only）、`--no-udp`/TCP-only 等传输开关 | rstun 默认 STUN-only；无 TURN-only、UDP 恒开（只能 `--tcp` 加开）（`src/main.rs:170-204,2011-2026`） | P3：视运维需求 |
| 语义扩展/低优先 | `--alternate-server` 多目标/分传输/TURN ALLOCATE 语义；`--mobility`（MICE） | rstun 只取第一个地址且对 Binding 回 300；无 mobility（`src/main.rs:1178-1180,2410-2426`；coturn 文档 `README.turnserver:603-645,287`） | P3/待验证；不要与 RFC 300 MUST 缺口混淆 |
| 非目标/边界 | OAuth/RFC 7635、Web-Admin/CLI/daemon/日志轮转、数据库/多租户/ACME/OCSP、TURN peer 配额/白黑名单等；RFC 3489 兼容属低优先 SHOULD 偏离但当前定位选择不做（不计入 Top 缺口） | `README.md:17-31` 范围声明（覆盖前者）；RFC 3489 见上表与 RFC 侧报告；多为 coturn 产品/运维/TURN 能力 | 不计入 STUN 缺口 |

> 正向项：rstun 的通用 STUN 限速/反射防护（`--rate-limit*`、`--reflect-*`、`--max-inflight`、
> `--allow/--deny`）比 coturn 文档可见的 STUN 侧防护更系统；默认关闭与 coturn 类似。

## 3. 明确不做 / 不算缺口

- 项目范围（`README.md:17-31`）：ACME/OCSP、租户/数据库/配置文件、小规模 STUN/TURN 定位。
- 鉴权状态限制（`docs/book/src/protocol.md:157-158`）：无用户数据库/按 realm 路由/nonce 黑名单。
- `500 Server Error` 不签名、`FINGERPRINT` 默认不校验、`ALTERNATE-SERVER` 仅 `ip:port` 单目标、
  `RESPONSE-PORT` 在 TCP 忽略、`PADDING` 回显长度策略（均已在 `protocol.md`/`nat-discovery.md` 声明）。
- RFC 5780 联邦的明确约束与 TURN（RFC 8656/6062）审计边界。
- coturn 的 TURN/多租户/数据库/OAuth/Web-Admin/CLI/daemon 等产品能力：非本仓 STUN 缺口。

## 4. 待验证与证据限制

- 本次聚焦静态源码/测试名/文档 + 临时只读探针（`/tmp/opencode/gap_probe.py`、`gap_probe2.py`）；
  未重跑全量 `cargo test`、完整 `script/lab/*`（测试/互操作结论以既有测试名与 CI 证据为据）。
- RFC 8489 Appendix B.1 标准测试向量、`USERHASH+MD5` 边缘、认证检查顺序、属性长度上限、
  不支持的 method 的 400/静默丢弃口径、RFC 5780 SRV/TCP 映射互操作：见子报告待验证清单。
- coturn master 选项（`--software-attribute`、`--rfc5780` 默认、`--unauthorized-ratelimit`、
  `--stateless-nonce*`、`--include-reason-string`、`--respond-http-unsupported` 等）未在本地运行
  master 验证；绑定测试/`--mobility`/coturn TLS/DTLS Binding/Prometheus 指标集为待验证。
- `docs/book/src/auth.md:70` / `faq.md:17` 的 coturn 对照描述需注明 `--secure-stun`（文档精度项）。

## 5. 建议的后续实现候选（未实施）

1. **P1：RFC 5780 合规三连**（集中改动、可单任务）——补 `MAPPED-ADDRESS`、`CHANGE-REQUEST` 420、
   TCP `OTHER-ADDRESS` 可达性或撤下不可达属性；同步文档/测试与探针。
2. **P1：300 Try Alternate 合规**——鉴权门、响应签名、同址族校验；先确认是否保留匿名重定向
   作为显式偏离（会影响 `redirect_wins_over_authentication` 等既有测试/文档）。
3. **P1：MI/MI-SHA256 之后属性忽略**——补单测与 RFC 8489 向量；**P2 口径决策：短期 `MI-SHA256`/响应完整性选择**（补齐，或在文档明确仅承诺 §9.2）。
4. **P1/P2：RFC 8489 nonce cookie/security-feature 位/源端口绑定口径决策**——补齐或文档明确标注
   MUST 冲突；同步 SASLprep → OpaqueString 术语。
5. **P2：coturn 对等小项**——响应 `FINGERPRINT`（opt-in）、`SOFTWARE` 关闭开关、补 Binding over
   TLS/DTLS 测试；**P3**：`secure-stun` 解耦、`--no-stun`、传输开关等。
6. **P2：文档/测试收敛**——`protocol.md` 的支持矩阵按事实收窄（当前「RFC 5389 全行为 / RFC 5780
   全量 / RFC 8489 鉴权扩展」措辞过满），补 RFC 8489 Appendix B.1 向量与上述待验证组合测试。

## 6. 来源

- 子报告：[rfc-stun-gap-analysis.md](rfc-stun-gap-analysis.md)、[coturn-stun-gap-analysis.md](coturn-stun-gap-analysis.md)
- RFC Editor 原文：RFC 5389（<https://www.rfc-editor.org/rfc/rfc5389.txt>）、RFC 8489
  （<https://www.rfc-editor.org/rfc/rfc8489.txt>）、RFC 5780（<https://www.rfc-editor.org/rfc/rfc5780.txt>）
- coturn 官方资料：master `d7b717e96cacdda9a187702619c2935ba73228c7`（2026-12-20 访问）的
  `README.turnserver` / `examples/etc/turnserver.conf`；本机 `coturn 4.6.1-2` 文档/man 与只读探测
- 仓库证据与逐项行号：两份子报告中的「仓库证据 / 来源清单」章节（均未改动源码）
