#!/usr/bin/env bash
#
# script/ci/check-examples.sh —— contrib 部署示例校验门禁（K8s YAML + Docker Compose）
#
# 为什么需要它：`contrib/k8s/*.yaml` 与 `contrib/docker/compose*.yaml` 是用户直接抄走的
# 部署示例，参数写错（缺少 Recreate、健康监听绑回环、联邦环写反、密钥落到 command 等）
# 只有真部署时才暴露。这个脚本把关键契约变成可执行断言（CI 的 `examples` 作业与
# release-preflight 都跑它）。
#
# 检查内容（全部断言一次跑完，任一失败 exit 1）：
#   1. K8s（PyYAML 解析 contrib/k8s/*.yaml 全部文档）：
#      - 每份文档是 mapping 且含 apiVersion/kind/metadata.name；
#      - 跨文件 (kind, metadata.name) 唯一；Deployment selector 两两不重叠；
#      - 所有 hostNetwork Deployment 必须 strategy.type == Recreate；
#      - plain multi-instance.yaml / federation multi-instance-federation.yaml /
#        deployment.yaml 的关键参数、端口、健康监听、成员表、relay 段与 Secret 注入；
#   2. Compose（`docker compose -f ... config --format json`）：
#      - plain compose.yaml：单服务 host 网络、镜像、listen/tcp、healthcheck；
#      - compose-federation.yaml：两服务 host 网络、loopback 布局、互指联邦环、共同
#        --alt-port 3479、同一 cluster-peer 列表、分片 TCP relay、healthcheck 地址、
#        RSTUN_* 环境变量注入且密钥不进 command；
#      - RSTUN_IMAGE / RSTUN_CLUSTER_SECRET / RSTUN_AUTH_SECRET 覆盖插值生效。
#
# 依赖：bash、python3 + PyYAML、docker compose（v2+，支持 `config --format json`）。
#       缺任一依赖 → 打印安装提示并 exit 2（**不**静默 SKIP：这是必需门禁）。
# 退出码：全部通过 0（打印断言计数）；断言失败 1（打印每条 FAIL 与总数）；环境缺工具 2。
#
# 用法：
#   bash script/ci/check-examples.sh
#
# 反证（必须能红）：删掉任一 Deployment 的 `strategy: Recreate`、改 `--alt-peer`、
# 在 compose command 注入明文 secret、或制造重复 Deployment 名称后重跑，脚本必须非 0
# 退出并打印对应的 FAIL 行。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

case "${1:-}" in
  -h | --help)
    sed -n '2,/^set -euo pipefail$/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  "")
    ;;
  *)
    echo "check-examples: 未知参数 $1（仅支持 --help）" >&2
    exit 2
    ;;
esac

die_env() {
  echo "check-examples: $*" >&2
  exit 2
}

command -v python3 >/dev/null 2>&1 ||
  die_env "缺少 python3（需要 python3 + PyYAML：Debian/Ubuntu 安装 python3 python3-yaml）"

python3 -c 'import yaml' >/dev/null 2>&1 ||
  die_env "缺少 PyYAML（Debian/Ubuntu：sudo apt-get install -y python3-yaml）"

command -v docker >/dev/null 2>&1 ||
  die_env "缺少 docker（需要 docker compose v2+，且支持 'docker compose config --format json'）"

docker compose version >/dev/null 2>&1 ||
  die_env "docker compose 不可用（需要 Compose v2 插件：docker compose version）"

DOC_ROOT="$ROOT" python3 - <<'PY'
import json
import os
import pathlib
import re
import subprocess
import sys

import yaml

ROOT = pathlib.Path(os.environ["DOC_ROOT"])

checks = 0
failures = []


def check(cond, msg):
    global checks
    checks += 1
    if not cond:
        failures.append(msg)
    return bool(cond)


def rel(path):
    try:
        return str(path.relative_to(ROOT))
    except ValueError:
        return str(path)


def parse_args(args):
    """把 CLI token 列表解析成 {flag: [values...]}（支持 --flag=value 与 --flag value）。"""
    flags = {}
    i = 0
    if not isinstance(args, list):
        return flags
    while i < len(args):
        tok = args[i]
        if not isinstance(tok, str):
            i += 1
            continue
        if tok.startswith("--"):
            if "=" in tok:
                name, value = tok.split("=", 1)
                flags.setdefault(name, []).append(value)
                i += 1
            elif i + 1 < len(args) and isinstance(args[i + 1], str) and not args[i + 1].startswith("--"):
                flags.setdefault(tok, []).append(args[i + 1])
                i += 2
            else:
                flags.setdefault(tok, []).append(True)
                i += 1
        else:
            i += 1
    return flags


def one(flags, name):
    values = flags.get(name)
    if isinstance(values, list) and len(values) == 1:
        return values[0]
    return None


