# 执行计划：修正 lab 文档与补 Service alt 注释并扩展 check-docs

## 1. 变更清单

1. **D1**
   - `docs/book/src/turn.md` 验收注释/命令：`28 项` → `30 项`，补 `rfc5780-federation` 与
     `rfc5780-federation-ring` 的 `--only` 示例。
   - `script/lab/README.md` 表格行与用法：`28 项` → `30 项`；项名列表补
     `rfc5780-federation|rfc5780-federation-ring`；补两项命令示例/说明（2 实例互指、3 实例环）。
   - `docs/book/src/nat-discovery.md` 联邦章节补 lab 命令入口（`--only rfc5780-federation` /
     `--only rfc5780-federation-ring`），与 `turn.md`/`script/lab/README.md` 一致。
2. **D2**
   - `contrib/k8s/service.yaml` 在 3478 UDP/TCP 端口后补注释态：
     `stun-alt-udp`、`port: 3479`、`targetPort: stun-alt-udp`、`protocol: UDP`，并说明仅在开启
     RFC 5780（`--alt-port 3479`）时与 `deployment.yaml` 的 `stun-alt-udp` 一并放开。
3. **D3**
   - `script/ci/check-docs.sh`：在 `md_files` 中加入 `ROOT / "docs" / {interop-matrix,browser-acceptance,perf}.md`；
     更新头部注释/输出（扫描数自动变化，不写死或写实际说明）。
   - `ALLOW_NON_RSTUN` 白名单按实际扫描补充（写具体命令/文档理由），例如：
     `--fuzz-seconds`（rstun-interop.sh fuzz）、`--item` / `--list`（rstun-interop.sh）、
     `--lt-cred-mech`（coturn turnserver）、`--port`（lab 脚本）、`--concurrency` / `--duration` /
     `--mode` / `--rate` / `--sources`（rstun-load.sh）、`--no-build`（lab 脚本）；避免重复条目，
     如有已存在条目（如 `--all-features`/`--depth`/`--features`/`--release`）复用。
   - 运行 `check-docs.sh` 查漏补缺；若发现链接/锚点漂移，按真实目标修正（不删文档内容规避）。
4. **规范与 CHANGELOG**
   - `.trellis/spec/backend/distribution.md`：`check-docs.sh` 扫描范围注明额外 `docs/*.md`
     三个文件；Tests Required 更新扫描数/反证说明。
   - `CHANGELOG.md` `## Unreleased` 增加 D1–D3 简短条目。
   - 如需，`README.md`/`contrib/README.md` 小幅同步校验范围描述（避免与实现矛盾）。

## 2. 验证命令

```bash
cd /data/project/rstun
bash script/ci/check-docs.sh --no-build
bash script/ci/check-examples.sh
bash script/ci/check-version-pins.sh
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
git diff --check
```

反证（临时副本，不提交坏文件）：在 `docs/interop-matrix.md` 临时加一个不存在 flag 或改坏链接，
`check-docs.sh` 必须 exit 1 并定位该文件；在 `docs/perf.md` 同样验证。可恢复后确认工作区 diff 干净。

## 3. 风险与回滚

- 只改文档/注释/`check-docs.sh` 白名单与规范/CHANGELOG，不碰二进制与发布动作。
- 风险：`check-docs` 新增扫描暴露历史文档链接/锚点/flag 错误 → 逐条修正或补真实白名单理由；
  不要把未定义 rstun flag 加白名单掩盖实现漂移。
- 按显式文件清单回退，禁 `git restore .`/`reset --hard`。
