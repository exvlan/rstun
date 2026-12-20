#!/usr/bin/env bash
#
# script/ci/check-helm.sh —— `contrib/helm` 的模板期护栏回归
#
# chart 把大量错误从「Pod CrashLoop / TURN 偶尔 437」前移到了模板期 `fail`，
# 而这些 `fail` 只在有人手动 helm template 负例时才会被走到 —— 谁改模板都可能静默让护栏失效。
# 本脚本就是那些护栏的回归：正例必须渲染成功且满足不变量，负例必须以**非零退出 + 关键字**失败。
#
# 检查四层：
#   1. lint：`helm lint --strict`（默认 / 多成员 / 多成员+existingSecret / 单成员+existingSecret /
#      多成员联邦 / 单成员联邦）；
#   2. 正例断言（渲染结果，不是模板文本）：默认渲染不含任何 `cluster-`（也不含
#      `--alt-peer`/`--alt-port`/`stun-alt-udp`）；多成员渲染 2 Deployment + 2 Service、每成员
#      `--cluster-listen` = 自己的 clusterAddr、两成员 `--cluster-peer` 逐行相同、明文 secret
#      只在 env 不在 args；existingSecret 渲染成 `valueFrom.secretKeyRef`；RFC 5780 联邦正例
#      （多成员 3 环 / 单成员 / 部分参与）渲染 `--alt-peer`/`--alt-port`、无 `--alt-listen`、
#      Pod 与 Service 暴露 `stun-alt-udp`，secret 不进 args；前导零端口输入按十进制规范化，
#      `service.enabled=false` 仍暴露 Pod 端口且允许 `altPort==service.port`；
#   3. 负例表：`replicaCount>1`、成员端口不一致、tcpRelayPorts 重叠、通配 listen、
#      secret/existingSecret 同给、缺 instanceId，以及 RFC 5780 联邦的通用/单成员/多成员负例矩阵
#      （含联邦关闭 stray `altPeer` 与 `altPeer` 数字/布尔/字符串 `"0"`/列表/映射严格类型校验）
#      —— 每条都必须「非零退出 + stderr 含关键字」；
#   4. IPv6 字面量：`::` 至多一次、每组 1-4 位十六进制、分组数随 `::` 变化（四正六负）。
#
# 用法：
#   bash script/ci/check-helm.sh                 # 依次找 $HELM → PATH 里的 helm（都没有则 SKIP）
#   HELM=/path/to/helm bash script/ci/check-helm.sh
#
# 找不到 helm 时**跳过并 exit 0**（本地默认不装 helm；CI 的 helm job 里一定存在，
# 那里 skip 就等于没跑，所以 CI 侧不要依赖 skip 分支；显式给错 `HELM` 则 exit 2）。
# 反证（必须能红）：把 _podspec.tpl 的 `--cluster-listen` 写死、或删掉 _helpers.tpl 的
# requireIpv6 调用 → 对应断言/负例立刻失败（实测：前者 1 条红、后者 4 条红）。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

CHART="contrib/helm"
TEST="$CHART/test"

case "${1:-}" in
  -h | --help)
    sed -n '2,32p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  "") ;;
  *)
    echo "check-helm: 未知参数 $1" >&2
    exit 2
    ;;
esac

# ---- 找 helm ---------------------------------------------------------------
# 优先显式 `$HELM`（显式给错就直接报错，不静默跳过）；否则查 PATH 里的 `helm`；
# 都没有 → SKIP，避免「本地没装 helm」被当成 chart 坏了。
find_helm() {
  if [ -n "${HELM:-}" ]; then
    if command -v "$HELM" >/dev/null 2>&1; then
      command -v "$HELM"
      return 0
    fi
    echo "check-helm: HELM=$HELM 既不是可执行文件也不在 PATH 里" >&2
    return 2
  fi
  local candidate
  # 只查 PATH：脚本要能在任何机器/CI 上复跑，不内置本机路径。
  # 本地 helm 不在 PATH 时用 `HELM=/path/to/helm bash script/ci/check-helm.sh`。
  for candidate in helm; do
    # `command -v` 对裸名查 PATH、对绝对路径查可执行位 —— 两种情况都覆盖，
    # 且不会把当前目录下同名的普通文件误当成 helm。
    if command -v "$candidate" >/dev/null 2>&1; then
      command -v "$candidate"
      return 0
    fi
  done
  return 1
}

HELM_BIN=""
find_helm_rc=0
HELM_BIN="$(find_helm)" || find_helm_rc=$?
case "$find_helm_rc" in
  0) ;;
  1)
    echo "check-helm: SKIP —— 没找到 helm（bash script/ci/check-helm.sh 需要 helm 3 或 4，"
    echo "            或用 HELM=/path/to/helm 指定）。CI 的 helm job 里 helm 由 azure/setup-helm 提供。"
    exit 0
    ;;
  *)
    exit 2
    ;;
esac
HELM_VERSION="$("$HELM_BIN" version --short 2>/dev/null || "$HELM_BIN" version 2>/dev/null | head -n1)"
echo "check-helm: helm=$HELM_BIN ($HELM_VERSION)、chart=$CHART"

WORK="$(mktemp -d)"
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT

# ---- 断言骨架 ---------------------------------------------------------------
# 不 fail-fast：一次跑完把所有偏差都打出来（改模板时不用「修一处跑一次」）。
N=0
FAILS=()

ok() {
  N=$((N + 1))
  printf '  ok   %s\n' "$1"
}