def list_values(flags, name):
    values = flags.get(name)
    return values if isinstance(values, list) else []


def parse_range(value):
    if not isinstance(value, str):
        return None
    m = re.fullmatch(r"(\d+)-(\d+)", value.strip())
    if not m:
        return None
    lo, hi = int(m.group(1)), int(m.group(2))
    if lo > hi:
        return None
    return (lo, hi)


def ranges_overlap(a, b):
    return a[0] <= b[1] and b[0] <= a[1]


# ---- 读取 Cargo.toml 版本（用于 plain compose 的镜像钉死断言）----------------
cargo_version = None
cargo_toml = ROOT / "Cargo.toml"
if cargo_toml.is_file():
    m = re.search(r'^version\s*=\s*"([^"]+)"', cargo_toml.read_text(encoding="utf-8"), re.M)
    if m:
        cargo_version = m.group(1)
check(cargo_version is not None, "Cargo.toml: 读不到 version（无法核对 compose 镜像钉死版本）")

# ============================================================================
# 1. Kubernetes 示例
# ============================================================================
k8s_dir = ROOT / "contrib/k8s"
yaml_files = sorted(k8s_dir.glob("*.yaml")) if k8s_dir.is_dir() else []
check(len(yaml_files) > 0, f"{rel(k8s_dir)}: 找不到任何 *.yaml")

resources = []  # (path, doc, relpath)
for path in yaml_files:
    rp = rel(path)
    try:
        docs = list(yaml.safe_load_all(path.read_text(encoding="utf-8")))
    except yaml.YAMLError as exc:
        check(False, f"{rp}: YAML 解析失败: {exc}")
        continue
    check(len(docs) > 0, f"{rp}: 没有任何 YAML 文档")
    for idx, doc in enumerate(docs, 1):
        if not isinstance(doc, dict):
            check(False, f"{rp} doc#{idx}: 不是 mapping（实际 {type(doc).__name__}）")
            continue
        kind = doc.get("kind")
        metadata = doc.get("metadata")
        name = metadata.get("name") if isinstance(metadata, dict) else None
        ok = (
            isinstance(doc.get("apiVersion"), str) and bool(doc.get("apiVersion"))
            and isinstance(kind, str) and bool(kind)
            and isinstance(metadata, dict)
            and isinstance(name, str) and bool(name)
        )
        check(ok, f"{rp} doc#{idx}: 缺少 apiVersion/kind/metadata.name（实际 kind={kind!r} name={name!r}）")
        if ok:
            resources.append((path, doc, rp, idx))

# 跨文件 (kind, name) 唯一
seen_resources = {}
for path, doc, rp, idx in resources:
    key = (doc["kind"], doc["metadata"]["name"])
    if key in seen_resources:
        check(
            False,
            f"{rp} doc#{idx}: 资源 {key[0]}/{key[1]} 重复定义（首次出现于 {seen_resources[key]}；"
            "同目录 kubectl apply 会互相覆盖）",
        )
    else:
        seen_resources[key] = f"{rp} doc#{idx}"
        check(True, "")

# 收集 Deployment 与 selector
deployments = {}  # name -> (doc, rp)
deployment_selectors = []
for path, doc, rp, idx in resources:
    if doc["kind"] != "Deployment":
        continue
    name = doc["metadata"]["name"]
    deployments[name] = (doc, rp)
    spec = doc.get("spec") or {}
    selector = ((spec.get("selector") or {}).get("matchLabels")) or {}
    template = ((spec.get("template") or {}).get("metadata") or {}).get("labels") or {}
    sel_items = selector if isinstance(selector, dict) else {}
    tpl_items = template if isinstance(template, dict) else {}
    check(bool(sel_items), f"{rp} Deployment/{name}: spec.selector.matchLabels 必须非空")
    check(
        set(sel_items.items()) <= set(tpl_items.items()),
        f"{rp} Deployment/{name}: selector.matchLabels 必须匹配 template.metadata.labels",
    )
    deployment_selectors.append((name, sel_items, tpl_items, rp))


def selectors_conflict(name1, sel1, tpl1, name2, sel2, tpl2):
    """两个 Deployment 的 selector 是否会命中对方 Pod（同目录 apply 时争抢 Pod）。

    每个 Deployment 的 selector 必须匹配自己的 template labels（前面已断言）；只要
    selector1 匹配 template2 的 labels（或反过来），两边的 Pod 就可能被对方接管。
    """
    def matches(sel, labels):
        return bool(sel) and set(sel.items()) <= set(labels.items())

    return matches(sel1, tpl2) or matches(sel2, tpl1)


