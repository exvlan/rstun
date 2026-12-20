# 验证记录：P1 STUN 合规修复

- **日期**：2026-12-20
- **实现提交**：`231bdaa fix(stun): 修复 300 / RFC 5780 / MI 后属性 P1 合规缺口`
- **规划提交**：`22e6800 docs(task): 规划 P1 STUN 合规修复`
- **验收口径**：见 `prd.md`、`design.md`、`implement.md`

## 1. 实现内容摘要

- **300 Try Alternate 双模式**：默认严格（仅在鉴权成功后发送、按请求完整性属性签名、目标与请求源同址族；
  无鉴权配置启动拒绝；配置校验先于端口绑定）；新增 `--alternate-allow-anonymous`（含
  `RSTUN_ALTERNATE_ALLOW_ANONYMOUS`）保留已登记 RFC 偏离的 legacy 未签名 pre-auth 300。
- **RFC 5780 三处**：RFC 5780 响应必带 `MAPPED-ADDRESS`；无 plan/非 plan socket 的 UDP
  `CHANGE-REQUEST` 回 `420 + UNKNOWN-ATTRIBUTES(0x0003)`（认证响应签名）；单实例
  `--alt-listen --tcp` 绑定四个 TCP listener 使 `OTHER-ADDRESS` 可达（联邦 TCP 仍不带 5780 属性）。
- **MI 后属性忽略**：`effective_attributes` 按 RFC 5389 §15.4 / RFC 8489 §9 在首个 MI/MI-SHA256
  处截断（保留 MI-SHA256 / FINGERPRINT 例外），覆盖 unknown/认证字段/PADDING/RESPONSE-PORT/
  CHANGE-REQUEST/完整性 overhead；`verify_integrity` 与 FINGERPRINT 原始扫描不变。
- **反射防护**：`REFLECT_ALLOWANCE` 32→48（RFC 5780 响应固定多 12B `MAPPED-ADDRESS`）；
  严格模式 300 估算取 signed 300 与 401 challenge 较大者；lab/文档/spec 同步。
- **文档/规格/互操作**：更新 `docs/book/src/{protocol,auth,nat-discovery,cli,rate-limit}.md`、
  `README.md`、`docs/interop-matrix.md`、`script/lab/*`、`.trellis/spec/backend/{protocol-errors,auth,abuse-guard,index}.md`。

## 2. 冷复核

- 第一轮 `trellis-check`：1 Blocking（interop probe 未传 `--alternate-allow-anonymous`）+
  2 Should-fix（启动校验顺序、文档缺短期凭据口径）+ 2 Nit（rate-limit TCP 示例字节数、联邦
  MAPPED-ADDRESS 断言缺失）。
- 全部修复并第二轮复验：**0 Blocking / 0 Should-fix / 1 既有 Nit**（interop 探针日志与服务器
  日志同名导致文档计数与真实日志行差 1，属既有问题、不影响退出码与 19/19 通过；未在本任务扩大范围修复）。
- 第二轮复验关键命令与结果（子代理亲自执行，主会话复核 `cargo test`/`check-docs` 亦通过）：
  - `cargo fmt --check`：退出 0
  - `cargo clippy --all-targets --all-features -- -D warnings`：退出 0，无 warning
  - `cargo test`：`351 passed; 0 failed`（主会话复跑一致）
  - `cargo test --all-features`：`360 passed; 0 failed`
  - `bash script/ci/check-docs.sh --no-build`：`✓ 文档与实现一致`（23 markdown / 2 help 片段 /
    53 flags / 20 metrics）
  - `bash script/lab/rstun-interop.sh probe`：通过 19 项（含 `probe/alternate` legacy 匿名断言）
  - `bash script/lab/rstun-abuse.sh --no-build`：10 组全部通过
  - `git diff --check`：退出 0
- 手工/测试探针确认：`--alt-listen` 响应含 `MAPPED-ADDRESS`（88B）；无 plan UDP
  `CHANGE-REQUEST` → 420+UNKNOWN(0x0003)；严格 300 无凭据 401/有效凭据签名 300（外部 Python 重算
  HMAC-SHA1 验签通过）；TCP 四地址可达；`MI + 0x0033` 正常 200、单独 `0x0033` 仍 420。

## 3. CI

- 实现提交 `231bdaa`：CI `50589948324` success，Docs `50589948322` success，
  Schedule guard `50589948262` success。
- 归档提交：归档后验证（见任务归档提交 CI）。