bad() {
  N=$((N + 1))
  FAILS+=("$1")
  printf '  FAIL %s\n' "$1" >&2
}

assert_contains() { # <file> <fixed string> <desc>
  if grep -qF -- "$2" "$1"; then ok "$3"; else bad "$3（期望包含：$2，文件：$1）"; fi
}

assert_not_contains() { # <file> <fixed string> <desc>
  if grep -qF -- "$2" "$1"; then bad "$3（不应包含：$2，但出现了）"; else ok "$3"; fi
}

assert_eq() { # <actual> <expected> <desc>
  if [ "$1" = "$2" ]; then ok "$3"; else bad "$3（实际 $1，期望 $2）"; fi
}

split_docs() { # <rendered yaml> <outdir>：把多文档 yaml 拆成 doc-N.yaml
  mkdir -p "$2"
  awk -v dir="$2" 'BEGIN { n = 0 } /^---$/ { n++; next } { print > (dir "/doc-" n ".yaml") }' "$1"
}

doc_of() { # <docs dir> <kind> <member id> → 打印该成员的那种资源的文档路径
  local f
  for f in "$1"/doc-*.yaml; do
    [ -e "$f" ] || continue
    # 成员 label 在 metadata / selector / template 里各出现一次，都带缩进 → 允许前导空格。
    if grep -qx "kind: $2" "$f" && grep -qE "^ *rstun\.io/member: $3$" "$f"; then
      printf '%s\n' "$f"
      return 0
    fi
  done
  return 1
}

args_of() { # <pod 文档>：只打印 `args:` 到下一个同级 key 之间的行（不含 args: 本身）
  awk '
    function lead(s) { match(s, /^ */); return RLENGTH }
    !inargs && $0 ~ /^ *args:$/ { inargs = 1; base = lead($0); next }
    inargs {
      if ($0 ~ /^ *$/) next
      if (lead($0) <= base) { inargs = 0; next }
      print
    }
  ' "$1"
}

count_kind() { # <rendered yaml> <kind>
  grep -cx "kind: $2" "$1" || true
}

render() { # <outfile> [helm template 参数...]
  # 渲染失败时不能静默：`set -e` 会当场中止，而 trap 随后删掉临时目录，CI 就只剩一行
  # 无法定位的红 step。这里自己接住、打印首行 helm 错误、把输出清空让后续断言继续跑。
  local out="$1"
  shift
  if ! "$HELM_BIN" template ci-check "$CHART" "$@" >"$out" 2>"$out.err"; then
    bad "渲染失败（$*）：$(head -n1 "$out.err")"
    : >"$out"
  fi
}

# ---- 1. lint ---------------------------------------------------------------
# `-f` / `--set` 放 chart 路径**之前**：helm 4 的 lint 把位置参数之后的 flag 当文件路径。
echo "[1/4] helm lint --strict（6 组 values）"
lint_case() { # <desc> [参数...]
  local desc="$1"
  shift
  local out rc=0
  out="$("$HELM_BIN" lint --strict "$@" "$CHART" 2>&1)" || rc=$?
  if [ "$rc" -eq 0 ]; then
    ok "lint: $desc"
  else
    bad "lint: $desc 失败 —— $(printf '%s' "$out" | grep -m1 '^Error' || printf '%s' "$out" | head -n1)"
  fi
}
lint_case "默认 values"
lint_case "多成员（members.yaml）" -f "$TEST/members.yaml"
lint_case "多成员 + existingSecret" -f "$TEST/members-existing-secret.yaml"
lint_case "单成员 + existingSecret" -f "$TEST/single-existing-secret.yaml"
lint_case "多成员 + RFC 5780 联邦（members-federation.yaml）" -f "$TEST/members-federation.yaml"
lint_case "单成员 + RFC 5780 联邦（single-federation.yaml）" -f "$TEST/single-federation.yaml"

# ---- 2. 正例断言 -----------------------------------------------------------
echo "[2/4] 正例渲染断言"

# 2a. 默认渲染：单实例路径必须**零 cluster 泄漏**（R5：默认渲染与改动前一致）。
render "$WORK/default.yaml"
assert_eq "$(count_kind "$WORK/default.yaml" Deployment)" 1 "默认渲染：1 个 Deployment"
assert_eq "$(count_kind "$WORK/default.yaml" Service)" 1 "默认渲染：1 个 Service"
assert_not_contains "$WORK/default.yaml" "cluster-" "默认渲染：不出现任何 cluster- 参数/字段"
assert_not_contains "$WORK/default.yaml" "--alt-peer" "默认渲染：不出现 --alt-peer"
assert_not_contains "$WORK/default.yaml" "--alt-port" "默认渲染：不出现 --alt-port"
assert_not_contains "$WORK/default.yaml" "stun-alt-udp" "默认渲染：不出现 stun-alt-udp"

# 2b. 多成员模式（cluster.deployments）：一个 release → N 个 Deployment + N 个 Service。
render "$WORK/members.yaml" -f "$TEST/members.yaml"
assert_eq "$(count_kind "$WORK/members.yaml" Deployment)" 2 "多成员渲染：2 个 Deployment"
assert_eq "$(count_kind "$WORK/members.yaml" Service)" 2 "多成员渲染：2 个 Service"

split_docs "$WORK/members.yaml" "$WORK/members-docs"