# Deployment selector 两两不得命中对方 Pod
for i in range(len(deployment_selectors)):
    for j in range(i + 1, len(deployment_selectors)):
        n1, s1, t1, rp1 = deployment_selectors[i]
        n2, s2, t2, rp2 = deployment_selectors[j]
        check(
            not selectors_conflict(n1, s1, t1, n2, s2, t2),
            f"{rp1} Deployment/{n1} 与 {rp2} Deployment/{n2} 的 selector.matchLabels 重叠："
            f"{s1!r} vs {s2!r}（同目录 apply 时两个 Deployment 会争抢 Pod）",
        )

# 所有 hostNetwork Deployment 必须 Recreate
for path, doc, rp, idx in resources:
    if doc["kind"] != "Deployment":
        continue
    name = doc["metadata"]["name"]
    spec = doc.get("spec") or {}
    pod = ((spec.get("template") or {}).get("spec")) or {}
    if pod.get("hostNetwork") is True:
        strategy_type = (spec.get("strategy") or {}).get("type")
        check(
            strategy_type == "Recreate",
            f"{rp} Deployment/{name}: hostNetwork Deployment 必须 strategy.type == Recreate"
            f"（实际 {strategy_type!r}；滚动更新会抢 3478 端口）",
        )


def find_deploy(filename, name):
    for path, doc, rp, idx in resources:
        if path.name == filename and doc["kind"] == "Deployment" and doc["metadata"]["name"] == name:
            return doc, rp
    return None, None


def member_parts(filename, name):
    doc, rp = find_deploy(filename, name)
    if doc is None:
        check(False, f"contrib/k8s/{filename}: 缺少 Deployment/{name}")
        return None
    spec = doc.get("spec") or {}
    template = spec.get("template") or {}
    tpl_meta = template.get("metadata") or {}
    pod = template.get("spec") or {}
    containers = pod.get("containers") or []
    if not isinstance(containers, list):
        containers = []
    if not check(len(containers) == 1, f"{rp} Deployment/{name}: 期望 1 个 container，实际 {len(containers)}"):
        return None
    container = containers[0]
    if not isinstance(container, dict):
        check(False, f"{rp} Deployment/{name}: container 不是 mapping")
        return None
    check(
        container.get("name") == "rstun",
        f"{rp} Deployment/{name}: container 名称应为 rstun",
    )
    check(pod.get("hostNetwork") is True, f"{rp} Deployment/{name}: 必须 hostNetwork: true")
    check(
        (spec.get("strategy") or {}).get("type") == "Recreate",
        f"{rp} Deployment/{name}: 必须 strategy.type == Recreate",
    )
    flags = parse_args(container.get("args") or [])
    return {
        "doc": doc,
        "rp": rp,
        "spec": spec,
        "pod": pod,
        "tpl_meta": tpl_meta,
        "container": container,
        "flags": flags,
    }


def check_ports(container, expected, ctx):
    raw_ports = container.get("ports") or []
    ports = {}
    for p in raw_ports:
        if isinstance(p, dict) and isinstance(p.get("name"), str):
            ports[p.get("name")] = p
    for name, port, proto in expected:
        p = ports.get(name)
        check(
            p is not None
            and p.get("containerPort") == port
            and p.get("protocol", "TCP") == proto,
            f"{ctx}: container ports 缺少/错误 {name}={port}/{proto}（实际 {p!r}）",
        )


def env_by_name(container):
    out = {}
    for item in container.get("env") or []:
        if isinstance(item, dict) and isinstance(item.get("name"), str):
            out[item["name"]] = item
    return out


def check_secret_ref(env_entry, ctx, env_name):
    ok = False
    if isinstance(env_entry, dict) and "value" not in env_entry:
        vf = env_entry.get("valueFrom") or {}
        skr = vf.get("secretKeyRef") or {}
        ok = (
            isinstance(skr.get("name"), str) and bool(skr.get("name"))
            and isinstance(skr.get("key"), str) and bool(skr.get("key"))
        )
    check(ok, f"{ctx}: env {env_name} 必须用 valueFrom.secretKeyRef（不得写明文 value）")


def check_health(flags, pod, container, ctx):
    check(
        one(flags, "--health-listen") == "0.0.0.0:9100",
        f"{ctx}: --health-listen 应为 0.0.0.0:9100（kubelet 从节点侧 probe 需可达；实际 "
        f"{one(flags, '--health-listen')!r}）",
    )
    probe = container.get("readinessProbe") or {}
    http_get = probe.get("httpGet") or {}
    port = http_get.get("port")
    port_ok = port == 9100
    if isinstance(port, str):
        for p in container.get("ports") or []:
            if isinstance(p, dict) and p.get("name") == port:
                port_ok = p.get("containerPort") == 9100 and p.get("protocol", "TCP") == "TCP"
                break
    check(
        http_get.get("path") == "/healthz" and port_ok,
        f"{ctx}: readinessProbe 应探测 /healthz on 9100（端口可写 9100 或指向 9100 的命名端口；实际 {probe!r}）",
    )


