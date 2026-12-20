# 发布前收尾：示例校验门禁与文档/K8s 示例修正

## Goal

在发布 `26.410.111` 前补齐四项链路：为 `contrib/` 的 K8s/Compose 示例建立可执行自动校验门禁
（C1），修正文档站里与已实现 RFC 6062 矛盾的过期描述（C2），修复既有 plain K8s 多实例示例的
Recreate/健康检查/ports 问题（C3），并扩展 `check-docs` 覆盖 `contrib/README.md`、把
docs/helm/examples 门禁纳入 `release-preflight`（C4）。

## Requirements

- **R1 / C1 示例自动校验门禁**
  - 新增 `script/ci/check-examples.sh`，并在 CI 增加必需 job（与 `check-helm` 同级、独立于 rust
    test 矩阵）运行它。
  - K8s 校验：用 PyYAML 解析 `contrib/k8s/*.yaml` 全部文档；断言资源结构合法、跨文件
    `(kind, name)` 唯一、Deployment selector 不重叠；对本仓库示例断言关键契约：
    - 所有 `hostNetwork` Deployment 均 `strategy.type == Recreate`；
    - plain `multi-instance.yaml`：`rstun-a`/`rstun-b`、hostNetwork、Recreate、各自健康监听
      `0.0.0.0:9100` 可被 probe、`--cluster-listen` 等于自身成员表条目、两成员
      `--cluster-peer` 列表完全一致、每实例 TCP relay 段不重叠、Pod ports 声明齐全；
    - federation `multi-instance-federation.yaml`：`rstun-fed-a`/`rstun-fed-b`、独立
      labels/selectors、hostNetwork、Recreate、具体 IPv4 `--listen` 与自身 `--cluster-peer` IP
      一致、`--alt-peer` 两环互指、共同显式 `--alt-port 3479`、同一成员表、TCP relay 分片、
      Pod 声明 `stun-alt-udp` 3479/UDP、`RSTUN_CLUSTER_SECRET`/`RSTUN_AUTH_*` 走
      `secretKeyRef` 且相同 CLI flag 不在 args、health 监听 `0.0.0.0:9100`。
  - Compose 校验：用 `docker compose config --format json` 解析
    `contrib/docker/compose.yaml` 与 `contrib/docker/compose-federation.yaml`；断言 plain 单服务
    host 网络与镜像；断言 federation 两服务 host 网络、loopback IP 布局、互指环、共同
    `--alt-port=3479`、相同 cluster peer 列表、各自身份/healthcheck 地址、分片 TCP relay、
    `RSTUN_*` 环境变量注入且密钥不进 command、默认与 `RSTUN_IMAGE` 覆盖插值均生效。
  - 脚本不强依赖 helm；缺少 `python3`/PyYAML/`docker compose` 时明确报错 exit 2（不静默 SKIP，
    该脚本是必需门禁）；一次性跑完所有断言并打印失败清单，全部通过打印断言计数；
    `git diff`/CI 日志可定位到具体断言。
  - `release-preflight` 也运行 `check-examples.sh`（见 R4）。

- **R2 / C2 RFC 6062 过期文档修正**
  - `docs/book/src/index.md` 范围声明不再写“**不做** TCP allocation（RFC 6062）”，应说明
    RFC 6062 TCP allocation（`--turn-tcp-relay`，默认关）支持出站/被动双向；不做的仍为
    ACME/OCSP、租户/数据库/配置文件等。
  - `docs/book/src/faq.md` “能替代 coturn 吗”不再把 TCP allocation（RFC 6062）列为不能替代的
    原因；改为列 ACME 自动证书/多租户数据库等真实差异，并指向 TURN 差异表。
  - `docs/book/src/turn.md` 的“其它 transport”行不再把 RFC 6062 写成“仅出站 `Connect` +
    `ConnectionBind`”，与同页 RFC 6062 小节（含被动 `ConnectionAttempt`）及 protocol.md 一致。
  - 顺便消除明显的安装路径计数 stale（若改动低风险）：`docs/book/src/index.md` “四条安装路径”、
    `README.md` “四条主路径”与表格项数不一致时改成不写死数量的表述。

