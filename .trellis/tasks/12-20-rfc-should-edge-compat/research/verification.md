# RFC SHOULD/边缘兼容补齐验证记录

日期：2026-12-21
任务：`.trellis/tasks/12-20-rfc-should-edge-compat`

## 实现摘要

- **RFC 3489 经典兼容（显式 opt-in）**：新增 `--rfc3489-compat` / `RSTUN_RFC3489_COMPAT`
  （默认关闭）；仅普通明文 UDP 上接受结构合法的无 magic cookie Binding 请求。
  `protocol::parse_classic` 保留请求 `bytes[4..8]` cookie 与 `bytes[8..20]` transaction id，
  经典成功响应原样复制 `bytes[4..20]` 且只带 `MAPPED-ADDRESS`（无 XOR/SOFTWARE/FINGERPRINT/
  RFC 5780）；经典 420/400、indication/response 忽略、畸形丢弃计数；经典路径不经过
  `finalize_decision`，限速/准入/统计复用 UDP 路径；与鉴权、`--turn`、`--alternate-server`/
  `--alternate-allow-anonymous` 组合启动失败。按 RFC 5389 §12.2，经典帧里的
  `RESPONSE-ADDRESS (0x0002)` 与 `CHANGE-REQUEST (0x0003)`（按属性存在判定，含畸形/重复值）
  均作为未知 comprehension-required 属性回经典 420 + `UNKNOWN-ATTRIBUTES`（首见顺序、去重）。
  默认关闭时 `BadCookie`/响应字节冻结完全不变；`--mapped-address` 单独不接纳经典客户端。
- **RFC 8489 §11 DTLS 无 cookie**：独立 STUN DTLS 与 TURN DTLS 在已建立 DTLS 会话内识别结构
  合法的无 cookie request，返回标准 40 字节 `500 Server Error`（带 MAGIC_COOKIE、请求 method、
  `bytes[8..20]` transaction id）；无 cookie indication 静默丢弃；带正确 cookie/畸形/response
  保持原路径；`--rfc3489-compat` 不影响 DTLS。TURN DTLS 500 经既有 writer 发送且不改变会话
  注册/释放/正常 TURN/Binding 分发。
- **认证属性长度/UTF-8 边界**：新增 `auth::USERNAME_MAX_BYTES = 509`（判定 `<509`）与
  `auth::TEXT_MAX_CHARS = 128`（按 Unicode 字符数判定）；启动期校验 `--realm` 非空且 <128
  字符、`--auth-user`/`--auth-file` 用户名 <509 UTF-8 字节（违反启动失败、不截断）；运行期
  short/long 认证中 `USERNAME`/`REALM`/`NONCE` 超限或非 UTF-8 按值错误 401（保留缺失→400、
  nonce→401、bid-down→400、MAC→401、过期→438 顺序与合法值行为）；未配凭据不额外解析。
  补齐 `USERHASH` + legacy MD5 → 200 + `MI`、`USERHASH` + 显式 MD5 → 401、`MI-SHA256`
  16/24/28 字节截断 → 401；锁定所有服务端 `SOFTWARE` 与 STUN/TURN ERROR-CODE reason 均
  <128 字符。
- **文档/规格/README**：同步 `docs/book/src/{cli,protocol,auth,faq,nat-discovery,rate-limit}.md`、
  `README.md`、`.trellis/spec/backend/{protocol-errors,auth,ops,abuse-guard,turn,quality-gates,index}.md`；
  `cli.md` help 片段与真实二进制逐 token 一致；登记非 Binding 400 的已知偏离（RFC 5389 §7.3 /
  RFC 8489 §6.3 基础检查要求静默丢弃，本服务有意返回 `<method> Error Response 400`）、
  `SOFTWARE` 可配置口径（`--no-software-attribute`）、未实现边界（domain 形式
  `ALTERNATE-SERVER`/`ALTERNATE-DOMAIN`、OpaqueString 等）；测试计数同步为 lean **406** /
  full **429**。无新增运行期依赖，未改 workflow/CHANGELOG/TURN/安全监听既有语义。

## 冷复核

