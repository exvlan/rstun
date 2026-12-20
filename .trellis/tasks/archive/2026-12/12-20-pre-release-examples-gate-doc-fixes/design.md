# 设计：发布前示例校验门禁与文档/K8s 示例修正

## 1. 边界与原则

- 只改脚本、CI workflow、contrib 示例、文档/规范/CHANGELOG；不改 `src/**`、Helm 模板、
  `Cargo.toml`/`Cargo.lock` 版本与 6 处版本钉死点。
- 门禁脚本必须**失败可见**：不静默跳过关键检查；一次运行收集全部失败项，最终 exit 1；
  工具缺失属于环境错误（exit 2 + 安装提示），避免 CI 假绿。
- 业务不变量集中在 `script/ci/check-examples.sh`（可本地复跑），workflow 只负责准备工具并调用。

## 2. C1 `script/ci/check-examples.sh`

### 2.1 工具与退出码

- 依赖：`bash`、`python3` + PyYAML（`import yaml`）、`docker compose`（v2+）。
  - 缺任一依赖：打印安装/检查提示并 exit 2。
  - 全部断言通过：exit 0，打印 `✓ check-examples: N assertions ...`。
  - 任一断言失败：打印每条 `FAIL ...` 与失败总数，exit 1。
- 脚本不依赖 helm/binary；无网络、无发布动作。
- 本地可 `bash script/ci/check-examples.sh` 直接运行；CI examples job / preflight 调用同一脚本。

### 2.2 K8s 校验（PyYAML）

- 扫描 `contrib/k8s/*.yaml`（当前 deployment/service/multi-instance/multi-instance-federation），
  每个文件 `safe_load_all` 必须全部为 mapping，且含 apiVersion/kind/metadata.name。
- 全局不变量：
  - `(kind, metadata.name)` 唯一；
  - 所有 Deployment 的 selector `matchLabels` 集合两两不重叠（防止目录 apply 时争抢 Pod）；
  - 所有 `hostNetwork: true` 的 Deployment 必须 `strategy.type == Recreate`。
- 每个示例的语义断言（按 metadata.name/文件定位）：
  - `multi-instance.yaml`：两个 Deployment `rstun-a`/`rstun-b`，labels `app=rstun`；
    hostNetwork；args 中 `--health-listen` = `0.0.0.0:9100`；每个成员 `--cluster-listen`
    等于自身 `id@NODE_X:34970` 的 `NODE_X:34970`；两成员 `--cluster-peer` 列表相同且包含
    `a@NODE_A:34970`、`b@NODE_B:34970`；TCP relay 段 `51000-51099` / `51100-51199` 互不重叠；
    Pod ports 含 `stun-udp`(3478/UDP)、`stun-tcp`(3478/TCP)、`cluster-udp`(34970/UDP)、
    `cluster-tcp`(34970/TCP) 与 9100 健康端口。
  - `multi-instance-federation.yaml`：`rstun-fed-a`/`rstun-fed-b`，labels
    `app=rstun-federation`；hostNetwork；args `--listen NODE_A/NODE_B:3478`（与自身
    cluster-peer IP 一致）、`--alt-peer b/a`、`--alt-port 3479`（两成员相同）、相同成员表、
    `--cluster-listen`/`--cluster-instance-id` 匹配；TCP relay 段分片；ports 含 `stun-alt-udp`
    3479/UDP 等；`RSTUN_CLUSTER_SECRET`/`RSTUN_AUTH_SECRET`/`RSTUN_AUTH_USER`/`RSTUN_AUTH_PASS`
    均为 `valueFrom.secretKeyRef`，且 args 不含同名 CLI flag（`--cluster-secret`、
    `--auth-secret`、`--auth-user`、`--auth-pass`）或明文 secret。
  - `deployment.yaml`：hostNetwork、Recreate、健康端口 9100 等最小烟测断言（避免文件被改坏）。

### 2.3 Compose 校验（`docker compose config --format json`）

- 先跑两次默认配置：
  - `docker compose -f contrib/docker/compose.yaml config --format json`
  - `docker compose -f contrib/docker/compose-federation.yaml config --format json`
- 再跑一次带环境覆盖的 federation 配置，验证 `${RSTUN_IMAGE}`、`${RSTUN_CLUSTER_SECRET}` 等插值：
  - 例如 `RSTUN_IMAGE=ghcr.io/exvlan/rstun:26.410.111 RSTUN_CLUSTER_SECRET=x RSTUN_AUTH_SECRET=y docker compose ... config --format json`。
