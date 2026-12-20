# 执行计划：P1 STUN 合规修复

顺序：`300 Try Alternate → RFC 5780 三处 → MI 后属性`（每步跑相关测试，再一并跑全量门禁）。
实现前状态：`planning`，需先 review 通过并 `task.py start` 才改代码。

## 0. 开工准备

- [ ] 运行 `python3 ./.trellis/scripts/task.py start stun-p1-compliance`（review 通过后）。
- [ ] 读来源与规格：缺口报告两份子报告、`.trellis/spec/backend/{protocol-errors,auth,abuse-guard}.md`、
      `docs/book/src/{protocol,auth,nat-discovery,cli}.md`。
- [ ] 确认工作区干净：`git status --short`；显式文件提交，禁止 `git add -A` / 工作区级回滚。

## 1. 300 Try Alternate 双模式

- [ ] `src/main.rs` `Args` 新增 `--alternate-allow-anonymous`（bool）；`src/ops.rs` 加 env 映射与
      overlay/测试；`ServerContext` 加字段。
- [ ] 启动校验：匿名 flag 需 `--alternate-server`；严格模式 `--alternate-server` 需已配置鉴权
      （`auth.is_some()`），否则启动失败并输出清晰文案；启动日志标明模式；同步更新测试构造。
- [ ] `decide()`：严格模式把 300 移到认证成功之后、420 之前，`seal_answer` 签名；匿名模式保留
      认证前未签名 300；两模式都做同址族筛选（不同族不发送 300，继续普通 Binding）。
- [ ] `reflect_guard`：严格/匿名估算与实发一致（严格取 signed 300 与 challenge 上界）；更新
      `alternate_server_answer_is_what_the_reflection_guard_estimates` 等测试。
- [ ] 更新/新增单测：
  - `redirect_wins_over_authentication` 改为严格语义（无凭据 401）与匿名 opt-in 旧行为两条；
  - 严格模式有效长期/短期凭据 → signed 300（验签成功、带 ALTERNATE-SERVER、无 XOR-MAPPED）；
  - 启动校验（无鉴权拒绝、匿名 flag 单独拒绝）、同址族（v4 目标 + v6 源不发 300）；
  - 默认开关关闭路径字节冻结不变；`ops` env 测试。
- [ ] 运行：`cargo test -q alternate_server`、`cargo test -q redirect_`、`cargo test -q ops::`
      （必要时全量 `cargo test`）。

## 2. RFC 5780 三处

- [ ] MAPPED-ADDRESS：`decide` 中 `mapped_address = context.mapped_address || addresses.is_some()`；
      `reflect_guard` 同表达式，避免估算偏差。
- [ ] CHANGE-REQUEST 420：在 `decide` 认证/300 之后构造未知属性列表时，对 UDP 且
      `change_request(...).is_some()` 且 `context.changed_socket(local, req).is_none()` 的情况加入
      `ATTR_CHANGE_REQUEST`，沿用 420 构造 + `seal_answer`；同步 420 单测（认证/未认证、plan 外
      socket、联邦）。
- [ ] TCP：`Plan::tcp_listeners()` 返回四地址并更新注释；`bind()` 绑定四 TCP；确认
      `--alt-listen --tcp` 真实连接 `OTHER-ADDRESS` 可达；更新绑定数量与相关单测；联邦 TCP 仍不带
      5780 属性。
- [ ] 更新/新增单测：
  - `--alt-listen` 响应属性同时含 0x0001 与 0x0020；普通 socket/未开 5780 仍不带（含冻结测试）；
  - 无 plan / 非 plan socket 的 UDP CHANGE-REQUEST → 420 + UNKNOWN-ATTRIBUTES(0x0003)；
    TCP 仍忽略并沿连接 200；非 plan 普通 Binding 仍 200；
  - `bind` 四 TCP listener、TCP `OTHER-ADDRESS` 可达；既有 `tcp_ignores...` / smoke 断言更新。
