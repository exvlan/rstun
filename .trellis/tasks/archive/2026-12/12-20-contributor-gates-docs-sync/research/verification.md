# 验证证据：同步贡献者门禁文档与 check-docs 扫描注释

日期：2026-12-20

## 改动

- `CONTRIBUTING.md`「改了这些文件还要跑对应脚本」表新增两行：
  `contrib/{k8s,docker}/**` → `bash script/ci/check-examples.sh`；
  `.github/workflows/**` → `bash script/ci/check-workflows.sh`（action SHA / mdbook / setup-helm /
  rust toolchain 固定点）。
- `.github/pull_request_template.md`「按改动面追加」清单新增
  `check-version-pins.sh`（版本号 / 镜像示例 / 部署清单）、`check-examples.sh`
  （`contrib/{k8s,docker}` 示例）与 `check-workflows.sh`（`.github/workflows` 固定点 / 工具链）。
- `script/ci/check-docs.sh` 仅改两处注释：文件头扫描入口描述改为「仓库根 `*.md` + ...」；
  扫描范围注释按实现列全根目录 `*.md`（README / SECURITY / CONTRIBUTING / CHANGELOG / AGENTS）。
  运行逻辑零变化。
- `.trellis/spec/backend/quality-gates.md` Tests Required 第 7 条中的 release-preflight 静态门禁
  列表由 `docs`/`helm`/`examples` 补齐为 `docs`/`helm`/`examples`/`workflows`。

## 本地验证

```text
$ git diff --check
（exit 0）

$ bash -n script/ci/check-docs.sh
（exit 0）

$ bash script/ci/check-workflows.sh
✓ check-workflows: 416 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain 固定点）

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110
```

纯文档 + 脚本注释改动（依全局 G6 纯文档例外直接自检 diff，无运行逻辑变化）。

## 远端 CI（提交 `656e5ec`）

- CI run `50578362694`（https://github.com/exvlan/rstun/actions/runs/50578362694）：success；
  含 `workflow pins (actions SHA + tool pins)`、`docs (check-docs + mdbook)`、`contrib examples`、
  `helm chart`、`version pins`、`test` 矩阵、`packaging`、`deny` 等全部作业 success。
- Docs workflow 未触发：本次改动仅在 `CONTRIBUTING.md` / `.github/pull_request_template.md` /
  `script/ci/check-docs.sh` / spec，未命中 `docs.yml` 的 `paths`（`docs/book/**`、`CHANGELOG.md`、
  自身），符合触发契约；最近一次 Docs run `50578121546`（`35be843`）success。
- 上一归档提交 `6717599` 的 CI run `50578265821` 因新 push 并发组取消（已跑完的作业均 success），
  不涉及失败；最终树以 `656e5ec` CI 为准。