- **R3 / C3 plain K8s 多实例示例修复**
  - `contrib/k8s/multi-instance.yaml` 两个 Deployment 补 `strategy: { type: Recreate }`；
    `--health-listen` 从 `127.0.0.1:9100` 改为 `0.0.0.0:9100`（kubelet 从节点侧 probe 需可达），
    并在 Pod 声明 `stun-udp`/`stun-tcp` 3478、`cluster-udp`/`cluster-tcp` 34970 与健康端口
    （与 federation 示例同风格），头部注释说明 9100 需节点防火墙限源。
  - 同步 `contrib/README.md`（如有需要说明 plain 示例健康绑定/firewall）与
    `.trellis/spec/backend/distribution.md` 的多实例示例契约；不改变 plain 拓扑/成员表语义。

- **R4 / C4 check-docs 覆盖与 release-preflight 补强**
  - `script/ci/check-docs.sh` 扫描范围增加 `contrib/README.md`（仍保持 `docs/book/src/**` +
    仓库根 `*.md`）；为 `contrib/README.md` 里的非 rstun CLI flag（kubectl/helm/useradd/
    systemctl/gen-brew 等）补 `ALLOW_NON_RSTUN` 白名单并写理由；消除或合规化 `--cluster-*` 这类
    会被正则拆成未定义 flag 的写法（改文档成具体参数名）。脚本头部说明与扫描数量保持准确。
  - `ci.yml` 增加 examples job，并把顶部“另有五条”注释更新为实际作业数；示例 job 在运行脚本前
    确认 PyYAML 与 docker compose 可用（runner 缺 PyYAML 时安装 python3-yaml），防止静默跳过。
  - `release-preflight.yml` 新增必需门禁步骤：`check-docs.sh`、`check-helm.sh`（`setup-helm` 钉
    v3.16.4，与 ci.yml 同 action SHA）、`check-examples.sh`（缺 PyYAML 时安装 python3-yaml，
    确认 docker compose 可用），并把这些结果纳入 Summary 表与 PASS/FAIL 判定（任一失败则
    preflight 红）。不改变 preflight 只读承诺与发布动作。
  - 同步 `.trellis/spec/backend/distribution.md`、`.trellis/spec/backend/quality-gates.md` 的
    脚本契约/门禁说明；`contrib/README.md`/`README.md` 如需说明校验命令同步更新。

- **R5 文档与变更记录**
  - 更新 `CHANGELOG.md` `## Unreleased`（不 bump 版本）。
  - 不修改二进制协议/实现、`Cargo.toml`/`Cargo.lock` 版本、6 处版本钉死点取值，不执行任何
    release-prep/Release/tag/镜像/crate/Pages/Homebrew/EXVlan 写入。

## Out of Scope

- 不重新设计 Helm chart、不改变 RFC 5780 联邦/集群二进制行为。
- 不正式发布 `26.410.111`，不触发 `release-prep dry_run=false` / `release.yml`。

## Acceptance Criteria

- [ ] `bash script/ci/check-examples.sh` 通过并输出断言计数；人为破坏任一关键断言（如删
      `Recreate`/改 `--alt-peer`/改 compose env/注入重复 Deployment 名称）时脚本非 0 退出并
      打印具体失败项。
- [ ] `bash script/ci/check-docs.sh --no-build` 通过且输出扫描的 markdown 数量包含
      `contrib/README.md`；`contrib/README.md` 中 `--flag` 与链接/锚点均被检查。
- [ ] `bash script/ci/check-version-pins.sh`、`HELM=... bash script/ci/check-helm.sh` 通过。
- [ ] C2 文档不再出现“不做 TCP allocation（RFC 6062）”“需要 TCP allocation 不能替代 coturn”
      “RFC 6062 仅出站”等矛盾说法；`check-docs` 链接/flag 全绿。
- [ ] C3 `contrib/k8s/multi-instance.yaml` 两个 Deployment 均有 `Recreate`、`0.0.0.0:9100`
      健康监听与完整 ports；K8s YAML/断言通过，plain/fed 示例仍可同目录 apply 无冲突。
- [ ] `ci.yml` 的 examples job 与 `release-preflight.yml` 的 docs/helm/examples 步骤配置正确，
      action SHA 全 40 位且与同仓一致；preflight Summary 展示三项状态并参与 verdict。
- [ ] 独立冷上下文复核无 Blocking/Should-fix；提交并推送后 CI 全绿（含新 examples job）；
      任务归档并推送归档 commit。