- 断言：
  - plain：单服务 `rstun`、`network_mode == "host"`、command 含 `server`、`--listen=0.0.0.0:3478`、
    `--tcp`，healthcheck 测 127.0.0.1/9100，image 为 `ghcr.io/exvlan/rstun:<version>`。
  - federation：服务 `rstun-a`/`rstun-b` 均 host 网络；a/b 的 command 含各自
    `--listen=127.0.0.2:3478` / `--listen=127.0.0.1:3478`、互指 `--alt-peer=b`/`a`、
    `--alt-port=3479`、相同 `--cluster-peer` 列表、各自身份与 `--cluster-listen`、TCP relay 段
    分别 `51000-51099` / `51100-51199`；environment 中 `RSTUN_CLUSTER_SECRET` / `RSTUN_AUTH_*`
    存在且 command 中不出现 secret 值；healthcheck 分别测 `127.0.0.2/9100` 与 `127.0.0.1/9100`；
    `RSTUN_IMAGE` 覆盖后两个 service 的 image 都变为覆盖值。

### 2.4 反证/负例

- 本地验证：临时修改内存中的 fixture（不提交）或复制到临时目录构造负例，确认脚本能红；例如：
  - 删掉 `strategy: Recreate` / 改 `--alt-peer` / 给 compose command 注入明文 secret /
    构造同名 Deployment 或重叠 selector → 脚本 exit 1 且输出对应断言。
- 可以通过脚本的纯函数/Python 校验逻辑做小型负例单元验证；不引入额外测试框架依赖。

## 3. C2 文档修正

- `docs/book/src/index.md`：
  - 范围声明改为：支持 RFC 6062 TCP allocation（`--turn-tcp-relay`，默认关，出站 + 被动）；
    不做 ACME/OCSP、租户/数据库/配置文件，需要这些用 coturn。
  - “四条安装路径”改成不写死数量（如“安装与验证”）。
- `docs/book/src/faq.md`：
  - “能替代 coturn 吗”移除 TCP allocation 不能替代的表述；改为 ACME 自动证书、多租户数据库等；
    可提 RFC 6062 默认关（`--turn-tcp-relay`）并链接差异表。
- `docs/book/src/turn.md` 第 35 行“其它 transport”：
  - “仅出站 `Connect` + `ConnectionBind`”改为与同页 RFC 6062 小节一致的描述（出站 `Connect`
    + `ConnectionBind` 与被动 `ConnectionAttempt`）。
- `README.md` “四条主路径”若与表格 5 行不一致，改成不写死数量（如“主要安装路径”）。

## 4. C3 plain K8s 示例

- `contrib/k8s/multi-instance.yaml`：
  - 两个 Deployment 增加 `strategy: { type: Recreate }`；
  - 两处 `--health-listen` 改 `0.0.0.0:9100`（保留 readinessProbe 9100；头部注释说明 9100 需
    节点防火墙限源）；
  - 两个容器增加 `ports`：`stun-udp` 3478/UDP、`stun-tcp` 3478/TCP、`cluster-udp` 34970/UDP、
    `cluster-tcp` 34970/TCP、`http-ops`（或 `health`）9100/TCP；命名尽量与 federation 示例一致；
  - 不改变 `--listen 0.0.0.0:3478`、成员表、relay 段与 Secret 契约。
- 同步 `contrib/README.md` 的多实例/K8s 说明与 `.trellis/spec/backend/distribution.md` 契约行；
  check-examples 对 C3 新字段断言。

## 5. C4 check-docs 与 release-preflight

### 5.1 `script/ci/check-docs.sh`

- 扫描范围：`docs/book/src/**/*.md` + 仓库根 `*.md` + `contrib/README.md`。
- `ALLOW_NON_RSTUN` 增加并写理由：`--assets`（gen-brew）、`--from-literal`（kubectl create secret）、
  `--home-dir`/`--shell`/`--system`（useradd）、`--now`（systemctl）、`--set`/`--strict`
  （helm），必要时扩展 `--dry-run`/`--format` 的理由（已存在条目合并说明）。
