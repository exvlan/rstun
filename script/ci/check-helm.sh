#!/usr/bin/env bash
#
# script/ci/check-helm.sh —— `contrib/helm` 的模板期护栏回归
#
# chart 把大量错误从「Pod CrashLoop / TURN 偶尔 437」前移到了模板期 `fail`，
# 而这些 `fail` 只在有人手动 helm template 负例时才会被走到 —— 谁改模板都可能静默让护栏失效。
# 本脚本就是那些护栏的回归：正例必须渲染成功且满足不变量，负例必须以**非零退出 + 关键字**失败。
#
# 检查四层：
#   1. lint：`helm lint --strict`（默认 / 多成员 / 多成员+existingSecret / 单成员+existingSecret）；
#   2. 正例断言（渲染结果，不是模板文本）：默认渲染不含任何 `cluster-`；多成员渲染 2 Deployment
#      + 2 Service、每成员 `--cluster-listen` = 自己的 clusterAddr、两成员 `--cluster-peer` 逐行相同、
#      明文 secret 只在 env 不在 args；existingSecret 渲染成 `valueFrom.secretKeyRef`；
#   3. 负例表：`replicaCount>1`、成员端口不一致、tcpRelayPorts 重叠、通配 listen、
#      secret/existingSecret 同给、缺 instanceId —— 每条都必须「非零退出 + stderr 含关键字」；
#   4. IPv6 字面量：`::` 至多一次、每组 1-4 位十六进制、分组数随 `::` 变化（四正六负）。
#
# 用法：
#   bash script/ci/check-helm.sh                 # 依次找 $HELM → helm → /tmp/opencode/.../helm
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
    sed -n '2,25p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  "") ;;
  *)
    echo "check-helm: 未知参数 $1" >&2
    exit 2
    ;;
esac

# ---- 找 helm ---------------------------------------------------------------
# 优先显式 `$HELM`（显式给错就直接报错，不静默跳过）；否则 `helm` → 本机预置路径；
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
echo "[1/4] helm lint --strict（4 组 values）"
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

# ---- 2. 正例断言 -----------------------------------------------------------
echo "[2/4] 正例渲染断言"

# 2a. 默认渲染：单实例路径必须**零 cluster 泄漏**（R5：默认渲染与改动前一致）。
render "$WORK/default.yaml"
assert_eq "$(count_kind "$WORK/default.yaml" Deployment)" 1 "默认渲染：1 个 Deployment"
assert_eq "$(count_kind "$WORK/default.yaml" Service)" 1 "默认渲染：1 个 Service"
assert_not_contains "$WORK/default.yaml" "cluster-" "默认渲染：不出现任何 cluster- 参数/字段"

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
printf '\n✓ check-helm: %d assertions（lint 4 组 + 正例不变量 + 负例 + IPv6 四正六负）\n' "$N"