- [ ] 更新 `docs/book/src/protocol.md`、`nat-discovery.md` 相关段落；运行相关单测 +
      `cargo test -q rfc5780` / `change_request` / `tcp_`。

## 3. MI 后属性忽略

- [ ] `src/protocol.rs` 增加有效属性视图（首个 MI/MI-SHA256 截断 + RFC 8489 例外）；让
      `unknown_attributes`、`padding_len`、`response_port`、`change_request` 及 CHANGE-REQUEST 存在性
      判断使用该视图；保持 `attributes()` 原始迭代供指纹/完整性原始字节校验。
- [ ] `src/auth.rs` `attribute()` 改用有效视图；检查 `password_algorithm`、`integrity_overhead`
      等依赖；`verify_integrity` 原始扫描不动。
- [ ] 更新/新增单测：
  - `protocol`：MI 后未知必需属性被忽略；MI 后 `PADDING`/`RESPONSE-PORT`/`CHANGE-REQUEST` 不生效；
    无 MI 时 MI-SHA256 后仅 FINGERPRINT 例外；MI 后 MI-SHA256 仍被识别；
  - `auth`：MI 后伪造 USERNAME/REALM/NONCE 不生效；有效签名请求 + MI 后垃圾属性仍 200 且签名；
  - `main`：`MI + 0x0033` 未开鉴权 200；开鉴权有效签名 → 200 并签名；`FINGERPRINT` 例外/末位校验保持。
- [ ] 更新 `docs/book/src/protocol.md` / `auth.md` 的 MI 后忽略说明；运行相关单测 + 全量
      `cargo test`。

## 4. 文档与规格收敛

- [ ] 更新 `docs/book/src/{protocol,auth,nat-discovery,cli}.md`、如需 `README.md`：
  - 300 双模式（默认严格签名/同址族、`--alternate-allow-anonymous` 显式偏离、启动校验）；
  - RFC 5780 三处（MAPPED-ADDRESS、CHANGE-REQUEST 420、TCP 四 listener/§3.1 vs §3.2）；
  - MI 后属性忽略（RFC 5389 §15.4 / RFC 8489 §9 例外）；
  - RFC 支持子集/错误码矩阵/判定顺序/放大面表同步实际行为。
- [ ] 更新 `.trellis/spec/backend/protocol-errors.md`（300 契约/顺序）、`auth.md`（判定顺序与 300
      签名）、`abuse-guard.md`（300 估算/防护域）；检查其它互引用。
- [ ] 运行 `bash script/ci/check-docs.sh --no-build`（或脚本要求的最小构建方式）；确认 CLI help 片段、
      参数名/环境变量/链接检查通过。

## 5. 门禁、探针与归档

- [ ] 全量验证：`cargo fmt --check`、`cargo clippy --all-targets --all-features`（或仓内既有 CI 口径）、
      `cargo test --all-features`（或 `cargo test` + full 特性）、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check`。
- [ ] 只读探针复跑（`/tmp/opencode/gap_probe*.py` 按新语义核对）：
      `--alt-listen` 响应含 0x0001；无 plan CHANGE-REQUEST 回 420；300 严格模式需凭据且 signed；
      TCP `OTHER-ADDRESS` 可连；`MI + 0x0033` 不再 420。
- [ ] 冷复核（独立 subagent 只读挑错 + 跑验收）；修复后提交（显式文件清单，仅 `git add -- <paths>`），
      推送 `main` 并等 CI 成功；更新任务 AC 勾选，`task.py archive` 归档并验证归档 CI。
- [ ] 回滚点：按子项显式文件恢复（`git restore -- <file...>`），禁止 `git reset --hard` / `git clean`。

## 验证命令清单

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings   # 若仓内 CI 口径不同则按其为准
cargo test
cargo test --all-features
bash script/ci/check-docs.sh --no-build
git diff --check
```
