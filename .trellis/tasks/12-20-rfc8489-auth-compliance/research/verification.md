# RFC 8489 STUN 鉴权合规补齐验证记录

日期：2026-12-20
任务：`.trellis/tasks/12-20-rfc8489-auth-compliance`

## 实现摘要

- **短期凭据 MI-SHA256**：请求含 `MESSAGE-INTEGRITY-SHA256` 时用 password UTF-8 字节做
  HMAC-SHA256 校验（同时带 MI 也只验 SHA-256），否则按 `MESSAGE-INTEGRITY`/HMAC-SHA1；响应只带
  一个匹配属性（MI-SHA256 或 MI），不带 USERNAME；缺 USERNAME/完整性属性 400、未知用户或错 MAC 401。
- **单一响应完整性属性与长期选择**：`Identity` 改为单一 `key + integrity`；`auth::seal` 只插一个
  完整性属性（仍在 `PADDING` 前，`FINGERPRINT` 仍最后）。长期请求含 `MI-SHA256` 则按 SHA-256
  校验否则 MI；legacy（无 `PASSWORD-ALGORITHMS`/`PASSWORD-ALGORITHM`）按 MD5 KDF 并响应 `MI`；
  显式合法协商按 `PASSWORD-ALGORITHM` 派生 key 并响应 `MI-SHA256`（含显式 MD5 KDF + 仅 MI 请求
  → MI-SHA256 用该 MD5 key 的 HMAC-SHA256）。`response_integrity_overhead`（0/24/36 上界）与
  `decide` 预留 / `reflect_guard` 估算同步；默认无凭据字节冻结保持。
- **nonce cookie / 安全特性 / IP:port 绑定**：按 RFC 8489 §9.2/§18.1 + 已核实勘误 6290
  （bit0 最低位），特性值 `0x000003`（Password algorithms + Username anonymity）→ cookie
  `obMatJos2AAAD`；`NONCE` 35 字符 = cookie 13 + base64url(expiry5+tag11) 22；tag
  `HMAC-SHA256(secret, "rstun-nonce-v2" | features | expiry | family | IP | port |
  password_algorithms_value())[..11]`，绑定源 `IP:port`、特性与广告算法列表；`SocketAddr`
  覆盖 main/TURN 调用点；旧 22 字符/篡改/错端口/列表变化 401，过期 438；401/438 挑战 108 字节。
- **bid-down 与顺序**：cookie Password algorithms 位置位时，既无 PASSWORD-* → legacy MD5 分支；
  否则必须两者成对、请求 `PASSWORD-ALGORITHMS` 与广告值逐字节一致、`PASSWORD-ALGORITHM` 可解析
  且在列表，否则 400；`--auth-require-sha256` legacy MD5 → 401、显式 MD5 不在列表 → 400、
  显式 SHA256 通过。长期检查顺序：缺必备属性 400 → nonce 无效 401 / 过期暂存 → bid-down 400 →
  realm/身份/策略 401 → MAC 401 → 过期 438。
- **文档/探针/规格**：`auth.md`/`protocol.md`/`cli.md`/`rate-limit.md`/`turn.md`/`faq.md`/
  README/`docs/interop-matrix.md` 同步 35 字符 nonce、108B 挑战、单属性规则、检查顺序、升级兼容与
  OpaqueString/PRECIS 口径（未实现规范化）；规格 `auth/protocol-errors/abuse-guard/ops/turn/index`
  同步；Python 探针 `auth` 项扩展为 28 条独立断言，修复 `probe-auth` 与 `probe-auth-long-term`
  日志重名后断言统计与文档一致（probe 129 / auth 28 / total 219）。新增 RFC 8489 Appendix B.1
  修正向量（errata 6268/6290）常数验证与最大 PADDING 36B 预留、CLI `--auth-file` 多用户短期
  `MI-SHA256` e2e 测试。

## 冷复核

1. 首轮：0 Blocking / 2 Should-fix / 5 Nit。
   - S1 严格 300/PADDING 文档仍写「按请求所用完整性属性签名/双属性预留」→ 全部改为 §9.2.4 单一
     属性选择（legacy→MI，显式→MI-SHA256）与「单一完整性属性 24/36B + fingerprint」。
   - S2 `--auth-require-sha256` help/cli 未区分 legacy MD5 401 与显式 MD5 400 → 已修正并同步
     `docs/book/src/cli.md`，check-docs 通过。
   - Nit：复数旧注释清理、spec 编号重复顺延、`response_integrity_overhead` 保守上界说明、
     探针日志重名与断言计数同步、补 36B + 最大 PADDING clamp 与 `--auth-file` 多用户短期
     MI-SHA256 e2e 测试，均已完成。
2. 二次复核：**0 Blocking / 0 Should-fix / 0 Nit**；独立核验勘误位序、Appendix B.1 修正向量、
   单属性选择/bid-down/顺序/nonce 绑定、范围与依赖、验收命令全绿，确认可提交。

## 验收命令结果

主会话最终运行：

```text
$ cargo test --all-features --quiet
test result: ok. 394 passed; 0 failed

$ cargo test --quiet
test result: ok. 383 passed; 0 failed

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、55 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ cargo fmt --check && git diff --check
（无输出，exit 0）
```

冷复核独立运行：

```text
cargo clippy --all-targets --all-features -- -D warnings  → exit 0
bash script/lab/rstun-interop.sh probe                    → 通过 19 项，probe-*.log 129 条 ok
bash script/lab/rstun-interop.sh auth                     → 通过 1 项，probe-auth-long-term.log 28 条 ok
bash script/lab/rstun-abuse.sh --no-build                 → 全部通过
```

## 边界与遗留说明

- OpaqueString/PRECIS 规范化（RFC 8265）未实现；凭据按配置 UTF-8 字节原样使用，文档已如实说明。
- 升级后旧 22 字符 nonce 失效（401 自动重试）；跨版本共享 secret 混跑期间会短暂重新挑战；
  legacy 长期客户端（忽略 PASSWORD-ALGORITHMS、只发 MI）继续 200 且响应 MI。
- 无 nonce 黑名单/一次性重放保护；沿用有效期限制并在文档声明。
- 无凭据默认路径字节冻结、P1/P2 语义不变；无新增运行期依赖；未改 TURN 方法语义/workflow/
  CHANGELOG 历史。