def derive_peer(peers, instance_id, ctx):
    matches = [
        p.split("@", 1)[1]
        for p in peers
        if isinstance(p, str) and p.startswith(instance_id + "@") and "@" in p
    ]
    check(
        len(matches) == 1,
        f"{ctx}: --cluster-peer 里应恰有一条 {instance_id}@<addr>（实际 {matches!r}，全部 {peers!r}）",
    )
    return matches[0] if len(matches) == 1 else None


# ---- plain multi-instance.yaml ---------------------------------------------
PLAIN_MEMBERS = {"a": "NODE_A", "b": "NODE_B"}
PLAIN_PEERS = ["a@NODE_A:34970", "b@NODE_B:34970"]
PLAIN_TCP_RELAY = {"a": "51000-51099", "b": "51100-51199"}
PLAIN_PORTS = [
    ("stun-udp", 3478, "UDP"),
    ("stun-tcp", 3478, "TCP"),
    ("cluster-udp", 34970, "UDP"),
    ("cluster-tcp", 34970, "TCP"),
    ("health", 9100, "TCP"),
]

plain_infos = {}
for iid in ("a", "b"):
    name = f"rstun-{iid}"
    info = member_parts("multi-instance.yaml", name)
    if info is None:
        continue
    plain_infos[iid] = info
    ctx = f"multi-instance.yaml Deployment/{name}"
    labels = info["doc"].get("metadata", {}).get("labels") or {}
    tpl_labels = info["tpl_meta"].get("labels") or {}
    check(labels.get("app") == "rstun", f"{ctx}: metadata.labels.app 应为 rstun")
    check(labels.get("instance") == iid, f"{ctx}: metadata.labels.instance 应为 {iid}")
    check(tpl_labels.get("app") == "rstun", f"{ctx}: template labels.app 应为 rstun")
    check(tpl_labels.get("instance") == iid, f"{ctx}: template labels.instance 应为 {iid}")
    flags = info["flags"]
    check(
        list_values(flags, "--listen") == ["0.0.0.0:3478"],
        f"{ctx}: --listen 应为 0.0.0.0:3478（实际 {list_values(flags, '--listen')!r}）",
    )
    check(one(flags, "--tcp") is True, f"{ctx}: args 应启用 --tcp")
    check(one(flags, "--turn") is True, f"{ctx}: args 应启用 --turn")
    check(one(flags, "--cluster-instance-id") == iid, f"{ctx}: --cluster-instance-id 应为 {iid}")
    peers = list_values(flags, "--cluster-peer")
    check(
        sorted(peers) == sorted(PLAIN_PEERS),
        f"{ctx}: --cluster-peer 应为完整成员表 {PLAIN_PEERS}（实际 {peers!r}）",
    )
    self_addr = derive_peer(peers, iid, ctx)
    check(
        self_addr == f"{PLAIN_MEMBERS[iid]}:34970",
        f"{ctx}: 成员表里本实例地址应为 {PLAIN_MEMBERS[iid]}:34970（实际 {self_addr!r}）",
    )
    check(
        one(flags, "--cluster-listen") == self_addr,
        f"{ctx}: --cluster-listen 必须逐字等于成员表里本实例条目"
        f"（期望 {self_addr!r}，实际 {one(flags, '--cluster-listen')!r}）",
    )
    check_health(flags, info["pod"], info["container"], ctx)
    check_ports(info["container"], PLAIN_PORTS, ctx)

    relay = parse_range(one(flags, "--relay-ports"))
    tcp_relay = parse_range(one(flags, "--tcp-relay-ports"))
    check(relay == (49152, 50999), f"{ctx}: --relay-ports 应为 49152-50999（实际 {one(flags, '--relay-ports')!r}）")
    check(
        tcp_relay == parse_range(PLAIN_TCP_RELAY[iid]),
        f"{ctx}: --tcp-relay-ports 应为 {PLAIN_TCP_RELAY[iid]}（实际 {one(flags, '--tcp-relay-ports')!r}）",
    )
    if relay is not None and tcp_relay is not None:
        check(
            not ranges_overlap(relay, tcp_relay),
            f"{ctx}: --tcp-relay-ports {PLAIN_TCP_RELAY[iid]} 不得与 --relay-ports 重叠",
        )
    env = env_by_name(info["container"])
    for env_name in ("AUTH_SECRET", "CLUSTER_SECRET", "TURN_USER", "TURN_PASS"):
        check(env_name in env, f"{ctx}: env 缺少 {env_name}")
        if env_name in env:
            check_secret_ref(env[env_name], ctx, env_name)

