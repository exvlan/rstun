# 执行计划：第四轮 lab README 门禁与 lab 脚本 help/auth 修正

## 1. 变更清单

1. **F2**
   - `script/ci/check-docs.sh`：更新头部注释扫描范围；`md_files` 增补
     `ROOT / "script" / "lab" / "README.md"`（缺失时 `fail(...)` 并提示在扫描范围内）；
     `ALLOW_NON_RSTUN` 按实际扫描补充 10 条左右脚本参数理由；更新输出/说明文字如需。
   - `script/lab/README.md`：`--cluster-*` 改具体 flag；其余按扫描结果修正。
   - `.trellis/spec/backend/distribution.md`：`check-docs` 契约扫描 23 个 markdown（含
     `script/lab/README.md`）、反证/测试要求；如 scope/trigger 需补该文件也同步。
   - `README.md`：校验范围说明加上 `script/lab/README.md`。
   - `CHANGELOG.md`：`## Unreleased` 顶部增加 F1–F4 简短条目。

2. **F1**
   - `script/lab/rstun-interop.sh`：参数 case 的单项列表补 `auth`；`docs/interop-matrix.md` /
     脚本头部示例可按需统一为裸 `auth`（`--item auth` 仍可用）。
   - `script/lab/README.md`：去掉「目前需用 `--item auth` 指定」限制说明。

3. **F4**
   - `script/lab/rstun-abuse.sh`、`rstun-interop.sh`、`rstun-load.sh`、`rstun-chaos.sh`：
     `usage()` 改为动态 awk 读取文件开头连续注释块（同 `rstun-turn.sh`），避免行范围偏移/泄漏 `set`。
   - `script/lab/rstun-chaos.sh`：`--list` 头部注释与行为统一（建议改注释为「列用例名（`--help` 看说明）」）。

4. **F3**
   - `docs/book/src/turn.md:191`：合并重复端口约束句，保留全部语义细节。

## 2. 验证命令

```bash
cd /data/project/rstun
bash script/ci/check-docs.sh --no-build
bash script/ci/check-examples.sh
bash script/ci/check-version-pins.sh
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
bash -n script/ci/check-docs.sh script/lab/rstun-interop.sh script/lab/rstun-turn.sh script/lab/rstun-abuse.sh script/lab/rstun-load.sh script/lab/rstun-chaos.sh
bash script/lab/rstun-interop.sh --help
bash script/lab/rstun-abuse.sh --help
bash script/lab/rstun-load.sh --help
bash script/lab/rstun-chaos.sh --help
bash script/lab/rstun-chaos.sh --list
bash script/lab/rstun-interop.sh auth --no-build
git diff --check
```

反证（`/tmp/opencode` 临时副本，不污染仓库）：
- 在 `script/lab/README.md` 临时加不存在 flag / 改坏链接 → `check-docs.sh` exit 1 并定位该文件；
  移走该文件 → 显式 fail；加入未定义 `rstun_*` → 仍 exit 1。
- `bash script/lab/rstun-interop.sh bogus` → exit 2；`--item auth` 与裸 `auth` 均通过。
- 各 `--help` 不含 `set -uo pipefail`，且包含头部最后一行注释。

## 3. 风险与回滚

- 主要改检查脚本扫描范围、lab 脚本 help/参数分支与文档；不改服务端与发布流程。
- 新增扫描若暴露 lab README 的 flag/链接问题，按真实目标修正或补带理由白名单，不放宽校验。
- 按显式文件清单回退，禁 `git restore .`/`reset --hard`。
