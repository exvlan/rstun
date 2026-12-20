# 执行计划：RFC 8489 STUN 鉴权合规补齐

顺序：nonce cookie/绑定与数据模型 → 短期 MI-SHA256 → 长期 bid-down/完整性选择/顺序 → TURN/探针/文档 → 全量门禁。
开工前状态：`planning`；须 review 通过并 `task.py start` 后才改代码。

## 0. 开工准备

- [ ] review 通过后 `python3 ./.trellis/scripts/task.py start rfc8489-auth-compliance`。
- [ ] 读 `prd.md` / `design.md`、`.trellis/spec/backend/{auth,protocol-errors,abuse-guard,ops,quality-gates}.md`、
      P1/P2 归档验证记录与缺口报告；确认 `git status --short` 干净。
- [ ] 明确只改任务相关文件、显式文件提交/回滚；不新增运行期依赖；不触碰无凭据默认字节冻结。

## 1. nonce cookie / 安全特性 / IP:port 绑定

- [ ] `src/auth.rs`：新增 cookie 常量（`obMatJos2` + 特性 `0x000003` → `obMatJos2AAAD`，
      按勘误 6290 位序）、nonce 35 字符布局与 v2 HMAC 输入（domain/features/expiry/family/IP/port/
      广告算法列表），`issue_nonce`/`check_nonce` 改 `SocketAddr`；校验 cookie 精确匹配、旧 22 字符
      nonce/篡改/错端口/错列表 → Invalid。
- [ ] `Auth::verify` / `rejection_response` / `unauthorized` / `stale_nonce` / `challenge_len`
      接口改 `SocketAddr`；`src/main.rs`、`src/turn.rs` 调用点传完整 `peer`，同步测试 helper。
- [ ] 单测：nonce 35 字符/前缀、同 IP 不同端口不同且交叉 401、跨实例互认、过期 438、篡改
      cookie/特性/列表/端口/tag 全 401、旧格式 401；更新既有 nonce 长度断言。
- [ ] 401/438 字节数/反射估算/challenge_len 随 +12 同步；检查 `REFLECT_ALLOWANCE=48` 与
      abuse/interop 预期。

## 2. 短期 MI-SHA256 与单一响应完整性属性

- [ ] `Identity` 改为单一 `key + integrity`（或等价单属性表示）；`seal` 只输出一个完整性属性；
      更新 main/turn/tests 所有构造与 `keys[0]` 访问。
- [ ] `verify_short_term`：存在 `MI-SHA256` 用 SHA256 校验，否则 MI；返回对应单一 Identity。
- [ ] 新增 `response_integrity_overhead` 共享规则（ShortTerm: 请求有 MI-SHA256→36 否则 24；
      LongTerm 见任务 §3）替换 `integrity_overhead` 调用点（`decide` 预留与 `reflect_guard` 估算）。
- [ ] 单测：短期 MI-only/MI-SHA256-only/双属性/缺属性 400/错 MAC 401；响应只含匹配属性且可验签；
      与 `--fingerprint` 组合顺序 `MI [PADDING] FINGERPRINT`。

## 3. 长期 bid-down、响应选择与检查顺序

- [ ] `verify_long_term` 重排为：必备属性 400 → nonce 结构/签名（Invalid→401，Expired 暂存）→
      bid-down（失败 400，确定 KDF/legacy 或显式）→ realm/identity/策略 401 → 请求完整性单项校验
      401 → Expired 438 → 成功。
- [ ] bid-down：无 `PASSWORD-ALGORITHM(S)` → legacy MD5 分支；否则必须两者成对、请求
      `PASSWORD-ALGORITHMS` 原始值等于当前广告值、`PASSWORD-ALGORITHM` 可解析且在列表内；失败 400。
      保留 `--auth-require-sha256` 拒绝 MD5（401）。
- [ ] 响应属性：legacy → `MI`；显式协商 → `MI-SHA256`（key 按 `PASSWORD-ALGORITHM` 派生，MAC 用
      实际输出属性算法）；请求校验优先 `MI-SHA256`、否则 `MI`。REST/严格 300/TURN 同步单属性。
- [ ] 单测：legacy/显式 × MD5/SHA256 × MI/MI-SHA256 响应单属性矩阵；bid-down 全部 400 分支；
      顺序（缺属性 400、过期+错 MAC 401、过期+正确 MAC 438）；`--auth-require-sha256` 组合；
      MI 后伪造 `PASSWORD-*` 仍忽略（P1）。
- [ ] 服务端 e2e：认证 200/300/420/严格 300 + `--fingerprint` 可独立验签且单一完整性属性；
      反射估算与实发一致（含 401 108B 等新尺寸）；TURN 认证/分配测试通过。

## 4. 向量、探针与文档/规格

- [ ] `src/auth.rs` 向量测试：保留 RFC 5769 §2.4；补充 RFC 8489 Appendix B.1 修正向量
      （errata 6268/6290）中 key/USERHASH/HMAC-SHA256 可独立验证部分。
- [ ] `script/lab/rstun-interop-probe.py`：`auth` 项用 Python 独立实现更新为 35 字符 cookie nonce、
      legacy MI 200、显式 PASSWORD-* + MI-SHA256 200 单属性、USERHASH 32B、bid-down 400 负例、
      错口令/16B USERHASH 401；更新打印挑战字节数；同步 `docs/interop-matrix.md` 快照与计数。
- [ ] 文档：`docs/book/src/auth.md`、`protocol.md`、`rate-limit.md`、`cli.md`（如 help/说明需要）、
      `README.md`、`docs/interop-matrix.md` 更新（nonce cookie/位序/35 字符、端口绑定、bid-down、
      响应单属性、检查顺序、放大面数字、升级兼容、OpaqueString/PRECIS 替代 SASLprep、未实现清单）。
- [ ] 规格：`.trellis/spec/backend/auth.md`、`protocol-errors.md`、`abuse-guard.md`、`ops.md`/`index.md`
      按需同步契约/顺序/估算/测试要求；运行 `bash script/ci/check-docs.sh --no-build` 修正文档门禁。

## 5. 门禁、复核与归档

- [ ] 全量验证：
      `cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test`、
      `cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、`git diff --check`；
      `bash script/lab/rstun-interop.sh probe`（与 `auth` 项）、`bash script/lab/rstun-abuse.sh --no-build`
      确认未退化；如涉及 TURN 跑相关 lab 回归。
- [ ] 冷复核（独立 subagent 只读挑错 + 亲自跑验收）；修复后显式文件提交（仅 `git add -- <paths>`），
      推送 `main`，等 CI/Docs/Schedule guard 成功；写 `research/verification.md`，更新 PRD AC 与
      implement 勾选，`task.py archive --skip-branch-validation`，推送并验证归档 CI。
- [ ] 回滚按显式文件清单（`git restore -- <files...>`），禁止工作区级破坏命令。

## 验证命令清单

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo test --all-features
bash script/ci/check-docs.sh --no-build
git diff --check
bash script/lab/rstun-interop.sh probe
bash script/lab/rstun-abuse.sh --no-build
```
