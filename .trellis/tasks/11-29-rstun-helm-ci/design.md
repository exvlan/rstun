# 设计：helm CI 冒烟 + IPv6 校验

## 1. CI 作业形态

新增 `.github/workflows/ci.yml` 的一个 `helm` job（与现有 job 并列，不阻塞无关 job）：

```yaml
  helm:
    runs-on: ubuntu-24.04
    steps:
      - checkout
      - azure/setup-helm@<SHA> with version: v3.16.4    # 钉 v3，顺带验证 v3 兼容
      - helm lint --strict contrib/helm
      - helm lint --strict contrib/helm -f contrib/helm/test/members.yaml
      - bash script/ci/check-helm.sh
```

**为什么把断言放进脚本**（`script/ci/check-helm.sh`）而不是 YAML 里堆 shell：
和 `check-docs.sh` 同风格、可本地复跑、负例清单可读可维护。

`script/ci/check-helm.sh` 结构：

1. `helm lint --strict`（默认 / 成员 / 成员+existingSecret / 单成员+existingSecret）
2. 正例渲染到临时目录，逐条断言（Deployment/Service 数量、peer 列表一致、`--cluster-listen` 自成员、
   明文 secret 不在 args、`valueFrom` 存在）
3. 负例表：`for case in ...; do expect_fail ...; done`，每条断言「非零退出 + 错误信息包含关键字」
4. 默认渲染与签名用的 golden 对比？**不做**（golden 会随 chart 改动频繁变）；
   改为断言「默认渲染里不含任何 `cluster-` 字符串」——单实例路径零 cluster 泄漏

## 2. IPv6 校验

在 `_helpers.tpl` 增 `rstun.requireIpv6`（被 `requireAddr` 调用）：

- 去括号后按 `::` 切分（最多两段，`len(parts) <= 2`）；
- 每段按 `:` 切分，忽略空串；每组的正则 `^[0-9a-fA-F]{1,4}$`；
- 有 `::` 时组数 ≤ 7，无 `::` 时组数 == 8；
- 全零判定（`::` / `0:0:...:0`）仍拒绝（通配）。

边界：`::` 单独出现（`[::]`）→ 通配，拒绝；`[::1]` → 组数 1 ≤ 7，通过。

## 3. 兼容

- CI 只读，不改发布产物；
- IPv6 收紧只影响**非法**输入（当前会被二进制拒绝），合法地址行为不变；
- 默认渲染零变化（改的是校验宏）。

## 4. 风险

| R | 缓解 |
| --- | --- |
| CI 装 helm 增加耗时/失败点 | 钉版本 + `azure/setup-helm` 缓存；job 独立，失败不阻塞测试矩阵 |
| IPv6 正则写错把合法地址拒了 | 四正四负 + 现有成员示例（IPv4）回归 |
| `check-helm.sh` 与模板漂移 | 脚本断言的是**行为**（渲染结果），不是模板文本 |