member_a_args="$WORK/a.args"
member_b_args="$WORK/b.args"
if doc_a="$(doc_of "$WORK/members-docs" Deployment a)" && doc_b="$(doc_of "$WORK/members-docs" Deployment b)"; then
  args_of "$doc_a" >"$member_a_args"
  args_of "$doc_b" >"$member_b_args"

  assert_contains "$member_a_args" "- --cluster-listen=10.0.0.11:34970" \
    "成员 a：--cluster-listen 由自己的 clusterAddr 推导"
  assert_contains "$member_b_args" "- --cluster-listen=10.0.0.12:34970" \
    "成员 b：--cluster-listen 由自己的 clusterAddr 推导"
  assert_contains "$member_a_args" "- --cluster-instance-id=a" "成员 a：--cluster-instance-id=a"
  assert_contains "$member_b_args" "- --cluster-instance-id=b" "成员 b：--cluster-instance-id=b"
  assert_contains "$member_a_args" "- --listen=10.0.0.11:3478" "成员 a：--listen 用本成员 IP"
  assert_contains "$member_b_args" "- --listen=10.0.0.12:3478" "成员 b：--listen 用本成员 IP"
  assert_contains "$member_a_args" "- --relay-ports=49152-50999" "成员 a：--relay-ports"
  assert_contains "$member_a_args" "- --tcp-relay-ports=51000-51099" "成员 a：--tcp-relay-ports"
  assert_contains "$member_b_args" "- --tcp-relay-ports=51100-51199" "成员 b：--tcp-relay-ports"

  # 成员表由**同一份列表**推导：两成员的 --cluster-peer 必须逐行相同（HELLO 会比摘要）。
  grep -F -- '- --cluster-peer=' "$member_a_args" >"$WORK/peers-a.txt" || true
  grep -F -- '- --cluster-peer=' "$member_b_args" >"$WORK/peers-b.txt" || true
  if diff -u "$WORK/peers-a.txt" "$WORK/peers-b.txt" >"$WORK/peers.diff"; then
    ok "两成员的 --cluster-peer 列表逐行相同（$(wc -l <"$WORK/peers-a.txt" | tr -d ' ') 条）"
  else
    bad "两成员的 --cluster-peer 列表不一致：$(head -n5 "$WORK/peers.diff")"
  fi
  assert_eq "$(wc -l <"$WORK/peers-a.txt" | tr -d ' ')" 2 "每个成员都有 2 条 --cluster-peer"
  # id 与地址的**位置**也要锁住：`id@addr` 写成 `addr@id` 时上面「两成员相同」仍然成立。
  assert_contains "$member_a_args" '- --cluster-peer=a@10.0.0.11:34970' "成员 a：peer 里自己的条目是 id@clusterAddr"
  assert_contains "$member_b_args" '- --cluster-peer=b@10.0.0.12:34970' "成员 b：peer 里自己的条目是 id@clusterAddr"

  # 节点固定：hostNetwork 下每成员独占一个节点。
  assert_contains "$doc_a" "kubernetes.io/hostname: node-a" "成员 a：nodeSelector 指向 node-a"
  assert_contains "$doc_b" "kubernetes.io/hostname: node-b" "成员 b：nodeSelector 指向 node-b"

  # 明文 secret 只能出现在 env，不能出现在 args（args 会进 `kubectl describe` 与进程列表）。
  assert_not_contains "$member_a_args" "REPLACE_ME_SECRET" "成员 a：明文 secret 不在 args 里"
  assert_not_contains "$member_b_args" "REPLACE_ME_SECRET" "成员 b：明文 secret 不在 args 里"
  assert_contains "$doc_a" 'value: "REPLACE_ME_SECRET"' "成员 a：明文 secret 走 env RSTUN_CLUSTER_SECRET"
else
  bad "多成员渲染里找不到成员 a/b 的 Deployment（拆分或 labels 变了）"
fi
assert_not_contains "$WORK/members.yaml" "--alt-peer" "多成员非联邦：不出现 --alt-peer"
assert_not_contains "$WORK/members.yaml" "stun-alt-udp" "多成员非联邦：不出现 stun-alt-udp"

# 2c. `service.enabled=false`：只出 Deployment，不出 Service（Service 是可选的暴露方式）。
render "$WORK/members-nosvc.yaml" -f "$TEST/members.yaml" --set service.enabled=false
assert_eq "$(count_kind "$WORK/members-nosvc.yaml" Deployment)" 2 \
  "多成员 + service.enabled=false：仍有 2 个 Deployment"
assert_eq "$(count_kind "$WORK/members-nosvc.yaml" Service)" 0 \
  "多成员 + service.enabled=false：0 个 Service"

# 2d. existingSecret：渲染成 valueFrom.secretKeyRef，明文为零。
render "$WORK/members-existing.yaml" -f "$TEST/members-existing-secret.yaml"
assert_contains "$WORK/members-existing.yaml" "valueFrom:" "existingSecret 渲染出 valueFrom"
assert_contains "$WORK/members-existing.yaml" "secretKeyRef:" "existingSecret 渲染出 secretKeyRef"
assert_contains "$WORK/members-existing.yaml" 'key: "RSTUN_CLUSTER_SECRET"' "existingSecret 的 key 默认是 RSTUN_CLUSTER_SECRET"
assert_contains "$WORK/members-existing.yaml" 'name: "rstun-cluster"' "existingSecret 引用 values 里的 Secret 名"
assert_not_contains "$WORK/members-existing.yaml" "REPLACE_ME_SECRET" "existingSecret 渲染里没有任何明文 secret"

