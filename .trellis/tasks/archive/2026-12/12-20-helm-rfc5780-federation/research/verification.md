# 验证证据：Helm chart RFC 5780 联邦

日期：2026-12-20

## 工具

- helm v3.16.4（`/tmp/opencode/helm-v3.16.4/linux-amd64/helm`，CI 钉死版本）
- helm v4.3.3（`/tmp/opencode/helm-v4.3.3/linux-amd64/helm`）
- 改动前默认渲染 baseline：`/tmp/opencode/helm-default-before.yaml`
  （以及 `members` / `members-existing-secret` / `single-existing-secret` 三个 fixture 的 baseline）

## 结果（原始尾部）

```text
=== helm v3.16.4 check-helm tail
  ok   IPv6 负例 [:::] 被拒且含「不是合法的 IPv6 字面量」（三个冒号）

✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）
=== helm v4.3.3 check-helm tail
  ok   IPv6 负例 [:::] 被拒且含「不是合法的 IPv6 字面量」（三个冒号）

✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）
=== default + existing fixture byte-diff vs baseline
default identical (byte-for-byte)
members identical
members-existing-secret identical
single-existing-secret identical
=== check-docs
check-docs: 扫描 18 个 markdown、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）
=== fmt
FMT_OK
=== clippy
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.06s
clippy_status=0
=== tests

test result: ok. 340 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.66s
=== pins
check-version-pins: 6 处钉死点全部 = 26.410.110
```

另：本地无 `HELM` / `helm` 时 `bash script/ci/check-helm.sh` 按契约 SKIP + exit 0。

## 冷复核 follow-up（Should-fix + nits）

- `service.yaml`：单实例 `listen.addresses` 的 Service `targetPort` 改用 `rstun.dec`
  十进制规范化（`10.0.0.11:03478` → `3478`，不再被 Helm `int` 解析成 0）；非联邦
  `rfc5780.altPort` 的 Service `port/targetPort` 同样改用 `rstun.dec`（`03479` → `3479`）。
- `_helpers.tpl`：新增 `rstun.altPeer` 严格类型 helper（缺失/null/空串 = 非参与者；数字/布尔/
  列表/映射 fail；非空字符串原样返回），贯通共享校验、participant 检测、`_podspec.tpl` 与
  `cluster-members.yaml` Service 渲染。顶层 stray 关闭联邦的错误文案改为明确提示
  `rfc5780.federation.enabled=true` 与 `rfc5780.enabled=true`。
- `check-helm.sh`：新增前导零端口、`service.enabled=false`（Pod 仍暴露 alt、允许
  `altPort==service.port`）、联邦关闭 stray 顶层/成员 `altPeer`、`altPeer` 数字 0/布尔
  false/字符串 `"0"`/列表/映射负例（153 → 188 条断言）。`--help` 的 sed 范围修到 2..32 行，
  用法注释改为实际查找顺序 `$HELM` → PATH 里的 `helm`（不再声称查 `/tmp/opencode/.../helm`）。
- `values.yaml` / `contrib/README.md`：修正过时的默认镜像 tag 注释（`--cluster-*` 26.410.108+；
  RFC 5780 联邦 `--alt-peer` 需 26.410.111+ 或自建 main；未改实际 `image.tag` / 版本钉死点）。

## 改动文件

- `contrib/helm/values.yaml`（新增联邦 values/注释/示例、修正镜像 tag 注释；默认值不变）
- `contrib/helm/templates/_helpers.tpl`（IPv4 helper、`altPeer` 严格类型 helper、`federationAltPort`、共享联邦校验）
- `contrib/helm/templates/_podspec.tpl`（联邦参数/参与者检测与 `stun-alt-udp` 端口）
- `contrib/helm/templates/deployment.yaml`（接入共享校验）
- `contrib/helm/templates/cluster-members.yaml`（移除旧 rfc5780 无条件拒绝、接入校验、参与者 Service alt 端口）
- `contrib/helm/templates/service.yaml`（十进制规范化 listen/altPort、联邦/单实例注释）
- `contrib/helm/test/members-federation.yaml`（新增：3 成员环）
- `contrib/helm/test/single-federation.yaml`（新增：单成员 a→b）
- `script/ci/check-helm.sh`（lint 6 组、联邦正例/部分参与/前导零/负例矩阵，188 条断言）
- `.trellis/spec/backend/distribution.md`、`.trellis/spec/backend/quality-gates.md`
- `contrib/README.md`、`docs/book/src/nat-discovery.md`、`CHANGELOG.md`