if "a" in plain_infos and "b" in plain_infos:
    peers_a = list_values(plain_infos["a"]["flags"], "--cluster-peer")
    peers_b = list_values(plain_infos["b"]["flags"], "--cluster-peer")
    check(
        peers_a == peers_b,
        f"multi-instance.yaml: rstun-a 与 rstun-b 的 --cluster-peer 列表必须完全一致"
        f"（a={peers_a!r}, b={peers_b!r}）",
    )
    ra = parse_range(one(plain_infos["a"]["flags"], "--tcp-relay-ports"))
    rb = parse_range(one(plain_infos["b"]["flags"], "--tcp-relay-ports"))
    if ra is not None and rb is not None:
        check(not ranges_overlap(ra, rb), "multi-instance.yaml: 两成员 --tcp-relay-ports 段必须互不重叠")

# ---- federation multi-instance-federation.yaml ----------------------------
FED_PEERS = ["a@NODE_A:34970", "b@NODE_B:34970"]
FED_ALT_PEER = {"a": "b", "b": "a"}
FED_PORTS = [
    ("stun-udp", 3478, "UDP"),
    ("stun-tcp", 3478, "TCP"),
    ("stun-alt-udp", 3479, "UDP"),
    ("cluster-udp", 34970, "UDP"),
    ("cluster-tcp", 34970, "TCP"),
    ("health", 9100, "TCP"),
]
FED_ALT_PORT = "3479"
FED_SECRET_ENV_FLAGS = {
    "RSTUN_CLUSTER_SECRET": "--cluster-secret",
    "RSTUN_AUTH_SECRET": "--auth-secret",
    "RSTUN_AUTH_USER": "--auth-user",
    "RSTUN_AUTH_PASS": "--auth-pass",
}

fed_infos = {}
for iid in ("a", "b"):
    name = f"rstun-fed-{iid}"
    info = member_parts("multi-instance-federation.yaml", name)
    if info is None:
        continue
    fed_infos[iid] = info
    ctx = f"multi-instance-federation.yaml Deployment/{name}"
    labels = info["doc"].get("metadata", {}).get("labels") or {}
    tpl_labels = info["tpl_meta"].get("labels") or {}
    check(labels.get("app") == "rstun-federation", f"{ctx}: metadata.labels.app 应为 rstun-federation")
    check(labels.get("instance") == iid, f"{ctx}: metadata.labels.instance 应为 {iid}")
    check(tpl_labels.get("app") == "rstun-federation", f"{ctx}: template labels.app 应为 rstun-federation")
    check(tpl_labels.get("instance") == iid, f"{ctx}: template labels.instance 应为 {iid}")
    flags = info["flags"]
    peers = list_values(flags, "--cluster-peer")
    check(
        sorted(peers) == sorted(FED_PEERS),
        f"{ctx}: --cluster-peer 应为完整成员表 {FED_PEERS}（实际 {peers!r}）",
    )
    self_addr = derive_peer(peers, iid, ctx)
    self_ip = self_addr.split(":", 1)[0] if self_addr else None
    check(
        self_ip == PLAIN_MEMBERS[iid],
        f"{ctx}: 成员表里本实例 IP 应为 {PLAIN_MEMBERS[iid]}（实际 {self_ip!r}）",
    )
    check(
        one(flags, "--listen") == f"{self_ip}:3478",
        f"{ctx}: --listen 必须是本实例成员表 IP:3478（期望 {self_ip}:3478，实际 {one(flags, '--listen')!r}）",
    )
    check(one(flags, "--cluster-instance-id") == iid, f"{ctx}: --cluster-instance-id 应为 {iid}")
    check(
        one(flags, "--cluster-listen") == self_addr,
        f"{ctx}: --cluster-listen 必须等于成员表里本实例条目（期望 {self_addr!r}，实际 "
        f"{one(flags, '--cluster-listen')!r}）",
    )
    check(
        one(flags, "--alt-peer") == FED_ALT_PEER[iid],
        f"{ctx}: --alt-peer 应为 {FED_ALT_PEER[iid]}（实际 {one(flags, '--alt-peer')!r}）",
    )
    check(
        one(flags, "--alt-port") == FED_ALT_PORT,
        f"{ctx}: --alt-port 应显式为 {FED_ALT_PORT}（实际 {one(flags, '--alt-port')!r}）",
    )
    check("--alt-listen" not in flags, f"{ctx}: 联邦模式不得使用 --alt-listen")
    check_health(flags, info["pod"], info["container"], ctx)
    check_ports(info["container"], FED_PORTS, ctx)

    relay = parse_range(one(flags, "--relay-ports"))
    tcp_relay = parse_range(one(flags, "--tcp-relay-ports"))
    check(relay == (49152, 50999), f"{ctx}: --relay-ports 应为 49152-50999")
    check(
        tcp_relay == parse_range(PLAIN_TCP_RELAY[iid]),
        f"{ctx}: --tcp-relay-ports 应为 {PLAIN_TCP_RELAY[iid]}（实际 {one(flags, '--tcp-relay-ports')!r}）",
    )
    if relay is not None and tcp_relay is not None:
        check(
            not ranges_overlap(relay, tcp_relay),
            f"{ctx}: --tcp-relay-ports 不得与 --relay-ports 重叠",
        )

    env = env_by_name(info["container"])
    args = [str(a) for a in (info["container"].get("args") or [])]
    for env_name, cli_flag in FED_SECRET_ENV_FLAGS.items():
        check(env_name in env, f"{ctx}: env 缺少 {env_name}")
        if env_name in env:
            check_secret_ref(env[env_name], ctx, env_name)
        check(
            not any(a == cli_flag or a.startswith(cli_flag + "=") for a in args),
            f"{ctx}: args 不得出现 {cli_flag}（同名 flag 会压过 {env_name}，且易泄漏密钥）",
        )