# 2e. 单成员模式（cluster.enabled）：--cluster-listen 由 members 里自己那条推导。
render "$WORK/single.yaml" -f "$TEST/single-existing-secret.yaml"
assert_eq "$(count_kind "$WORK/single.yaml" Deployment)" 1 "单成员渲染：1 个 Deployment"
assert_contains "$WORK/single.yaml" "- --cluster-listen=10.0.0.11:34970" \
  "单成员：--cluster-listen 由 cluster.members 推导"
assert_contains "$WORK/single.yaml" "secretKeyRef:" "单成员：existingSecret 渲染出 secretKeyRef"
assert_not_contains "$WORK/single.yaml" "REPLACE_ME_SECRET" "单成员：没有任何明文 secret"

# 2f. RFC 5780 联邦（cluster.deployments）：3 成员环 a→b→c→a，共同 altPort=3479。
render "$WORK/members-fed.yaml" -f "$TEST/members-federation.yaml"
assert_eq "$(count_kind "$WORK/members-fed.yaml" Deployment)" 3 "联邦多成员渲染：3 个 Deployment"
assert_eq "$(count_kind "$WORK/members-fed.yaml" Service)" 3 "联邦多成员渲染：3 个 Service"
split_docs "$WORK/members-fed.yaml" "$WORK/members-fed-docs"
fed_ok=1
for spec in "a:b" "b:c" "c:a"; do
  id="${spec%%:*}"
  peer="${spec##*:}"
  if ! doc="$(doc_of "$WORK/members-fed-docs" Deployment "$id")" ||
    ! svc="$(doc_of "$WORK/members-fed-docs" Service "$id")"; then
    bad "联邦多成员渲染里找不到成员 $id 的 Deployment/Service"
    fed_ok=0
    continue
  fi
  args_of "$doc" >"$WORK/fed-$id.args"
  assert_contains "$WORK/fed-$id.args" "- --alt-peer=$peer" "联邦成员 $id：--alt-peer=$peer"
  assert_contains "$WORK/fed-$id.args" "- --alt-port=3479" "联邦成员 $id：--alt-port=3479"
  assert_not_contains "$WORK/fed-$id.args" "--alt-listen" "联邦成员 $id：不出现 --alt-listen"
  assert_contains "$doc" "name: stun-alt-udp" "联邦成员 $id：Pod 暴露 stun-alt-udp"
  assert_contains "$doc" "containerPort: 3479" "联邦成员 $id：Pod alt containerPort=3479"
  assert_contains "$svc" "name: stun-alt-udp" "联邦成员 $id：Service 暴露 stun-alt-udp"
  assert_contains "$svc" "port: 3479" "联邦成员 $id：Service alt port=3479"
  assert_contains "$svc" "targetPort: 3479" "联邦成员 $id：Service alt targetPort=3479"
  assert_contains "$doc" "secretKeyRef:" "联邦成员 $id：existingSecret 走 secretKeyRef"
  assert_not_contains "$WORK/fed-$id.args" "RSTUN_CLUSTER_SECRET" "联邦成员 $id：secret 不进 args"
  assert_not_contains "$WORK/fed-$id.args" "REPLACE_ME_SECRET" "联邦成员 $id：无明文 secret 进 args"
  grep -F -- '- --cluster-peer=' "$WORK/fed-$id.args" >"$WORK/fed-peers-$id.txt" || true
done
if [ "$fed_ok" -eq 1 ]; then
  if diff -u "$WORK/fed-peers-a.txt" "$WORK/fed-peers-b.txt" >"$WORK/fed-peers-ab.diff" &&
    diff -u "$WORK/fed-peers-a.txt" "$WORK/fed-peers-c.txt" >"$WORK/fed-peers-ac.diff"; then
    ok "联邦多成员：三成员的 --cluster-peer 列表逐行相同（$(wc -l <"$WORK/fed-peers-a.txt" | tr -d ' ') 条）"
  else
    bad "联邦多成员：三成员的 --cluster-peer 列表不一致"
  fi
  assert_eq "$(wc -l <"$WORK/fed-peers-a.txt" | tr -d ' ')" 3 "联邦多成员：每个成员都有 3 条 --cluster-peer"
fi
assert_not_contains "$WORK/members-fed.yaml" "REPLACE_ME_SECRET" "联邦多成员：existingSecret 无明文 secret"
assert_contains "$WORK/members-fed.yaml" "valueFrom:" "联邦多成员：existingSecret 渲染出 valueFrom"

# 2g. RFC 5780 联邦（cluster.enabled 单成员）：一个 release 一个成员 a→b。
render "$WORK/single-fed.yaml" -f "$TEST/single-federation.yaml"
assert_eq "$(count_kind "$WORK/single-fed.yaml" Deployment)" 1 "联邦单成员渲染：1 个 Deployment"
assert_eq "$(count_kind "$WORK/single-fed.yaml" Service)" 1 "联邦单成员渲染：1 个 Service"
args_of "$WORK/single-fed.yaml" >"$WORK/single-fed.args"
assert_contains "$WORK/single-fed.args" "- --alt-peer=b" "联邦单成员：--alt-peer=b"
assert_contains "$WORK/single-fed.args" "- --alt-port=3479" "联邦单成员：--alt-port=3479"
assert_not_contains "$WORK/single-fed.args" "--alt-listen" "联邦单成员：不出现 --alt-listen"
assert_contains "$WORK/single-fed.args" "- --cluster-listen=10.0.0.11:34970" \
  "联邦单成员：--cluster-listen 仍由 cluster.members 推导"
