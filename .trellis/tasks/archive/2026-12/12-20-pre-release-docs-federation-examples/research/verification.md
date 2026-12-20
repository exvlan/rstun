# 验证证据：清理过期文档并补 K8s/Compose 联邦示例

日期：2026-12-20

## 本地关键命令（主会话复核抽检）

```text
$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 18 个 markdown、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ docker compose -f contrib/docker/compose-federation.yaml config >/dev/null
$ docker compose -f contrib/docker/compose.yaml config >/dev/null
compose configs OK

$ HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）
```

## 独立复核（trellis-check 冷上下文）

- 第一轮发现并已修复：B1（README 可复制命令的非法 `<... 或 ...>` shell 占位符）、
  B2（新 K8s 示例与 plain 示例同名 Deployment/selector，目录 apply 会冲突）、
  S1（规范错误声称 check-docs 覆盖 contrib/README.md）、
  S2（hostNetwork 示例缺 `strategy: Recreate`）、
  S3（README 部署表缺 plain K8s 行、pod 查询标签不匹配）、
  Nit（本机端口占用处理提示）。
- 第二轮复核确认全部关闭，剩余 Blocking / Should-fix / Nit 均为无。
- 第二轮复核实际输出摘要：
  - `k8s coexistence + federation assertions: OK; names = ['rstun-a', 'rstun-b', 'rstun-fed-a', 'rstun-fed-b']`
  - `k8s strategy Recreate: OK; labels/selectors disjoint: OK`
  - `compose federation assertions: OK`
  - `contrib/docs link check: OK`
  - `check-version-pins` / `check-docs` / `check-helm` 均 exit 0。

## 二进制启动冒烟（实现子代理）

本机 `127.0.0.1:3478` 被系统 `turnserver`（pid 4880）占用，因此按相同拓扑改用空闲
loopback `127.0.0.2` / `127.0.0.3` 启动两实例：

```text
health_ok=1
a={"status":"ok","listeners":3}
b={"status":"ok","listeners":3}
INFO rstun: rstun: RFC 5780 federation enabled (four-address ring via --alt-peer) instance=a primary=127.0.0.2:3478 alt=127.0.0.2:3479 successor=b ...
INFO rstun: rstun: RFC 5780 federation enabled (four-address ring via --alt-peer) instance=b primary=127.0.0.3:3478 alt=127.0.0.3:3479 successor=a ...
```

示例注释与 `contrib/README.md` 已注明本机端口被占用（例如系统 turnserver）时的处理方式。

## 远端 CI（提交 `54ee691`）

- CI run `50567276938`（https://github.com/exvlan/rstun/actions/runs/50567276938）：success
  （含 version pins / helm 188 assertions / docs / ubuntu+macos+windows test / smoke / packaging）。
- Docs run `50567276966`（https://github.com/exvlan/rstun/actions/runs/50567276966）：success。
- Schedule guard run `50567277006`：success。