if "a" in fed_infos and "b" in fed_infos:
    peers_a = list_values(fed_infos["a"]["flags"], "--cluster-peer")
    peers_b = list_values(fed_infos["b"]["flags"], "--cluster-peer")
    check(
        peers_a == peers_b,
        f"multi-instance-federation.yaml: 两成员 --cluster-peer 列表必须完全一致"
        f"（a={peers_a!r}, b={peers_b!r}）",
    )
    check(
        one(fed_infos["a"]["flags"], "--alt-port") == one(fed_infos["b"]["flags"], "--alt-port"),
        "multi-instance-federation.yaml: 两成员 --alt-port 必须相同",
    )
    ra = parse_range(one(fed_infos["a"]["flags"], "--tcp-relay-ports"))
    rb = parse_range(one(fed_infos["b"]["flags"], "--tcp-relay-ports"))
    if ra is not None and rb is not None:
        check(not ranges_overlap(ra, rb), "multi-instance-federation.yaml: 两成员 --tcp-relay-ports 段必须互不重叠")

# ---- deployment.yaml 最小烟测 ---------------------------------------------
dep_info = member_parts("deployment.yaml", "rstun")
if dep_info:
    ctx = "deployment.yaml Deployment/rstun"
    flags = dep_info["flags"]
    check_health(flags, dep_info["pod"], dep_info["container"], ctx)
    check_ports(
        dep_info["container"],
        [
            ("stun-udp", 3478, "UDP"),
            ("stun-tcp", 3478, "TCP"),
            ("http-ops", 9100, "TCP"),
        ],
        ctx,
    )

# Service 的 externalTrafficPolicy 必须 Local（RFC 5780 源地址判据）
for path, doc, rp, idx in resources:
    if doc["kind"] != "Service":
        continue
    name = doc["metadata"]["name"]
    spec = doc.get("spec") or {}
    if spec.get("type") in ("LoadBalancer", "NodePort") or name == "rstun":
        check(
            spec.get("externalTrafficPolicy") == "Local",
            f"{rp} Service/{name}: externalTrafficPolicy 必须为 Local（Cluster 策略的 DNAT 会换掉源地址）",
        )

# ============================================================================
# 2. Docker Compose 示例
# ============================================================================
def compose_config(rel_path, extra_env=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith("RSTUN_")}
    if extra_env:
        env.update(extra_env)
    try:
        proc = subprocess.run(
            ["docker", "compose", "-f", str(ROOT / rel_path), "config", "--format", "json"],
            cwd=str(ROOT),
            env=env,
            capture_output=True,
            text=True,
            timeout=60,
        )
    except Exception as exc:  # noqa: BLE001 - 环境/执行失败都要可见
        check(False, f"{rel_path}: docker compose config 执行失败: {exc}")
        return None
    if proc.returncode != 0:
        check(False, f"{rel_path}: docker compose config 失败（exit {proc.returncode}）: {proc.stderr.strip()[:500]}")
        return None
    try:
        data = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        check(False, f"{rel_path}: docker compose config 输出不是合法 JSON: {exc}")
        return None
    services = data.get("services")
    if not isinstance(services, dict):
        check(False, f"{rel_path}: compose config 缺少 services mapping")
        return None
    return services


def compose_hc_text(service):
    return json.dumps(service.get("healthcheck") or {}, ensure_ascii=False)


