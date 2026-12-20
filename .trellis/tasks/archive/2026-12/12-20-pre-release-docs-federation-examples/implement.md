# 执行计划：清理过期文档并补 K8s/Compose 联邦示例

## 1. 变更清单

1. **过期文档清理**
   - `README.md`：安装表 Cargo 行改为 `已发布 \`26.410.110\`；从源码树用 \`cargo install --path .\``
     （保留版本钉死点锚串 `已发布 \`26.410.110\``）。
   - `contrib/README.md`：Helm 示例注意中去掉「当前为 `26.410.110`」硬编码，改为指向
     `contrib/helm/values.yaml` / release-prep。
2. **K8s 联邦示例**（`contrib/k8s/multi-instance-federation.yaml`）
   - 两 Deployment `rstun-a` / `rstun-b`，`hostNetwork: true`、节点 `NODE_A` / `NODE_B`、
     镜像 `ghcr.io/exvlan/rstun:latest`（注释：需 26.410.111+ 或 main 构建）。
   - 参数：
     * a：`--listen NODE_A:3478 --alt-peer b --alt-port 3479 --cluster-listen NODE_A:34970`
       `--cluster-peer a@NODE_A:34970 --cluster-peer b@NODE_B:34970 --cluster-instance-id a`
     * b：`--listen NODE_B:3478 --alt-peer a --alt-port 3479 --cluster-listen NODE_B:34970`
       `--cluster-peer ...（同一成员表）... --cluster-instance-id b`
     * 两成员共同 TURN 参数与分片 TCP relay 段；secret 走 env（`AUTH_SECRET` / `CLUSTER_SECRET` /
       `TURN_USER` / `TURN_PASS`）。
   - Pod `ports` 声明 `stun-udp` 3478/UDP、`stun-tcp` 3478/TCP、`stun-alt-udp` 3479/UDP、
     `cluster-udp`/`cluster-tcp` 34970；health 绑 `0.0.0.0:9100`（hostNetwork kubelet 可探）。
   - 头部注释说明：NODE_A/NODE_B 替换为节点具体 IPv4，`listen IP == cluster-peer IP`，
     两成员共同 `altPort`，节点防火墙/安全组放行 3478/udp+tcp、3479/udp、34970/tcp+udp、
     relay 段；`--tcp` 下联邦 TCP Binding 不返回 5780 属性；保留 plain 示例交叉引用。
3. **Compose 联邦示例**（`contrib/docker/compose-federation.yaml`）
   - `rstun-a` / `rstun-b` 均 `network_mode: host`，分别监听 `127.0.0.2` / `127.0.0.1`；
     镜像 `${RSTUN_IMAGE:-ghcr.io/exvlan/rstun:latest}`（注释需 26.410.111+ 或 main）。
   - a：`--listen=127.0.0.2:3478 --tcp --alt-peer=b --alt-port=3479 --turn --realm=example.org
     --relay-ports=49152-50999 --turn-tcp-relay --tcp-relay-ports=51000-51099
     --cluster-listen=127.0.0.2:34970 --cluster-peer=a@127.0.0.2:34970
     --cluster-peer=b@127.0.0.1:34970 --cluster-instance-id=a
     --health-listen=127.0.0.2:9100 --drain-timeout=5`
   - b 对称：`127.0.0.1`、`--alt-peer=a`、`--tcp-relay-ports=51100-51199`、
     `--health-listen=127.0.0.1:9100`。
   - `environment:` 提供 `RSTUN_CLUSTER_SECRET` / `RSTUN_AUTH_SECRET` / `RSTUN_AUTH_USER` /
     `RSTUN_AUTH_PASS`（用 `${VAR:-change-me}` 占位并提示生产替换），不把密钥写进 command；
     healthcheck 分别访问 `127.0.0.2:9100` / `127.0.0.1:9100`。
   - 头部注释说明同机 loopback 演示、生产改真实 IP/不同主机、防火墙放行 alt 端口、镜像版本门槛。
4. **文档/规范/CHANGELOG**
   - `contrib/README.md`：文件表新增两文件；多实例章节指向联邦示例；Docker Compose / Kubernetes
     章节补示例运行/校验命令与关键约束；Helm 注意去硬编码。
   - `docs/book/src/nat-discovery.md`：联邦章节补 K8s/Compose 示例入口（链接到 contrib 文件）。
   - `README.md`：部署清单表新增两文件。
   - `.trellis/spec/backend/distribution.md`：在适当契约行补充 K8s/Compose 联邦示例位置与门槛。
   - `CHANGELOG.md`：`## Unreleased` 增加「文档与部署示例」条目。
   - 可给既有 `contrib/k8s/multi-instance.yaml`、`contrib/docker/compose.yaml` 加一行联邦示例交叉引用。

## 2. 验证命令

```bash
cd /data/project/rstun
python3 - <<'PY'
import yaml, pathlib
for f in ["contrib/k8s/multi-instance-federation.yaml", "contrib/k8s/multi-instance.yaml"]:
    docs = list(yaml.safe_load_all(pathlib.Path(f).read_text()))
    assert docs
print("k8s yaml parse ok")
PY
docker compose -f contrib/docker/compose-federation.yaml config
docker compose -f contrib/docker/compose.yaml config
bash script/ci/check-version-pins.sh
bash script/ci/check-docs.sh --no-build
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
# 若本机二进制可用：按 compose 参数用 target/debug/rstun（替换镜像命令）起两实例，curl healthz 应 ok
```

## 3. 回滚与风险

- 仅文档/示例文件，按显式文件清单回退；不执行 `git restore .` / `reset --hard`。
- 主要风险：K8s 示例占位符与参数不一致、Compose 配置插值/端口冲突、文档链接或版本钉死点破坏。
  用 YAML/Compose 解析 + 逐参数断言 + check-docs/version-pins 兜底。
- 不执行任何正式发布/远端写入（除常规 git push 本任务提交与任务归档提交）。
