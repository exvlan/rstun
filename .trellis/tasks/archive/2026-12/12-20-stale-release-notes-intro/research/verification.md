# 验证证据：修正 Release 说明开场白

日期：2026-12-20

## 修改

`.github/workflows/release.yml` Render release notes 开场白：

- 旧：`独立 STUN 服务器 rstun（RFC 5389 Binding；RFC 5780 需 --alt-listen）。`
- 新：`独立 STUN/TURN 服务器 rstun（RFC 5389 Binding；RFC 5780 可选：单实例 --alt-listen 或集群 --alt-peer 联邦）。`

## 本地门禁

```text
$ bash script/ci/check-workflows.sh
✓ check-workflows: 416 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain 固定点）

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.111

$ git diff --check
（exit 0）
```

- `yaml.safe_load(.github/workflows/release.yml)`：通过。
- 旧文案扫描（`独立 STUN 服务器`、`RFC 5780 需 --alt-listen`）：release.yml 0 命中。
- 范围：仅 `.github/workflows/release.yml` 1 行（外加任务文件）；未触碰 `src/**`、
  `Cargo.toml`/`Cargo.lock`、版本钉死点、已发布 tag/Release。

## 临时文件清理（用户已确认）

```text
删除前：
-rwxr-xr-x 5,492,592 /tmp/opencode/rstun-full-lto
-rwxr-xr-x 2,874,192 /tmp/opencode/rstun-lean-lto
drwxr-xr-x /tmp/opencode/rstun-turn  （约 50M，真实目录非软链）

删除后：
ls: 无法访问 '/tmp/opencode/rstun-turn': 没有那个文件或目录
ls: 无法访问 '/tmp/opencode/rstun-lean-lto': 没有那个文件或目录
ls: 无法访问 '/tmp/opencode/rstun-full-lto': 没有那个文件或目录
```

## 远端 CI（提交 `d1000d0`）

- CI run `50584902750`（https://github.com/exvlan/rstun/actions/runs/50584902750）：success。
- Schedule guard run `50584902757`：success。
- 本次仅改 workflow 文案，未命中 `docs.yml` paths（未触发 Docs，符合契约）。
