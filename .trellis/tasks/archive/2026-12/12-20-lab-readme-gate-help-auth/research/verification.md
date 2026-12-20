# 验证证据：第四轮 lab README 门禁与 lab 脚本 help/auth 修正

日期：2026-12-20

## 本地关键命令（主会话与冷复核分别重跑）

```text
$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）

$ bash -n script/ci/check-docs.sh script/lab/rstun-interop.sh script/lab/rstun-turn.sh \
    script/lab/rstun-abuse.sh script/lab/rstun-load.sh script/lab/rstun-chaos.sh
bash -n OK

$ bash script/lab/rstun-interop.sh auth --no-build
通过 1 项：
  ok   auth/长期凭据（401 → MI → 200 + 响应可验签）
全绿（Linux 本地；macOS/Windows 见 CI 矩阵）

$ git diff --check
（无输出，exit 0）
```

## F2 check-docs 纳入 script/lab/README.md

- `script/ci/check-docs.sh` 扫描范围加入 `script/lab/README.md`（缺失时显式 fail），输出标记
  「含 script/lab/README.md」，扫描 markdown 总数 23。
- `script/lab/README.md` 的 `--cluster-*` 改为具体 `--cluster-listen` / `--cluster-peer`。
- 新增 10 条 `ALLOW_NON_RSTUN` 均精确、有真实出处/理由（`--json`、`--keep`、`--mtu`、`--out`、
  `--peer-down`、`--profile`、`--server-arg`、`--server-b`、`--server-c`、`--sticky`），与 rstun
  已定义 flag 集合无交集；`--keep` 理由已补全含 `rstun-chaos.sh`。
- 同步 `.trellis/spec/backend/distribution.md`、`README.md`、`CHANGELOG.md`。
- 冷复核临时副本反证：
  - `script/lab/README.md` 加不存在 flag → exit 1 并定位；
  - 改坏链接 → exit 1 并定位；
  - 移走该文件 → 显式 fail「不存在 —— 它在 check-docs.sh 的扫描范围内」；
  - 加入不存在的 `rstun_nonexistent_metric_xyz` → 仍 exit 1。

## F1 interop 支持裸 auth

- `script/lab/rstun-interop.sh` 顶层单项解析加入 `auth`（分发 `item_auth`），`--item auth` 仍可用。
- 实测裸 `auth` 与 `--item auth`（`--no-build`）均通过 1 项 exit 0；`bogus` 未知参数 exit 2，
  `--item bogus` 未知项 exit 2。
- `script/lab/README.md` 去掉 `auth` 需 `--item` 的临时说明；`docs/interop-matrix.md` 与脚本头部示例统一裸 `auth`。

## F4 lab 脚本 help/list 一致性

- `rstun-abuse.sh`、`rstun-interop.sh`、`rstun-load.sh`、`rstun-chaos.sh` 的 `usage()` 改为与
  `rstun-turn.sh` 相同的动态 awk 读取开头连续 `#` 注释块。
- 冷复核逐行比对 `--help` 输出与头部注释：`abuse` 23/23、`load` 41/41、`chaos` 34/34、
  `interop` 39/39，均完整且不含 `set -uo pipefail`；`-h` 均 exit 0，interop 无参数仍完整 usage exit 0。
- `rstun-chaos.sh` 头部 `--list` 说明改为「列用例名（`--help` 看说明）」，与实际输出 6 个用例名一致；
  脚本 diff 除 usage/注释/`auth` 分支外无运行逻辑/退出码改动。

## F3 TURN 文档去重

- `docs/book/src/turn.md:191` 合并重复的「成员必须服务**同一组端口**」，保留 `--cluster-peer` 完全一致、
  `--listen`/`--turn-tls-listen`/`--turn-dtls-listen` 逐端口一致、`IP/netns` 区分与拒绝启动语义；
  全文该短语仅出现 1 次。

## 冷上下文复核（trellis-check）

- 结论：**0 Blocking / 0 Should-fix**，仅 1 条 Nit（`--keep` 白名单理由未列 `rstun-chaos.sh`，已修）。
- 独立确认 11 个改动文件范围无越界；未改 `src/**`、`contrib/helm/**`、`Cargo.*`、版本钉死点、
  `.github/**`；无提交/预检/发布动作。

## 改动范围

- 11 个文件：`.trellis/spec/backend/distribution.md`、`CHANGELOG.md`、`README.md`、
  `docs/book/src/turn.md`、`docs/interop-matrix.md`、`script/ci/check-docs.sh`、
  `script/lab/README.md`、`script/lab/rstun-{abuse,chaos,interop,load}.sh`。

## 远端 CI（提交 `29bb221`）

- CI run `50573134744`（https://github.com/exvlan/rstun/actions/runs/50573134744）：success；
  `docs`、`contrib examples`、`helm chart`、`version pins`、`test` 矩阵、`packaging`、`deny` 等全部 success。
- Docs run `50573134715`（https://github.com/exvlan/rstun/actions/runs/50573134715）：success。
- Schedule guard run `50573134748`：success。