# ---- plain compose.yaml ----------------------------------------------------
plain_services = compose_config("contrib/docker/compose.yaml")
if plain_services is not None:
    check(
        set(plain_services) == {"rstun"},
        f"contrib/docker/compose.yaml: 应只有单个服务 rstun（实际 {sorted(plain_services)}）",
    )
    svc = plain_services.get("rstun")
    if not isinstance(svc, dict):
        check(False, "contrib/docker/compose.yaml: 缺少 mapping 类型的 service rstun")
        svc = {}
    ctx = "compose.yaml service rstun"
    check(svc.get("network_mode") == "host", f"{ctx}: network_mode 必须为 host（RFC 5780 源地址判据）")
    cmd = svc.get("command") or []
    check(isinstance(cmd, list) and "server" in cmd, f"{ctx}: command 必须包含 server 子命令")
    flags = parse_args(cmd)
    check(
        list_values(flags, "--listen") == ["0.0.0.0:3478"],
        f"{ctx}: command 应包含 --listen=0.0.0.0:3478（实际 {list_values(flags, '--listen')!r}）",
    )
    check(one(flags, "--tcp") is True, f"{ctx}: command 应启用 --tcp")
    check("127.0.0.1/9100" in compose_hc_text(svc), f"{ctx}: healthcheck 应探测 127.0.0.1/9100")
    expected_image = f"ghcr.io/exvlan/rstun:{cargo_version}" if cargo_version else None
    check(
        expected_image is not None and svc.get("image") == expected_image,
        f"{ctx}: image 应为 {expected_image!r}（实际 {svc.get('image')!r}）；版本钉死点由 check-version-pins 同步",
    )

# ---- compose-federation.yaml ----------------------------------------------
FED_IMAGE_DEFAULT = "ghcr.io/exvlan/rstun:latest"
fed_compose = {
    "rstun-a": {
        "listen": "127.0.0.2:3478",
        "alt_peer": "b",
        "cluster_listen": "127.0.0.2:34970",
        "instance_id": "a",
        "tcp_relay": "51000-51099",
        "health_ip": "127.0.0.2",
    },
    "rstun-b": {
        "listen": "127.0.0.1:3478",
        "alt_peer": "a",
        "cluster_listen": "127.0.0.1:34970",
        "instance_id": "b",
        "tcp_relay": "51100-51199",
        "health_ip": "127.0.0.1",
    },
}
FED_COMPOSE_PEERS = ["a@127.0.0.2:34970", "b@127.0.0.1:34970"]
FED_COMPOSE_ENV = (
    "RSTUN_CLUSTER_SECRET",
    "RSTUN_AUTH_SECRET",
    "RSTUN_AUTH_USER",
    "RSTUN_AUTH_PASS",
)
FED_COMPOSE_FORBIDDEN_FLAGS = ("--cluster-secret", "--auth-secret", "--auth-user", "--auth-pass")


def check_fed_compose_services(services, label):
    check(
        set(services) == set(fed_compose),
        f"{label}: 应有两个服务 {sorted(fed_compose)}（实际 {sorted(services)}）",
    )
    peer_lists = {}
    for svc_name, expected in fed_compose.items():
        svc = services.get(svc_name)
        if not isinstance(svc, dict):
            continue
        ctx = f"{label} service {svc_name}"
        check(svc.get("network_mode") == "host", f"{ctx}: network_mode 必须为 host")
        cmd = svc.get("command") or []
        check(isinstance(cmd, list) and "server" in cmd, f"{ctx}: command 必须包含 server 子命令")
        flags = parse_args(cmd)
        check(
            list_values(flags, "--listen") == [expected["listen"]],
            f"{ctx}: --listen 应为 {expected['listen']}（实际 {list_values(flags, '--listen')!r}）",
        )
        check(one(flags, "--tcp") is True, f"{ctx}: command 应启用 --tcp")
        check(
            one(flags, "--alt-peer") == expected["alt_peer"],
            f"{ctx}: --alt-peer 应为 {expected['alt_peer']}（实际 {one(flags, '--alt-peer')!r}）",
        )
        check(
            one(flags, "--alt-port") == "3479",
            f"{ctx}: --alt-port 应为 3479（实际 {one(flags, '--alt-port')!r}）",
        )
        check("--alt-listen" not in flags, f"{ctx}: 联邦模式不得使用 --alt-listen")
        peers = list_values(flags, "--cluster-peer")
        peer_lists[svc_name] = peers
        check(
            sorted(peers) == sorted(FED_COMPOSE_PEERS),
            f"{ctx}: --cluster-peer 应为完整成员表 {FED_COMPOSE_PEERS}（实际 {peers!r}）",
        )
        self_addr = derive_peer(peers, expected["instance_id"], ctx)
        check(
            one(flags, "--cluster-listen") == expected["cluster_listen"],
            f"{ctx}: --cluster-listen 应为 {expected['cluster_listen']}（实际 "
            f"{one(flags, '--cluster-listen')!r}）",
        )
        check(
            one(flags, "--cluster-listen") == self_addr,
            f"{ctx}: --cluster-listen 必须等于 --cluster-peer 里本实例条目（实际 {self_addr!r}）",
        )
        check(
            one(flags, "--cluster-instance-id") == expected["instance_id"],
            f"{ctx}: --cluster-instance-id 应为 {expected['instance_id']}（实际 "
            f"{one(flags, '--cluster-instance-id')!r}）",
        )
        relay = parse_range(one(flags, "--relay-ports"))
        tcp_relay = parse_range(one(flags, "--tcp-relay-ports"))
        check(relay == (49152, 50999), f"{ctx}: --relay-ports 应为 49152-50999")
        check(
            tcp_relay == parse_range(expected["tcp_relay"]),
            f"{ctx}: --tcp-relay-ports 应为 {expected['tcp_relay']}（实际 "
            f"{one(flags, '--tcp-relay-ports')!r}）",
        )
        if relay is not None and tcp_relay is not None:
            check(not ranges_overlap(relay, tcp_relay), f"{ctx}: --tcp-relay-ports 不得与 --relay-ports 重叠")

        env = svc.get("environment") or {}
        if not isinstance(env, dict):
            env = {}
        for key in FED_COMPOSE_ENV:
            val = env.get(key)
            check(
                isinstance(val, str) and bool(val),
                f"{ctx}: environment 缺少非空 {key}",
            )
            if isinstance(val, str) and val:
                check(
                    not any(val in str(arg) for arg in cmd),
                    f"{ctx}: {key} 的值不得出现在 command 中（密钥/认证走环境变量，不进 command）",
                )
        for cli_flag in FED_COMPOSE_FORBIDDEN_FLAGS:
            check(
                not any(cli_flag in str(arg) for arg in cmd),
                f"{ctx}: command 不得出现 {cli_flag}（应由 RSTUN_* 环境变量注入）",
            )
        hc = compose_hc_text(svc)
        check(
            f"{expected['health_ip']}/9100" in hc,
            f"{ctx}: healthcheck 应探测 {expected['health_ip']}/9100",
        )
    if all(name in peer_lists for name in fed_compose):
        check(
            peer_lists["rstun-a"] == peer_lists["rstun-b"],
            f"{label}: 两服务 --cluster-peer 列表必须完全一致"
            f"（a={peer_lists['rstun-a']!r}, b={peer_lists['rstun-b']!r}）",
        )


