# RFC SHOULD/边缘兼容补齐

## Goal

补齐标准 STUN 服务端剩余的低风险 SHOULD 与兼容边缘：提供显式 opt-in 的 RFC 3489 经典客户端
兼容；满足 RFC 8489 §11 的 DTLS 无 magic cookie 请求 500 行为；收紧认证相关属性的长度/UTF-8
边界并对齐文档中的已知偏离口径。**默认（不给新 flag）路径的响应字节、监听集合、指标与既有
P1/P2/RFC 8489/安全监听语义完全不变**；不新增运行期依赖。

## Requirements

### 1. RFC 3489 经典客户端兼容（opt-in）

- 新增开关 `--rfc3489-compat`（以及 `RSTUN_RFC3489_COMPAT` env 映射，遵循既有 CLI 优先/空值忽略/
  非法值失败规则），**默认关闭**。关闭时无 magic cookie 或 cookie 错误的请求仍按现状丢弃，
  `BadCookie` 解析错误与默认字节冻结保持不变。
- 开启后，仅在**普通明文 UDP 监听**上接受结构合法的 RFC 3489 Binding 请求（无正确 magic
  cookie，按经典 128-bit transaction id 解析）。经典成功响应必须：
  - 把请求里位于 `magic cookie` 位置的 4 字节原样复制到响应同一位置（RFC 5389 §12.2），并
    原样回显请求的 16 字节经典 transaction id 区域（字节 4..20）；
  - 只带 `MAPPED-ADDRESS`（不输出 `XOR-MAPPED-ADDRESS`），不附加现代兼容开关产生的
    `SOFTWARE` / `FINGERPRINT` / RFC 5780 属性（`--mapped-address`、`--fingerprint`、
    `--no-software-attribute` 只作用于现代路径）。
  - 未知 comprehension-required 属性按经典帧返回 `420` + `UNKNOWN-ATTRIBUTES`；非 Binding
    的经典 request 返回经典帧的 `400`；经典 indication/response 静默丢弃；畸形包仍按现有
    错误路径丢弃并计数。
- 经典兼容是未认证的基础 STUN server 能力：`--rfc3489-compat` 与任何鉴权配置、`--turn`
  或 `--alternate-server`（含 `--alternate-allow-anonymous`）组合时必须**启动失败**并说明原因，
  不得绕过已配置的鉴权。其他现代开关（`--tcp`、限速/反射防护、`--no-software-attribute` 等）
  可共存；经典兼容只作用于 UDP，TCP/TLS/DTLS 上无 cookie 请求不按 RFC 3489 处理。
- 经典路径仍经过既有 UDP 准入/限速与在途计数，统计口径沿用现有 `received`/`answered`/
  `ignored`/`dropped`/`error`；不影响默认路径响应字节。

### 2. DTLS 无 magic cookie 请求（RFC 8489 §11）

- 独立 STUN DTLS 与 TURN DTLS 监听在**已建立的 DTLS 会话**内收到无 magic cookie 的 STUN
  请求（header 结构合法、class 为 Request）时，必须返回 `500 Server Error`（标准 STUN
  header，带 magic cookie 与请求的后 12 字节 transaction id，method 取自请求）；无 cookie 的
  indication 静默丢弃（不响应）；无法识别为 STUN 或畸形报文维持现有错误计数/丢弃路径。
- `--rfc3489-compat` 绝不作用于 DTLS；即使开启该开关，DTLS 上无 cookie 请求仍按本项回 500。
- 只改变无 cookie 的 DTLS 边缘报文，不放宽现代 STUN 解析（`parse` 仍拒绝 `BadCookie`），
  不改变 DTLS 正常请求/鉴权/TURN 语义与默认响应字节。

### 3. 认证属性长度/UTF-8 边界

- 按 RFC 8489 §14 明确边界：用户名 **少于 509 UTF-8 字节**（`USERNAME`），`REALM` / `NONCE` /
  `SOFTWARE` / reason phrase 少于 128 字符；实现仍能解析帧到最大属性长度但在认证判定中按值无效
  处理。
- 启动期校验配置：
  - `--realm` 非空且字符数少于 128（现有非空规则保留）；
  - `--auth-user` / `--auth-file` 的每个用户名 UTF-8 字节数少于 509（空用户名规则保留）；
  - 违反时启动失败并给出明确错误，不静默截断。
- 运行期认证：
  - 认证请求中的 `USERNAME` / `USERHASH`（长度已固定 32 字节）/ `REALM` / `NONCE` 值无效
    （长度超限或非 UTF-8 / 字符数超限）一律按**值错误 401**（不是 400、不是 420、不丢弃），
    保留现有缺失属性→400、nonce 无效→401、bid-down→400、MAC→401、过期→438 的既有判定顺序与
    合法值行为；默认未配置凭据时不额外解析认证属性，字节不变。
- 服务端生成的 `SOFTWARE`、ERROR-CODE reason 文案须满足少于 128 字符约束（增加测试锁定）。
- 补齐 RFC 8489 边缘测试：`USERHASH` + legacy MD5 分支可认证（200，响应 `MESSAGE-INTEGRITY`）；
  `USERHASH` + 显式 MD5 协商仍 401；`MESSAGE-INTEGRITY-SHA256` 只接受完整 32 字节（16/24/28
  字节截断值 401，因本服务未声明允许截断）。