- 修改 `contrib/README.md` 中 `--cluster-*` 为具体参数名（如 `--cluster-listen`/`--cluster-peer`/
  `--cluster-secret`），避免 flag 正则把它拆成未定义的 `--cluster-`；保持文档可读。
- 更新脚本顶部扫描范围/检查项注释与最终输出（markdown 数自动变化）；确保现有
  `docs/book`/README 的所有 link/flag/metric 断言仍绿。
- 同步 `.trellis/spec/backend/distribution.md` 的 `check-docs.sh` 契约与 Validation 矩阵。

### 5.2 `ci.yml`

- 顶部注释：五条 → 六条与平台无关必需作业，加入 `examples` 描述。
- 新增 `examples` job（`runs-on: ubuntu-24.04`）：
  - checkout（现有固定 SHA）；
  - `Ensure python3-yaml`（若 `python3 -c 'import yaml'` 失败则 `sudo apt-get update && sudo apt-get install -y python3-yaml`）；
  - `docker compose version` 断言；
  - `bash script/ci/check-examples.sh`。
- 不改现有 jobs 语义/action SHA。

### 5.3 `release-preflight.yml`

- 在合适位置（Gates 之后、lab 之前或之后，保持只读）增加：
  - `Docs check (check-docs)`: id `docs`, `continue-on-error: true`, `bash script/ci/check-docs.sh`
    （允许其内部按需 build lean 二进制）；
  - `Setup Helm v3.16.4`: 使用与 ci.yml 相同的 `azure/setup-helm@2f5e7bc67f1f9972ab16657bb795f36d8f04de0e # v5.1.0`；
  - `Helm gates (check-helm)`: id `helm`, `continue-on-error: true`, `bash script/ci/check-helm.sh`；
  - `Contrib examples (check-examples)`: id `examples`, `continue-on-error: true`,
    确保 PyYAML（缺失时 apt install `python3-yaml`）、断言 `docker compose version`、
    `bash script/ci/check-examples.sh`。
- Summary env 增加 `DOCS` / `HELM` / `EXAMPLES`，verdict 循环包含三者，summary 表格新增对应行；
  保持全 `success` 才 PASS。更新 workflow 顶部注释与 Summary 文案。
- 不改任何发布/写操作与版本输入约束。

### 5.4 规范/文档同步

- `.trellis/spec/backend/distribution.md`：
  - `check-docs.sh` 扫描范围加 `contrib/README.md`；
  - 新增 `check-examples.sh` 入口签名/契约/校验命令；
  - 更新多实例/联邦示例契约（plain 的 Recreate/health 0.0.0.0/ports；check-docs 现覆盖 contrib README）；
  - Validation 矩阵补充 examples 失败语义。
- `.trellis/spec/backend/quality-gates.md`：新增 `check-examples.sh` 与 CI `examples` job、preflight
  的 docs/helm/examples 纳入判定；更新对应验收清单。
- `contrib/README.md`：文件表/简介补充 `bash script/ci/check-examples.sh`（新旧示例校验）与 CI/preflight 说明；
  plain 多实例健康监听说明；不重复行为表。
- `README.md`：部署清单表后的校验方式可提及 `bash script/ci/check-examples.sh`。
- `CHANGELOG.md` `## Unreleased` 增加本轮 C1-C4 条目（中文，按现有风格；不 bump 版本）。

## 6. 验证命令

```bash
cd /data/project/rstun
bash script/ci/check-examples.sh
bash script/ci/check-docs.sh --no-build
bash script/ci/check-version-pins.sh
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
# 反证（必须能红）：临时改 fixture/副本验证 check-examples 失败可定位；不保留改坏文件
python3 - <<'PY'  # 可选：YAML/JSON 结构自检
...
PY
```

- 提交后等 CI（含新 examples job）与 push 触发的 docs/其他 workflow 全绿；记录证据并归档任务。

## 7. 回滚与风险

- 变更集中在 scripts/CI/contrib/docs/spec/CHANGELOG，不影响二进制产物；按显式文件清单回退。
- 风险：PyYAML 在 runner 缺失 → workflow 步骤安装；Compose `--format json` 版本兼容 →
  ubuntu runner 提供，脚本前置 `docker compose version` 并在说明中注明；check-docs 新扫描
  contrib README 可能暴露未登记 flag → 用白名单/改具体 flag 解决并本地/CI 双绿；
  preflight 新增步骤耗时增加但只读且必要。
