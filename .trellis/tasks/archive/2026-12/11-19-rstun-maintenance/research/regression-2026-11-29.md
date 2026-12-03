# 回归快照：2026-11-29（周日，`main` = 89a900e）

> 目的：在 11-30 周一 QA 周度 run 触发前，留一份「人工全量」基线；若周度 run 出问题，
> 可区分「定时链问题」与「代码回归」。

## 版本与状态

| 项 | 值 |
| --- | --- |
| 提交 | `89a900e`（`docs(turn): EVEN-PORT 预留口径 + 撤回端口复用结论`）|
| 版本 | `Cargo.toml` `26.410.107`（多实例在 `main`，未发版）|
| 工作区 | clean |
| CI（同提交） | CI / Docs / Schedule guard **all success** |

## 本地全量（人工跑，非定时）

| 套件 | 结果 |
| --- | --- |
| `rstun-turn.sh`（lean） | **passed: 35  failed: 0  skipped: 6** |
| `rstun-turn.sh --tls --dtls` | **passed: 10  failed: 0** |
| `rstun-interop.sh all` | 全绿（Linux 本地；macOS/Windows 见 CI 矩阵）|
| `rstun-abuse.sh` | 全部通过（含 `61-tcp-rate`）|

关键断言片段：

```
ok: coturn relay/tcp-relay/lifecycle/441 identical; TLS/DTLS SKIP (lean build); REST behaviour identical
ok: multi-instance-dtls-relay-ip owner-B DTLS relay address is on 127.0.0.2 (uclient -S -v)
ok: multi-instance-dtls-cleanup no relay socket left after shutdown
ok: tcp-sequential：应答 5 条（<= 8），超限后不再服务
```

## 与 coturn 的已知差异（未变，记录用）

`LIFETIME=0` 后的 `Refresh`：rstun 回 `437`（RFC 8656 §7.2），coturn 会顺手重建 allocation（宽松，非规范强制）。
其余步骤逐步一致。

## 端口口径（2026-11-29 更正）

lab 探针与 `turnutils_uclient` 默认带 `EVEN-PORT(R=1)`，每个 allocation 会预留下一个奇数端口 30 秒
（§7.2），因此紧端口段连续跑会撞 `508` —— 规范行为，非泄漏。详见
`known-issue-relay-port-reuse.md`（已撤回「缺陷」结论）。

## 结论

`main` 处于可发布状态（多实例已合入并通过全部门禁），等 11-30 周度 run 与外部反馈后再决定发版。
