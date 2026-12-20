# 清理过期文档并补 K8s/Compose 联邦示例

## Goal

发布 `26.410.111` 前补齐两项用户指定的收尾内容：清理过期文档说明，并在
`contrib/` 中补充 Kubernetes 与 Docker Compose 的 RFC 5780 集群联邦
（`--alt-peer` / `--alt-port`）示例，确保文档、示例与二进制/Helm 契约一致。

## Requirements

- **R1 过期文档清理**
  - 修正 `README.md` 安装表中 Cargo 行已过期的预发布/dev crate 说明：当前正式版为
    `26.410.110`，不得再写成「预发布，dev crate 已 yank，`cargo install rstun` 仍拿到
    `26.410.107`」。
  - 全仓扫描固定版本号/预发布说明残留（排除历史 `CHANGELOG.md` 条目与历史基线说明）；
    发现的易过期硬编码（如 `contrib/README.md` 的「当前为 `26.410.110`」）改为不写死当前版本。
  - 不改 6 处版本钉死点的取值与 `Cargo.toml` 版本（仍为 `26.410.110`），不改二进制行为。

- **R2 新增 K8s RFC 5780 联邦示例**
  - 新增 `contrib/k8s/multi-instance-federation.yaml`：两成员 deployment 示例，演示
    `--listen <自身节点 IP>:3478`（必须具体 IPv4，且与 `--cluster-peer` 中自身 IP 一致）、
    `--alt-peer` 互指（a→b→a）、共同显式 `--alt-port 3479`、`--cluster-*` 与 `--turn` 参数；
    明确每个成员需放行 `alt` UDP 端口。
  - 保留既有 `contrib/k8s/multi-instance.yaml` 非联邦示例不变（仅可加交叉引用注释）。
  - 示例镜像说明必须注明：`--alt-peer` 需要包含该特性的镜像（`26.410.111+` 或 main 构建；
    `:latest` 在发布前可能仍是不支持联邦的旧版本）。

- **R3 新增 Compose RFC 5780 联邦示例**
  - 新增 `contrib/docker/compose-federation.yaml`：同机两实例 `network_mode: host`
    最小可运行示例，分别绑定 `127.0.0.2` / `127.0.0.1`，两成员互指、共同 `altPort=3479`、
    集群帧密钥通过 `RSTUN_CLUSTER_SECRET` 环境变量注入（不写进 args），TURN 认证可用
    `RSTUN_*` 环境变量；TCP relay 段按实例分片，UDP relay 段可共用；两个 healthcheck
    分别访问各自监听 IP 的运维端口。
  - 明确注释这是同机 loopback 演示；生产应让每个成员位于不同主机/netns 并使用真实可达 IP，
    且保持 `listen IP == cluster-peer IP`、共同 `altPort`、放行 `altPort/udp`。
  - 保留既有 `contrib/docker/compose.yaml` 单服务示例不变（仅可加交叉引用注释）。

- **R4 文档与交叉引用**
  - `contrib/README.md`：文件表、多实例章节、Docker Compose / Kubernetes 章节补充联邦示例
    与运行/校验命令；Helm 章节的版本说明去掉「当前为 `26.410.110`」硬编码；明确镜像版本门槛。
  - `docs/book/src/nat-discovery.md`：在联邦章节补充 K8s / Compose 示例入口与关键约束。
  - `README.md`：部署清单表补充新示例文件。
  - `.trellis/spec/backend/distribution.md`：同步多实例示例/文档校验契约（如涉及）。
  - `CHANGELOG.md`：`## Unreleased` 增加文档与示例补充条目（不 bump 版本）。

## Out of Scope

- 不改二进制、Helm 模板、protocol/测试逻辑与 6 处版本钉死点取值。
- 不执行 `release-prep` 正式发布、tag、Release、镜像、crates.io、Pages、Homebrew tap 或 EXVlan 通知。
- 不修改既有 plain multi-instance / compose 示例的参数行为。

## Acceptance Criteria

- [ ] `README.md` Cargo 行不再出现过期的预发布/dev crate 说明，仍保留 `已发布 \`26.410.110\``
      以通过 `check-version-pins.sh`。
- [ ] 新增 `contrib/k8s/multi-instance-federation.yaml` 与 `contrib/docker/compose-federation.yaml`，
      参数、端口、secret 注入和环境变量符合上述契约，并含镜像版本/生产部署注意事项。
- [ ] `docker compose -f contrib/docker/compose-federation.yaml config` 与既有
      `contrib/docker/compose.yaml config` 均通过；K8s YAML 可被解析器解析且断言关键参数/端口/
      镜像说明存在；如本机有可用二进制，按示例参数起两实例验证联邦启动成功。
- [ ] `bash script/ci/check-version-pins.sh`、`bash script/ci/check-docs.sh --no-build`、
      `bash script/ci/check-helm.sh`（可用本机 helm v3.16.4 复跑）通过；文档链接可达。
- [ ] 文档、规范、CHANGELOG 与示例一致；独立冷上下文复核无 Blocking 问题。
- [ ] 提交并推送后 CI（docs / version-pins / helm 等）全绿；任务归档并推送归档 commit。