assert_not_contains "$WORK/single-fed.args" "RSTUN_CLUSTER_SECRET" "联邦单成员：secret 不进 args"
assert_contains "$WORK/single-fed.yaml" "name: stun-alt-udp" "联邦单成员：暴露 stun-alt-udp"
assert_contains "$WORK/single-fed.yaml" "containerPort: 3479" "联邦单成员：containerPort=3479"
assert_contains "$WORK/single-fed.yaml" "port: 3479" "联邦单成员：Service port=3479"
assert_contains "$WORK/single-fed.yaml" "targetPort: 3479" "联邦单成员：Service targetPort=3479"
assert_contains "$WORK/single-fed.yaml" "secretKeyRef:" "联邦单成员：existingSecret 渲染出 secretKeyRef"
assert_not_contains "$WORK/single-fed.yaml" "REPLACE_ME_SECRET" "联邦单成员：无明文 secret"

# 2h. 部分参与：c 非参与者（altPeer 为空），a↔b 成环，c 不渲染 alt 参数/端口。
render "$WORK/fed-partial.yaml" -f "$TEST/members-federation.yaml" \
  --set cluster.deployments[1].altPeer=a --set cluster.deployments[2].altPeer=
assert_eq "$(count_kind "$WORK/fed-partial.yaml" Deployment)" 3 "部分参与：3 个 Deployment"
assert_eq "$(count_kind "$WORK/fed-partial.yaml" Service)" 3 "部分参与：3 个 Service"
split_docs "$WORK/fed-partial.yaml" "$WORK/fed-partial-docs"
if doc_c="$(doc_of "$WORK/fed-partial-docs" Deployment c)" &&
  svc_c="$(doc_of "$WORK/fed-partial-docs" Service c)"; then
  args_of "$doc_c" >"$WORK/fed-partial-c.args"
  assert_not_contains "$WORK/fed-partial-c.args" "--alt-peer" "部分参与：非参与者 c 无 --alt-peer"
  assert_not_contains "$WORK/fed-partial-c.args" "--alt-port" "部分参与：非参与者 c 无 --alt-port"
  assert_not_contains "$doc_c" "stun-alt-udp" "部分参与：非参与者 c 的 Pod 无 stun-alt-udp"
  assert_not_contains "$svc_c" "stun-alt-udp" "部分参与：非参与者 c 的 Service 无 stun-alt-udp"
else
  bad "部分参与渲染里找不到成员 c 的 Deployment/Service"
fi

# 2i. 前导零输入：端口按十进制解析（Service targetPort 与 Pod containerPort 不得变成 0）。
render "$WORK/fed-lz-alt.yaml" -f "$TEST/single-federation.yaml" \
  --set-string rfc5780.altPort=03479
args_of "$WORK/fed-lz-alt.yaml" >"$WORK/fed-lz-alt.args"
assert_contains "$WORK/fed-lz-alt.args" "- --alt-port=3479" "联邦前导零 altPort：--alt-port=3479"
assert_contains "$WORK/fed-lz-alt.yaml" "containerPort: 3479" "联邦前导零 altPort：Pod containerPort=3479"
assert_contains "$WORK/fed-lz-alt.yaml" "port: 3479" "联邦前导零 altPort：Service port=3479"
assert_contains "$WORK/fed-lz-alt.yaml" "targetPort: 3479" "联邦前导零 altPort：Service targetPort=3479"
assert_not_contains "$WORK/fed-lz-alt.yaml" "03479" "联邦前导零 altPort：渲染结果已规范化"

render "$WORK/alt-listen-lz.yaml" \
  --set 'listen.addresses[0]=203.0.113.10:3478' \
  --set rfc5780.enabled=true \
  --set rfc5780.altListen=198.51.100.20:3478 \
  --set-string rfc5780.altPort=03479
assert_contains "$WORK/alt-listen-lz.yaml" "containerPort: 3479" "单实例 alt-listen 前导零 altPort：containerPort=3479"
assert_contains "$WORK/alt-listen-lz.yaml" "port: 3479" "单实例 alt-listen 前导零 altPort：Service port=3479"
assert_contains "$WORK/alt-listen-lz.yaml" "targetPort: 3479" "单实例 alt-listen 前导零 altPort：Service targetPort=3479"
assert_not_contains "$WORK/alt-listen-lz.yaml" "targetPort: 0" "单实例 alt-listen 前导零 altPort：targetPort 不是 0"

render "$WORK/fed-lz-listen.yaml" -f "$TEST/single-federation.yaml" \
  --set-string 'listen.addresses[0]=10.0.0.11:03478'
args_of "$WORK/fed-lz-listen.yaml" >"$WORK/fed-lz-listen.args"
assert_contains "$WORK/fed-lz-listen.args" "- --listen=10.0.0.11:03478" "联邦前导零 listen：args 保留原值"
assert_contains "$WORK/fed-lz-listen.yaml" "containerPort: 3478" "联邦前导零 listen：Pod containerPort=3478"
assert_contains "$WORK/fed-lz-listen.yaml" "targetPort: 3478" "联邦前导零 listen：Service targetPort=3478"
assert_not_contains "$WORK/fed-lz-listen.yaml" "targetPort: 0" "联邦前导零 listen：targetPort 不是 0"