### 4. 文档与规格口径对齐

- 更新协议文档/README/FAQ/鉴权/CLI/检查脚本与后端规格：
  - 记录 `--rfc3489-compat` / `RSTUN_RFC3489_COMPAT`、经典响应的 cookie 复制与仅
    `MAPPED-ADDRESS` 语义、与 `--mapped-address` 的区别（后者只是现代响应多带旧属性，不接受
    RFC 3489 客户端）、与鉴权/TURN/`--alternate-server` 的互斥。
  - 记录 DTLS 无 cookie 请求 500（RFC 8489 §11）及 `--rfc3489-compat` 不适用于 DTLS。
  - 记录属性长度/UTF-8 边界与 `USERHASH`/legacy MD5、MI-SHA256 截断的行为。
  - 修正“不支持的 method 回 400”的规范口径：RFC 5389 §7.3 / RFC 8489 §6.3 要求基础检查失败
    静默丢弃；本服务为可观测性与 TURN/`--fingerprint` 一致性**有意返回 `<method> Error
    Response 400`**，作为已登记偏离并修正文档中错误的章节引用。
  - 说明 `--no-software-attribute` 已满足 RFC 8489 §16.1.2 的“SOFTWARE 使用可配置”SHOULD
    （值固定为 `rstun/<version>`，不新增自定义字符串开关）。
  - 登记未实现边界：不支持 domain 形式 `ALTERNATE-SERVER` / `ALTERNATE-DOMAIN`；TLS/DTLS
    重定向假设同一证书域；RFC 8265 OpaqueString 仍未实现。
- 测试计数、`docs/interop-matrix.md`（如新增证据）、`README.md`、`docs/book/src/*` 与
  `.trellis/spec/backend/{protocol-errors,auth,ops,abuse-guard,quality-gates,index,turn?}.md`
  按实际行为同步；`script/ci/check-docs.sh --no-build` 全绿，不绕过门禁。

## Out of Scope

- 不把 RFC 3489 经典兼容设为默认开启；不改变默认（无新 flag）监听/响应字节/指标/env 行为。
- 不实现可自定义 `SOFTWARE` 字符串、domain 形式 `ALTERNATE-SERVER`、`ALTERNATE-DOMAIN`、
  OpaqueString/PRECIS 规范化、OAuth、ACME/OCSP、DTLS ALPN 扩展、同端口协议嗅探、`--no-stun`
  或 `secure-stun` 解耦。
- 不改变既有 RFC 8489 鉴权语义、P1/P2 行为、TURN 中继语义、独立 STUN TLS/DTLS 监听基础行为与
  集群 ownership；不改 workflow/CHANGELOG 历史/发布历史；不新增运行期依赖。

## Acceptance Criteria

- [ ] `--rfc3489-compat` / `RSTUN_RFC3489_COMPAT` 映射/CLI 优先/空值/非法值测试通过；默认关闭时
      无 cookie/错 cookie 请求仍被丢弃且既有 `BadCookie`/字节冻结测试不变。
- [ ] 真实 UDP 测试覆盖：开启 `--rfc3489-compat` 后无 cookie Binding 请求得到经典成功响应
      （响应字节 4..20 与请求相同、含且仅含 `MAPPED-ADDRESS`、无 `XOR-MAPPED-ADDRESS`/
      `SOFTWARE`/`FINGERPRINT`）；未知必需属性回经典 420；非 Binding 回 400；indication 忽略；
      带鉴权/`--turn`/`--alternate-server` 时启动失败；`--mapped-address` 单独不接纳经典请求；
      TCP/TLS/DTLS 不按经典兼容处理。
- [ ] DTLS 测试覆盖独立 STUN DTLS 与 TURN DTLS：同一 DTLS 连接内发送无 cookie request 收到
      标准 `500 Server Error`（带 magic cookie/对应 method/transaction id），无 cookie indication
      无响应，正常 Cookie 请求/鉴权/TURN 语义未回归；畸形包仍丢弃计数。
- [ ] 长度/UTF-8 边界：启动期拒绝 `--realm` ≥128 字符、用户名 ≥509 字节（CLI 与 auth-file）；
      认证请求中边界值 508/509、127/128 字符与非 UTF-8 分别按合法/401（或配置拒绝）处理；
      `SOFTWARE`/reason 文案 <128 字符；`USERHASH`+legacy MD5、`USERHASH`+显式 MD5、
      MI-SHA256 16/24/28 字节测试通过。
- [ ] 文档/规格/README/check-docs 全绿并准确记录新 flag/env、经典响应、DTLS 500、属性边界、
      非 Binding 400 的已登记偏离、SOFTWARE 可配置口径、未实现边界；测试计数按实际同步。
- [ ] 门禁全绿：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
      `cargo test`、`cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check`；相关 interop/abuse/TURN lab 回归通过；独立冷复核通过后提交推送并归档。
