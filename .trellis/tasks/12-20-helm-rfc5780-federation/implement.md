# 执行计划：Helm chart RFC 5780 联邦支持

## 0. 评审门

- 当前 `planning`；评审 `prd.md` / `design.md` 后由用户确认 `task.py start` 进入 `in_progress`。
- 待确认点见 `design.md` §7（values 形状、部分成员参与、单 release 校验边界、altPort/Service 冲突）。

## 1. 实施步骤

1. **values 契约**（`contrib/helm/values.yaml`）
   - 新增 `rfc5780.federation.enabled`（默认 false）与 `rfc5780.federation.altPeer`（默认 `""`）。
   - `cluster.deployments` 条目文档/示例增加可选 `altPeer`；更新联邦相关注释与示例，保持默认渲染不变。
2. **helper 与校验**（`contrib/helm/templates/_helpers.tpl`）
   - 新增 IPv4 校验（`requireAddr` + 拒绝 IPv6）与 `rfc5780.altPort` 十进制 1–65535 解析 helper。
   - 新增共享联邦校验 helper：
     * 关闭联邦时拒绝 stray `altPeer` 与集群 + 单实例 `altListen`；
     * 开启联邦时校验 `rfc5780.enabled`、集群模式、`altListen` 互斥、`altPort` 必填合法；
     * 单成员模式：`federation.altPeer` 存在/非自指/在 `cluster.members`；`listen.addresses` 唯一
       concrete IPv4；本成员地址 IP == listen IP；altPort 端口冲突检查；
     * 多成员模式：顶层 `federation.altPeer` 必须空；参与者集合 >=2；每个参与者 listen 为
       concrete IPv4、clusterAddr IP == listen IP、altPeer 自指/不存在/非参与者拒绝、入度恰为 1；
       altPort 与 listen/clusterAddr/tls/dtls/service.port 冲突拒绝。
   - 保证 helper 本身不输出 YAML；默认 values 渲染字节不变。
3. **渲染**（`_podspec.tpl`、`deployment.yaml`、`cluster-members.yaml`、`service.yaml`）
   - 接入校验 helper（注意模板文件执行顺序与已存在的校验块，避免重复报错或漏检）。
   - `_podspec.tpl`：联邦参与者输出 `--alt-peer` + `--alt-port`（规范化十进制），不输出
     `--alt-listen`；`stun-alt-udp` containerPort 仅参与者/单成员联邦输出。
   - `cluster-members.yaml`：删除旧 `rfc5780.enabled` 无条件拒绝，改为调用联邦校验；参与者 Service
     输出 `stun-alt-udp`（port/targetPort = altPort），非参与者不输出。
   - `service.yaml`：单成员 `cluster.enabled` 联邦同样暴露 `stun-alt-udp`；确认单实例 alt-listen
     既有行为与端口数值解析不回归（联邦下 listen.addresses 必须唯一）。
4. **Fixtures 与 check-helm**（`contrib/helm/test/`、`script/ci/check-helm.sh`）
   - 新增 `members-federation.yaml`（3 成员环 a→b→c→a，altPort 3479，existingSecret）与
     `single-federation.yaml`（cluster.enabled a→b）。
   - `check-helm.sh`：
     * lint 增加两组联邦 fixtures；
     * 正例断言 args、无 `--alt-listen`、Pod/Service 端口、secret 不进 args、既有 fixture 不回归；
     * 负例矩阵覆盖 `design.md` §4.3 全部场景（关键字稳定可断言）；
     * 更新脚本头部注释中的检查项数量/描述。
   - 本地验证优先下载 helm v3.16.4（与 CI 一致）到 `/tmp/opencode`；如无法获取，记录本地 SKIP，
     由 CI helm job 作为最终门禁，并在回执说明。
   - 对照改动前默认渲染（可用 `git show HEAD:...` 模板在临时目录渲染或改动前先保存 baseline）
     确认逐字节一致；既有 `members.yaml` 等 fixture 输出不回归。
5. **文档与规范**
   - `.trellis/spec/backend/distribution.md`：更新 Helm 契约与 tests required（移除旧互斥表述、
     增加联邦 values/校验/端口/测试矩阵）。
   - `contrib/README.md`：Helm 章节新增单成员/多成员联邦示例与 values 表；更新旧互斥说明。
   - `docs/book/src/nat-discovery.md`：联邦章节补 Helm 用法与边界说明。
   - `CHANGELOG.md` `## Unreleased` 增加 Helm 联邦条目（不 bump 版本）。
6. **验证与复核**
   - 自行跑 check-helm（或记录 SKIP）、check-docs、cargo fmt/clippy/tests。
   - 派独立 `trellis-check` 冷上下文复核模板护栏、默认字节兼容、负例覆盖与文档；修复全部
     Blocking/Should-fix。
   - 提交功能 commit 并 push；等 CI（含 helm v3.16.4 job）全绿；记录证据到任务 `research/`，
     归档任务并 push 归档 commit。
   - 不执行 release-prep 正式发布、tag、Release、镜像、crate、tap 或 EXVlan 通知（发布仍暂缓）。

## 2. 验证命令

```bash
# 本地 helm（若可用；版本对齐 CI）：HELM=/tmp/opencode/helm bash script/ci/check-helm.sh
bash script/ci/check-helm.sh
bash script/ci/check-docs.sh --no-build
cargo fmt --all -- --check
cargo test --no-default-features
cargo clippy --all-targets --no-default-features -- -D warnings
# 可选（与 CI 对齐）：cargo test --all-features / clippy --all-features
# 提交后 CI：helm job（helm v3.16.4）、docs、test 矩阵
```

默认渲染字节对照（若 helm 可用）：

```bash
# 修改前保存 baseline 到 /tmp/opencode/helm-default-before.yaml；修改后重新渲染 diff 为空
helm template ci-check contrib/helm > /tmp/opencode/helm-default-after.yaml
diff -u /tmp/opencode/helm-default-before.yaml /tmp/opencode/helm-default-after.yaml
```

## 3. 回滚与风险控制

- 影响文件集中在 `contrib/helm/**`、`script/ci/check-helm.sh`、文档/规范/CHANGELOG；不碰二进制。
- 按显式文件清单回退（禁止 `git restore .` / `reset --hard`）。
- 风险：Helm 模板空白裁剪改变默认渲染；Go template 字典/计数器作用域；v3.16.4 与 v4 差异。
  通过 baseline diff、正负例矩阵、文档关键字断言与 CI helm job 兜底。

## 4. 完成标准

- PRD Acceptance Criteria 全部满足；
- check-helm（CI v3.16.4）/check-docs/fmt/clippy/tests/CI 全绿；
- 文档、规范、CHANGELOG 同步；验证证据写入任务 `research/verification.md`；任务归档并推送。
