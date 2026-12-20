# 验证证据：修正 lab 文档与补 Service alt 注释并扩展 check-docs

日期：2026-12-20

## 本地关键命令（主会话与冷复核分别重跑）

```text
$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 22 个 markdown（含 contrib/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）

$ git diff --check
（无输出，exit 0）
```

## D1 实现核对

- `script/lab/rstun-turn.sh:75` `ALL_ITEMS` 实际 30 项；`script/lab/README.md:56-59` 项名列表 30 项且顺序一致。
- `docs/book/src/turn.md`、`script/lab/README.md` 中「28 项」已全部改为 30 项；仓库内无残留。
- 冷复核实跑两项联邦 lab（`--no-build`）：
  - `--only rfc5780-federation`：`32 federation assertions` + `8 peer-down assertions`，passed 6 / failed 0。
  - `--only rfc5780-federation-ring`：`48 3-ring federation assertions` + `8 peer-down assertions`，passed 3 / failed 0。
- 文档语义与 `rstun-turn.sh` / `rstun-turn-probe.py` 实现一致：两实例 `127.0.0.1`/`127.0.0.2` 互指 `--alt-peer`；三实例环 `127.0.0.1→.2→.3→.1`，`.3` 不可 bind 时 SKIP；`--peer-down` 断言回 500。
- `script/lab/rstun-turn.sh --help` 已含两项且无过期表述。
- `docs/book/src/nat-discovery.md` 联邦章节补显式 lab 验收命令入口；`script/lab/README.md` probe 模式摘要补 `rfc5780-federation`。

## D2 Service 注释核对

- `contrib/k8s/service.yaml:29-34` 注释态 `stun-alt-udp`（`port: 3479`、`targetPort: stun-alt-udp`、`protocol: UDP`）。
- 冷复核用 PyYAML 比较 `HEAD` 与工作区解析结果：语义完全一致，活跃 ports 仍只有 `stun-udp`/`stun-tcp`；字段与 `deployment.yaml:67-70` 及 `contrib/README.md:171-172` 一致。

## D3 check-docs 扩展与反证

- 扫描范围新增 `docs/{interop-matrix,browser-acceptance,perf}.md`（缺失时显式 fail），扫描数 22；`README.md`、`.trellis/spec/backend/distribution.md`、`CHANGELOG.md` 已同步。
- 新增 11 条 `ALLOW_NON_RSTUN` 均有真实脚本/文档出处且与 rstun 自身 flag 无交集；`ALLOW_NON_METRIC_IDENTIFIERS` 仅精确放行 `rstun_matrix`（历史文档记录，已修正理由不再引用不存在的 `test.yml`）与 `rstun_version`（`rstun-load.sh` JSON 字段），无通配。
- 冷复核临时副本反证（`/tmp/opencode/checkdocs-neg`，已清理）：
  - `docs/interop-matrix.md` 加不存在 flag / 坏链接 → exit 1 并定位；
  - `docs/perf.md` 加不存在 flag / 不存在锚点 / `rstun_bogus_metric` → exit 1 并定位；
  - `docs/interop-matrix.md` 加 `rstun_matrix_total`（前缀测试）→ 仍 exit 1；
  - 移走 `docs/interop-matrix.md` → fail「不存在 —— 在扫描范围内」+ 扫描数 21，exit 1。

## 冷上下文复核（trellis-check）

- 结论：0 Blocking / 1 Should-fix / 3 Nit。
- Should-fix：`rstun_matrix` 白名单理由曾误指 `.github/workflows/test.yml`，已改为指向 `docs/interop-matrix.md` §8 历史记录并同步 CHANGELOG；复核其余全部通过。
- Nit：probe 模式摘要补 `rfc5780-federation`（已修）；lean SKIP 枚举与「四路」简写属既有可接受表述，未改。

## 改动范围

- 修改 `.trellis/spec/backend/distribution.md`、`CHANGELOG.md`、`README.md`、`contrib/k8s/service.yaml`、
  `docs/book/src/nat-discovery.md`、`docs/book/src/turn.md`、`script/ci/check-docs.sh`、`script/lab/README.md`。
- 未改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock`、6 处版本钉死点取值；未执行发布动作。

## 远端 CI（提交 `8095d17`）

- CI run `50570562264`（https://github.com/exvlan/rstun/actions/runs/50570562264）：success；
  `contrib examples`、`docs (check-docs + mdbook)`、`helm chart`、`version pins`、`test` 矩阵、
  `smoke`、`packaging`、`deny` 等全部 success。
- Docs run `50570562203`（https://github.com/exvlan/rstun/actions/runs/50570562203）：success。
