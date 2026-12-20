# 执行计划：发布前收尾：示例校验门禁与文档/K8s 示例修正

## 0. 评审门

- 当前 `planning`；评审本 PRD/design/implement 后由用户确认 `task.py start`（本任务为复杂任务，
  需 `prd.md` + `design.md` + `implement.md` 齐全）。
- 关键取舍已写入 design：
  1. `check-examples.sh` 依赖 PyYAML + `docker compose`，缺工具 exit 2（不静默 SKIP），CI/runner 负责准备；
  2. plain K8s 示例补 `Recreate` + `0.0.0.0:9100` + ports，不改拓扑；
  3. `check-docs.sh` 扫描范围加入 `contrib/README.md`，非 rstun flag 入白名单，README 内
     `--cluster-*` 改具体参数名；
  4. `release-preflight.yml` 新增 docs/helm/examples 三个只读门禁步骤并纳入 Summary verdict。

## 1. 实施顺序

1. **C2 文档修正**（低风险先做，便于 check-docs 后续验证）
   - `docs/book/src/index.md`、`faq.md`、`turn.md`（RFC 6062 表述 + 路径计数）。
   - 保持与 `README.md`、`protocol.md`、`turn.md` RFC 6062 小节一致。
2. **C3 plain K8s 多实例修复**
   - `contrib/k8s/multi-instance.yaml` 补 `strategy: Recreate`、health `0.0.0.0:9100`、ports；
   - 头部/`contrib/README.md` 说明 9100 限源；保持成员表/relay/secret 不变。
3. **C1 `script/ci/check-examples.sh`**
   - 按 design §2 实现 bash + embedded Python（PyYAML + docker compose JSON）；
   - K8s 全文件解析/唯一性/selector/Recreate/plain/fed 语义断言；
   - Compose 两个默认配置 + 一个 `RSTUN_IMAGE` 覆盖配置断言；
   - 失败清单与断言计数；缺工具 exit 2；本地跑通并做至少一组反证（临时改副本或内存 fixture）。
4. **C4 `check-docs.sh` + CI/preflight**
   - `script/ci/check-docs.sh` 扫描 `contrib/README.md`；扩 `ALLOW_NON_RSTUN`；改 `contrib/README.md`
     的 `--cluster-*` 为具体 flag；更新脚本注释/输出。
   - `.github/workflows/ci.yml` 新增 `examples` job + 顶部注释。
   - `.github/workflows/release-preflight.yml` 新增 docs/helm/examples 步骤 + Summary env/rows/verdict
     + 顶部注释；复用 `azure/setup-helm` 同 SHA；PyYAML fallback；docker compose 断言。
5. **规范/文档/CHANGELOG**
   - `.trellis/spec/backend/distribution.md`、`.trellis/spec/backend/quality-gates.md`；
   - `contrib/README.md`（校验命令、CI/preflight、plain health 说明、如需要）、`README.md`；
   - `CHANGELOG.md` `## Unreleased` 增加本轮条目。
6. **验证与复核**
   - 本地跑 `check-examples.sh`（正例 + 至少一条可复现反证）、`check-docs.sh --no-build`、
     `check-version-pins.sh`、`HELM=... check-helm.sh`、YAML/JSON 检查。
   - 派冷上下文 `trellis-check` 复核；有问题退回 `trellis-implement` 修，直至无 Blocking/Should-fix。
   - 写 `research/verification.md`，提交实现 commit 并 push；等 CI（含 examples job）/Docs 等全绿；
     归档任务并 push 归档 commit。
   - 不执行任何正式发布动作。

## 2. 验证命令

```bash
cd /data/project/rstun
bash script/ci/check-examples.sh
bash script/ci/check-docs.sh --no-build
bash script/ci/check-version-pins.sh
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
# 工作流 YAML 可解析：
python3 - <<'PY'
import yaml, pathlib
for f in ['.github/workflows/ci.yml', '.github/workflows/release-preflight.yml']:
    list(yaml.safe_load_all(pathlib.Path(f).read_text()))
print('workflow yaml ok')
PY
```

反证（必须能红，不提交坏文件）：复制 fixture 到临时目录或在 Python 内构造，改坏
`strategy`/`--alt-peer`/compose env/重复 Deployment 名后运行校验，确认 exit 非 0 且失败项可读。

## 3. 回滚与风险

- 显式文件清单回退（禁止 `git restore .`/`reset --hard`）。
- 不触碰二进制/Helm 模板/版本钉死点；CI 改动仅增加只读门禁。
- 若 `check-examples.sh` 在 CI 因 PyYAML/Compose 版本问题失败：按错误补 workflow 工具准备步骤，
  不降低断言或静默跳过；若 `check-docs` 新范围误报：按 flag 归属改白名单（写理由）或文档具体化。