1. 首轮 `trellis-check`：**1 Blocking / 1 Should-fix / 7 Nit**。
   - Blocking：`decide_classic` 仅用现代 `unknown_attributes`，`CHANGE-REQUEST (0x0003)` 被
     现代已知表放过而回 200（RFC 5389 §12.2 要求按未知必需属性回错误）→ 改为按属性存在合并
     `CHANGE-REQUEST` 与未知列表（首见顺序、去重），补真实 UDP 测试
     `rfc3489_compat_treats_change_request_and_response_address_as_unknown`（合法/空值/重复
     CHANGE-REQUEST、RESPONSE-ADDRESS、组合与去重）。
   - Should-fix：`docs/book/src/protocol.md` 表格插入经典行后下一行「同上」错指经典请求 →
     经典行后移、现代 RFC 5780 行改显式主语并补 420 已知属性表例外说明。
   - Nit：auth spec 测试编号重复顺延；`src/auth.rs` SOFTWARE 注释 §14.12→§14.14；
     不支持 method 源码注释口径同步；TURN DTLS cookieless 测试置 `rfc3489_compat: true`；
     reason <128 字符断言覆盖 TURN 文案；abuse-guard 经典帧/reflect_guard 表述精确化；README
     显式点名 `RSTUN_RFC3489_COMPAT` 并补覆盖说明/计数。
2. 二次 `trellis-check`：**0 Blocking / 0 Should-fix / 0 Nit**；额外真实 UDP 探针确认经典
   `CHANGE-REQUEST` → 0x0111/420 `[0x0003]`、空值/`RESPONSE-ADDRESS`/组合与去重均正确，
   现代 `change_request` 回归 12/12 通过；新增经典测试连续跑 3 次均通过；README 406/429 与
   实测一致。

## 验收命令结果

```text
cargo fmt --check                                        → exit 0
cargo clippy --all-targets --all-features -- -D warnings → 无警告，exit 0
cargo clippy --all-targets -- -D warnings (lean)         → 无警告，exit 0
cargo clippy --all-targets --features tls -- -D warnings → 无警告，exit 0
cargo test                                               → 406 passed; 0 failed
cargo test --all-features                                → 429 passed; 0 failed
bash script/ci/check-docs.sh --no-build                  → ✓ 23 markdown / 2 help / 58 flags / 20 metrics
git diff --check                                         → exit 0
```

决定性测试抽查（主会话与冷复核均实际运行）：

```text
cargo test --all-features rfc3489_compat_treats_change_request_and_response_address_as_unknown
→ 1 passed（连续 3 次通过）

cargo test --all-features stun_dtls_cookieless_request_gets_500_and_ignores_indication
→ 1 passed
```

Lab 回归：

```text
bash script/lab/rstun-interop.sh probe --no-build   → 19 项全绿
bash script/lab/rstun-interop.sh auth --no-build    → 1 项全绿（长期凭据 401 → legacy MI / 显式 MI-SHA256）
bash script/lab/rstun-abuse.sh --no-build           → 全部通过
bash script/lab/rstun-turn.sh --tls --dtls          → 10 passed / 0 failed / 0 skipped
```

## 边界与遗留说明

- RFC 3489 兼容保持 opt-in：默认关闭时无 cookie/错 cookie 请求仍按 `BadCookie` 丢弃；仅普通
  明文 UDP，TCP/TLS 不适用，DTLS 按 RFC 8489 §11 回 500。与鉴权/`--turn`/`--alternate-server`
  互斥，避免绕过已配置鉴权。
- 不支持的 method 仍有意返回 `<method> Error Response 400`（与 RFC 5389 §7.3 / RFC 8489
  §6.3 基础检查“静默丢弃”的已知偏离，已文档化）；`SOFTWARE` 通过
  `--no-software-attribute` 满足可配置 SHOULD（固定值，无自定义字符串）。
- 未实现 domain 形式 `ALTERNATE-SERVER` / `ALTERNATE-DOMAIN`、OpaqueString/PRECIS 规范化、
  DTLS ALPN 扩展、同端口嗅探等已在文档登记；默认路径字节/监听/指标/env 行为不变。
- 所有测试与 lab 均通过，无已知阻塞项；修复轮无未解决风险。