# 2j. 联邦模式 service.enabled=false：不出 Service，Pod 仍暴露 stun-alt-udp。
render "$WORK/fed-nosvc.yaml" -f "$TEST/single-federation.yaml" --set service.enabled=false
assert_eq "$(count_kind "$WORK/fed-nosvc.yaml" Deployment)" 1 "联邦 + service.enabled=false：1 个 Deployment"
assert_eq "$(count_kind "$WORK/fed-nosvc.yaml" Service)" 0 "联邦 + service.enabled=false：0 个 Service"
assert_contains "$WORK/fed-nosvc.yaml" "name: stun-alt-udp" "联邦 + service.enabled=false：Pod 仍有 stun-alt-udp"
assert_contains "$WORK/fed-nosvc.yaml" "containerPort: 3479" "联邦 + service.enabled=false：Pod containerPort=3479"
assert_not_contains "$WORK/fed-nosvc.yaml" "kind: Service" "联邦 + service.enabled=false：不渲染 Service"

# 2k. service.enabled=false 时允许 altPort == service.port（无 Service 端口冲突）。
render "$WORK/fed-nosvc-sameport.yaml" -f "$TEST/single-federation.yaml" \
  --set service.enabled=false --set service.port=3479 --set rfc5780.altPort=3479
assert_eq "$(count_kind "$WORK/fed-nosvc-sameport.yaml" Deployment)" 1 \
  "联邦 service 关闭 + altPort==service.port：1 个 Deployment"
assert_eq "$(count_kind "$WORK/fed-nosvc-sameport.yaml" Service)" 0 \
  "联邦 service 关闭 + altPort==service.port：0 个 Service"
args_of "$WORK/fed-nosvc-sameport.yaml" >"$WORK/fed-nosvc-sameport.args"
assert_contains "$WORK/fed-nosvc-sameport.args" "- --alt-port=3479" \
  "联邦 service 关闭 + altPort==service.port：--alt-port=3479"
assert_contains "$WORK/fed-nosvc-sameport.yaml" "containerPort: 3479" \
  "联邦 service 关闭 + altPort==service.port：Pod containerPort=3479"

# ---- 3. 负例 ---------------------------------------------------------------
echo "[3/4] 负例（每条都必须失败且错误信息含关键字）"
expect_fail() { # <desc> <keyword> [helm template 参数...]
  local desc="$1" keyword="$2"
  shift 2
  local out rc=0
  out="$("$HELM_BIN" template ci-check "$CHART" "$@" 2>&1)" || rc=$?
  if [ "$rc" -eq 0 ]; then
    bad "负例「$desc」居然渲染成功（护栏失效）"
    return
  fi
  if ! grep -qF -- "$keyword" <<<"$out"; then
    bad "负例「$desc」失败但错误信息不含「$keyword」：${out%%$'\n'*}"
    return
  fi
  # 截断用 `${var:0:N}`（按字符）；`cut -c` / `head -c` 按字节，会把中文截成乱码。
  ok "负例「$desc」→ 失败且含「$keyword」（${out%%$'\n'*}）"
}

expect_fail "replicaCount=2" "replicaCount > 1" \
  --set replicaCount=2
expect_fail "多成员 listen 端口不一致" "listen 端口" \
  -f "$TEST/members.yaml" --set 'cluster.deployments[1].listen=10.0.0.12:3479'
expect_fail "tcpRelayPorts 与其它成员的区间重叠" "重叠" \
  -f "$TEST/members.yaml" --set 'cluster.deployments[1].tcpRelayPorts=51050-51150'
expect_fail "通配 listen（0.0.0.0）" "通配" \
  -f "$TEST/members.yaml" --set 'cluster.deployments[0].listen=0.0.0.0:3478'
expect_fail "secret 与 existingSecret 同时给" "互斥" \
  -f "$TEST/members-existing-secret.yaml" --set cluster.secret=REPLACE_ME_SECRET
expect_fail "单成员缺 instanceId" "instanceId" \
  --set cluster.enabled=true \
  --set 'cluster.members={a@10.0.0.11:34970,b@10.0.0.12:34970}' \
  --set cluster.secret=REPLACE_ME_SECRET

# 联邦关闭时的 stray altPeer（顶层 / deployments）与 altPeer 严格类型
expect_fail "联邦关闭但顶层 altPeer 非空" "rfc5780.federation.enabled=true" \
  --set rfc5780.federation.altPeer=b
expect_fail "联邦关闭顶层 altPeer 为数字 0" "altPeer 必须是字符串" \
  --set rfc5780.federation.altPeer=0
expect_fail "联邦关闭顶层 altPeer 为布尔 false" "altPeer 必须是字符串" \
  --set rfc5780.federation.altPeer=false
expect_fail "联邦关闭顶层 altPeer 字符串 \"0\" 仍按非空拒绝" "rfc5780.federation.enabled=true" \
  --set-string rfc5780.federation.altPeer=0
expect_fail "联邦关闭顶层 altPeer 为列表" "必须是字符串成员 id" \
  --set-json 'rfc5780.federation.altPeer=["a"]'
expect_fail "联邦关闭顶层 altPeer 为映射" "必须是字符串成员 id" \
  --set-json 'rfc5780.federation.altPeer={"k":"v"}'
expect_fail "非联邦 deployments altPeer 为数字 0" "altPeer 必须是字符串" \
  -f "$TEST/members.yaml" --set cluster.deployments[0].altPeer=0
expect_fail "非联邦 deployments altPeer 为布尔 false" "altPeer 必须是字符串" \
  -f "$TEST/members.yaml" --set cluster.deployments[0].altPeer=false
expect_fail "非联邦 deployments altPeer 字符串 \"0\" 仍按非空拒绝" "rfc5780.federation.enabled=false" \
  -f "$TEST/members.yaml" --set-string cluster.deployments[0].altPeer=0
