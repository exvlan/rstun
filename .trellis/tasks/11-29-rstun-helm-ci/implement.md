# 执行计划：helm CI + IPv6

## 1. 脚本

| # | 事项 | 验证 |
| --- | --- | --- |
| 1.1 | `script/ci/check-helm.sh`：lint（4 组 values）+ 正例断言 + 负例表 | 本地跑通；故意改坏模板能红 |
| 1.2 | `contrib/helm/test/{members.yaml,members-existing-secret.yaml,single-existing-secret.yaml}` 固件 | `helm template -f` 各一次 |
| 1.3 | 脚本支持 `HELM=...` 覆盖二进制路径（本机 helm 在 /tmp/opencode） | 本地用 v4 跑、CI 用 v3 跑 |

## 2. CI

| # | 事项 | 验证 |
| --- | --- | --- |
| 2.1 | `ci.yml` 增 `helm` job（checkout + setup-helm v3.16.4 + lint + `check-helm.sh`） | 推送后 job 绿 |
| 2.2 | action 用 commit SHA 钉死（仓库惯例） | `git grep azure/setup-helm` 显示 SHA |

## 3. IPv6

| # | 事项 | 验证 |
| --- | --- | --- |
| 3.1 | `_helpers.tpl` 增 `rstun.requireIpv6`，`requireAddr` 的 IPv6 分支改调用它 | 四正四负 |
| 3.2 | 通配判定沿用「去 0 与 : 后为空」 | `[::]`、`[0:0:...:0]` 拒绝 |

## 4. 门禁

```bash
bash script/ci/check-helm.sh
HELM=/tmp/opencode/linux-amd64/helm bash script/ci/check-helm.sh
bash script/ci/check-docs.sh --no-build; echo rc=$?
# 默认渲染与 HEAD 逐字节一致
```

## 5. 进度

| 阶段 | 状态 | 证据 |
| --- | --- | --- |
| 脚本 + 固件 | 完成 | `HELM=/tmp/opencode/linux-amd64/helm bash script/ci/check-helm.sh` → `52 assertions`、rc=0；helm v3.16.4 同样 52/52 绿 |
| CI job | 完成 | `ci.yml` 新增 `helm` job（`azure/setup-helm@2f5e7bc6… # v5.1.0`，`version: v3.16.4`）；`yaml.safe_load` 通过、SHA 40 位 |
| IPv6 | 完成 | `rstun.requireIpv6`：`[::1]`/`[2001:db8::1]`/`[2001:db8:0:0:0:0:0:1]`/`[fe80::1]` 通过；`[::]`/全零 →「通配」，`[1:2:3]`/`[::1::2]`/`[12345::1]`/`[:::]` →「不是合法的 IPv6 字面量」 |

### 5.1 反证（脚本本身必须能红）

| 注入的破坏 | 结果 |
| --- | --- |
| 删掉 `_helpers.tpl` 的 `requireIpv6` 调用 | 4 条负数变红（`[1:2:3]`/`[::1::2]`/`[12345::1]` 渲染成功、`[:::]` 落到「通配」文案） |
| `_podspec.tpl` 的 `--cluster-listen={{ $m.clusterAddr }}` 写死成 `10.0.0.11:34970` | 1 条红（成员 b 的 `--cluster-listen`） |

### 5.2 兼容

- 默认渲染与改动前**逐字节一致**（`diff /tmp/opencode/helm-before.yaml <(helm template t contrib/helm)` 空）；
- `check-docs.sh --no-build` 仍绿（18 markdown / 2 help 片段 / 51 flag / 20 指标）。

## 复核收口

- `render()` 失败不再静默：打印 helm 错误首行、清空输出让后续断言继续（实测注入 `fail "boom"` 后能看到 `Error: … boom` 且其余断言照跑）。
- 新增 2 条 peer **内容**断言（`id@clusterAddr` 形态），堵住「地址与 id 写反但仍两成员一致」的漏检；断言数 52 → 54。
- 两处反证已实测：`addr@id` 注入 → 2 条红；`fail` 注入 → 渲染失败被打印但仍跑完。