fed_services = compose_config("contrib/docker/compose-federation.yaml")
if fed_services is not None:
    check_fed_compose_services(fed_services, "compose-federation.yaml")
    for svc_name in fed_compose:
        svc = fed_services.get(svc_name)
        if not isinstance(svc, dict):
            check(False, f"compose-federation.yaml: 缺少 mapping 类型的 service {svc_name}")
            svc = {}
        check(
            svc.get("image") == FED_IMAGE_DEFAULT,
            f"compose-federation.yaml service {svc_name}: 默认 image 应为 {FED_IMAGE_DEFAULT}"
            f"（实际 {svc.get('image')!r}）",
        )

# 环境变量覆盖插值（RSTUN_IMAGE / RSTUN_CLUSTER_SECRET / RSTUN_AUTH_SECRET）
OVERRIDE_IMAGE = "ghcr.io/exvlan/rstun:26.410.111"
override_services = compose_config(
    "contrib/docker/compose-federation.yaml",
    {
        "RSTUN_IMAGE": OVERRIDE_IMAGE,
        "RSTUN_CLUSTER_SECRET": "override-cluster-secret",
        "RSTUN_AUTH_SECRET": "override-auth-secret",
    },
)
if override_services is not None:
    for svc_name in fed_compose:
        svc = override_services.get(svc_name)
        if not isinstance(svc, dict):
            check(False, f"compose-federation.yaml (override): 缺少 mapping 类型的 service {svc_name}")
            svc = {}
        check(
            svc.get("image") == OVERRIDE_IMAGE,
            f"compose-federation.yaml (RSTUN_IMAGE override) service {svc_name}: image 应为 "
            f"{OVERRIDE_IMAGE}（实际 {svc.get('image')!r}）",
        )
        env = svc.get("environment") or {}
        if not isinstance(env, dict):
            env = {}
        check(
            env.get("RSTUN_CLUSTER_SECRET") == "override-cluster-secret",
            f"compose-federation.yaml (env override) service {svc_name}: RSTUN_CLUSTER_SECRET 插值未生效",
        )
        check(
            env.get("RSTUN_AUTH_SECRET") == "override-auth-secret",
            f"compose-federation.yaml (env override) service {svc_name}: RSTUN_AUTH_SECRET 插值未生效",
        )

if failures:
    print(f"\n✗ check-examples: {len(failures)} 项失败 / {checks} 条断言：", file=sys.stderr)
    for item in failures:
        print(f"  FAIL {item}", file=sys.stderr)
    sys.exit(1)

print(f"✓ check-examples: {checks} 条断言全部通过（contrib/k8s/*.yaml {len(yaml_files)} 个文件 + docker compose config）")
PY