expect_fail "非联邦 deployments altPeer 为列表" "必须是字符串成员 id" \
  -f "$TEST/members.yaml" --set-json 'cluster.deployments[0].altPeer=["a"]'
expect_fail "非联邦 deployments altPeer 为映射" "必须是字符串成员 id" \
  -f "$TEST/members.yaml" --set-json 'cluster.deployments[0].altPeer={"k":"v"}'
expect_fail "联邦参与者 altPeer 为数字 0" "altPeer 必须是字符串" \
  -f "$TEST/members-federation.yaml" --set cluster.deployments[2].altPeer=0
expect_fail "联邦参与者 altPeer 为布尔 false" "altPeer 必须是字符串" \
  -f "$TEST/members-federation.yaml" --set cluster.deployments[2].altPeer=false

# RFC 5780 联邦：通用 / 单成员（cluster.enabled）
expect_fail "联邦开启但 rfc5780.enabled=false" "需要 rfc5780.enabled=true" \
  -f "$TEST/single-federation.yaml" --set rfc5780.enabled=false
expect_fail "联邦开启但非集群模式" "需要集群模式" \
  --set rfc5780.enabled=true --set rfc5780.federation.enabled=true --set rfc5780.altPort=3479
expect_fail "联邦开启 + altListen 非空" "互斥" \
  -f "$TEST/single-federation.yaml" --set rfc5780.altListen=198.51.100.20:3478
expect_fail "联邦缺 altPort" "altPort 必填" \
  -f "$TEST/single-federation.yaml" --set rfc5780.altPort=null
expect_fail "联邦 altPort=0" "1-65535" \
  -f "$TEST/single-federation.yaml" --set rfc5780.altPort=0
expect_fail "联邦 altPort>65535" "1-65535" \
  -f "$TEST/single-federation.yaml" --set rfc5780.altPort=70000
expect_fail "联邦 altPort 非数字" "十进制端口" \
  -f "$TEST/single-federation.yaml" --set rfc5780.altPort=abc
expect_fail "单成员联邦缺 altPeer" "altPeer 必填" \
  -f "$TEST/single-federation.yaml" --set rfc5780.federation.altPeer=
expect_fail "单成员联邦 altPeer 自指" "不能指向自己" \
  -f "$TEST/single-federation.yaml" --set rfc5780.federation.altPeer=a
expect_fail "单成员联邦 altPeer 不在 cluster.members" "不在 cluster.members" \
  -f "$TEST/single-federation.yaml" --set rfc5780.federation.altPeer=z
expect_fail "单成员联邦 listen.addresses 多项" "恰好 1 个" \
  -f "$TEST/single-federation.yaml" --set 'listen.addresses={10.0.0.11:3478,10.0.0.12:3478}'
expect_fail "单成员联邦 listen 通配" "通配" \
  -f "$TEST/single-federation.yaml" --set 'listen.addresses[0]=0.0.0.0:3478'
expect_fail "单成员联邦 listen IPv6" "IPv4" \
  -f "$TEST/single-federation.yaml" --set 'listen.addresses[0]=[2001:db8::1]:3478'
expect_fail "单成员联邦自成员 IP 与 listen 不一致" "不一致" \
  -f "$TEST/single-federation.yaml" \
  --set 'cluster.members={a@10.0.0.21:34970,b@10.0.0.12:34970}'
expect_fail "单成员联邦 altPort 冲突 listen 端口" "listen 端口" \
  -f "$TEST/single-federation.yaml" --set rfc5780.altPort=3478
expect_fail "单成员联邦 altPort 冲突 clusterAddr 端口" "clusterAddr" \
  -f "$TEST/single-federation.yaml" --set rfc5780.altPort=34970
expect_fail "单成员联邦 altPort 冲突 service.port" "service.port" \
  -f "$TEST/single-federation.yaml" --set service.port=3479 --set rfc5780.altPort=3479

# RFC 5780 联邦：多成员（cluster.deployments）
expect_fail "非联邦 deployments 写 altPeer" "rfc5780.federation.enabled=false" \
  -f "$TEST/members.yaml" --set cluster.deployments[0].altPeer=b
expect_fail "多成员联邦顶层 federation.altPeer 非空" "必须留空" \
  -f "$TEST/members-federation.yaml" --set rfc5780.federation.altPeer=b
expect_fail "多成员联邦仅 1 个参与者" "至少 2 个" \
  -f "$TEST/members-federation.yaml" \
  --set cluster.deployments[1].altPeer= --set cluster.deployments[2].altPeer=
expect_fail "多成员联邦 altPeer 自指" "不能指向自己" \
  -f "$TEST/members-federation.yaml" --set cluster.deployments[0].altPeer=a
expect_fail "多成员联邦 altPeer 目标不存在" "不在 cluster.deployments" \
  -f "$TEST/members-federation.yaml" --set cluster.deployments[0].altPeer=z
expect_fail "多成员联邦 altPeer 指向非参与者" "不是联邦参与者" \
  -f "$TEST/members-federation.yaml" \
  --set cluster.deployments[2].altPeer= --set cluster.deployments[0].altPeer=c
expect_fail "多成员联邦重复目标（入度 2）" "重复指向同一目标" \
  -f "$TEST/members-federation.yaml" --set cluster.deployments[1].altPeer=a
expect_fail "多成员联邦环不完整" "入度" \
  -f "$TEST/members-federation.yaml" --set cluster.deployments[2].altPeer=b
expect_fail "多成员联邦参与者 listen IPv6" "IPv4" \
  -f "$TEST/members-federation.yaml" --set 'cluster.deployments[0].listen=[2001:db8::1]:3478'
expect_fail "多成员联邦参与者 listen 通配" "通配" \
  -f "$TEST/members-federation.yaml" --set 'cluster.deployments[0].listen=0.0.0.0:3478'
expect_fail "多成员联邦 clusterAddr IP 与 listen 不一致" "不一致" \
  -f "$TEST/members-federation.yaml" --set cluster.deployments[0].clusterAddr=10.0.0.21:34970
expect_fail "多成员联邦 altPort 冲突 listen 端口" "listen 端口" \
  -f "$TEST/members-federation.yaml" --set rfc5780.altPort=3478
expect_fail "多成员联邦 altPort 冲突 clusterAddr 端口" "clusterAddr" \
  -f "$TEST/members-federation.yaml" --set rfc5780.altPort=34970
expect_fail "多成员联邦 altPort 冲突 tlsListen 端口" "tlsListen" \
  -f "$TEST/members-federation.yaml" \
  --set cluster.deployments[0].tlsListen=10.0.0.11:5349 \
  --set cluster.deployments[1].tlsListen=10.0.0.12:5349 \
  --set cluster.deployments[2].tlsListen=10.0.0.13:5349 \
  --set rfc5780.altPort=5349
expect_fail "多成员联邦 altPort 冲突 dtlsListen 端口" "dtlsListen" \
  -f "$TEST/members-federation.yaml" \
  --set cluster.deployments[0].dtlsListen=10.0.0.11:5350 \
  --set cluster.deployments[1].dtlsListen=10.0.0.12:5350 \
  --set cluster.deployments[2].dtlsListen=10.0.0.13:5350 \
  --set rfc5780.altPort=5350
expect_fail "多成员联邦 altPort 冲突 service.port" "service.port" \
  -f "$TEST/members-federation.yaml" --set service.port=3479
expect_fail "cluster.deployments + rfc5780.enabled 但未开联邦" "rfc5780.federation" \
  -f "$TEST/members.yaml" --set rfc5780.enabled=true

# ---- 4. IPv6 字面量 --------------------------------------------------------
# 旧的字符集校验（`^[0-9a-fA-F:]+$`）放过了 `[1:2:3]`、`[::1::2]`；这里锁住分组数与每组位数。
echo "[4/4] IPv6 字面量（分组数 / 每组 1-4 位十六进制 / :: 至多一次）"

ipv6_values() { # <outfile> <addr 含方括号>
  cat >"$1" <<EOF
cluster:
  enabled: true
  instanceId: a
  secret: REPLACE_ME_SECRET
  members:
    - "a@$2:34970"
EOF
}

ipv6_ok() { # <addr 含方括号> <desc>
  local out="$WORK/ipv6-ok.yaml" rc=0 err
  ipv6_values "$out" "$1"
  # 重定向顺序有意为之：stderr 进 `$(...)`，stdout 进 .rendered（反过来会把两者混在一起）。
  err="$("$HELM_BIN" template ci-check "$CHART" -f "$out" 2>&1 >"$out.rendered")" || rc=$?
  if [ "$rc" -ne 0 ]; then
    bad "IPv6 正例 $1 被拒绝：${err%%$'\n'*}"
    return
  fi
  if ! grep -qF -- "- --cluster-listen=$1:34970" "$out.rendered"; then
    bad "IPv6 正例 $1 渲染成功但 --cluster-listen 不是 $1:34970"
    return
  fi
  ok "IPv6 正例 $1 通过（$2）"
}

ipv6_bad() { # <addr 含方括号> <keyword> <desc>
  local out="$WORK/ipv6-bad.yaml" rc=0 err
  ipv6_values "$out" "$1"
  err="$("$HELM_BIN" template ci-check "$CHART" -f "$out" 2>&1)" || rc=$?
  if [ "$rc" -eq 0 ]; then
    bad "IPv6 负例 $1 居然通过了（$3）"
    return
  fi
  if ! grep -qF -- "$2" <<<"$err"; then
    bad "IPv6 负例 $1 失败但错误信息不含「$2」：${err%%$'\n'*}"
    return
  fi
  ok "IPv6 负例 $1 被拒且含「$2」（$3）"
}

ipv6_ok "[::1]" "压缩写法"
ipv6_ok "[2001:db8::1]" "文档段 + 压缩"
ipv6_ok "[2001:db8:0:0:0:0:0:1]" "全展开 8 组"
ipv6_ok "[fe80::1]" "链路本地"

ipv6_bad "[::]" "通配" "全零压缩 = 通配"
ipv6_bad "[0:0:0:0:0:0:0:0]" "通配" "全零展开 = 通配"
ipv6_bad "[1:2:3]" "不是合法的 IPv6 字面量" "分组数不足"
ipv6_bad "[::1::2]" "不是合法的 IPv6 字面量" ":: 出现两次"
ipv6_bad "[12345::1]" "不是合法的 IPv6 字面量" "分组超 4 位十六进制"
ipv6_bad "[:::]" "不是合法的 IPv6 字面量" "三个冒号"

# ---- 汇总 ------------------------------------------------------------------
if [ "${#FAILS[@]}" -gt 0 ]; then
  printf '\n✗ check-helm: %d 处失败（共 %d 条断言）\n' "${#FAILS[@]}" "$N" >&2
  for item in "${FAILS[@]}"; do
    printf '  - %s\n' "$item" >&2
  done
  exit 1
fi
printf '\n✓ check-helm: %d assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）\n' "$N"
