# 验证证据：多实例/RFC 6062 说明与 Cargo 注释同步

日期：2026-12-20

## 修改范围

- `SECURITY.md`：多实例条目区分默认单进程（LB 源地址亲和）与 `--cluster-listen`
  集群（静态成员表 + 一致性哈希归属、跨实例转发；allocation 仍在归属实例内存、不复制/不持久化）。
- `docs/book/src/protocol.md`：
  - 「TURN 侧能做的都已经做了」清单补 RFC 6062 双向 TCP allocation（`--turn-tcp-relay`，默认关）；
  - 从「未实现（有意）」删除已实现的 RFC 6062 条目；
  - 多实例条目同步集群模式与非集群模式两种形态。
- `docs/book/src/turn.md`：部署注意的多实例条目同步集群归属/转发语义，保留非集群 LB 亲和说明。
- `Cargo.toml`（仅注释，版本/依赖/feature/lock 不变）：
  - lean/full 未 strip 体积 `~3.5/~8.0 MB` → `4.66/9.13 MB`；
  - 鉴权直接依赖说明补全为 5 → 9（unix 再加 `libc` 共 10；Windows 9）；
  - 依赖树行数 `89 行` → `87 行`。

## 事实核对

```text
$ cargo tree -e normal --locked --offline | wc -l
87
$ grep -n '^version' Cargo.toml | head -1
6:version = "26.410.110"
$ python3 - <<'PY' ... tomllib.load(Cargo.toml)
Cargo.toml version: 26.410.110
$ git diff -- Cargo.toml Cargo.lock
（Cargo.toml 仅注释 diff；Cargo.lock 无 diff）
```

体积数字沿用上一轮同一树实测（README 依赖面表、`Dockerfile`、`docs/book/src/docker.md`、
`.github/workflows/release.yml` 已同步）：

```text
lean 未 strip: 4,656,232 bytes = 4.66 MB
full 未 strip: 9,129,096 bytes = 9.13 MB
```

## 门禁（本地重跑）

```text
$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-workflows.sh
✓ check-workflows: 416 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain 固定点）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ git diff --check
（exit 0）
$ python3 yaml.safe_load / tomllib
yaml/toml ok
```

旧值扫描（`SECURITY.md`、`docs/book/src/protocol.md`、`docs/book/src/turn.md`、`Cargo.toml`）：
`~3.5 MB`、`~8.0 MB`、`89 行`、裸「从 5 个变成 9 个」均无残留；「源地址亲和」只保留在
明确限定「未启用集群 / 默认单进程」的句子中。

## 冷上下文复核（trellis-check，只读）

- 第一轮：**0 Blocking / 2 Should-fix / 2 Nit**。
  - Should-fix 1：`Cargo.toml` 体积注释中的命令缺 `--release`（4.66/9.13 MB 是 release
    未 strip 产物）。已改为 `cargo build --release` / `cargo build --release --features full`。
  - Should-fix 2：`turn.md`/`protocol.md` 写「`401` 后重试必须落到同一实例」不准确——共享
    `--auth-secret` 时 401 nonce 挑战可跨实例重放，真正需要粘性的是 allocation 建立后同一
    5 元组的后续请求。两处已改为「allocation 建立后，同一 5 元组的 `Refresh`/`CreatePermission`/`Send`
    等必须落到该实例」，`turn.md` 另注明 401 挑战可在共享 secret 的实例间重放。
  - Nit 1：`protocol.md` 段内嵌套全角括号已拆为独立句。
  - Nit 2：`SECURITY.md` 非集群分支补全为「LB 一致性哈希/源地址亲和」，三处口径一致。
- 复核独立核实：多实例章节与 `src/cluster.rs` / `src/auth.rs` / `src/turn.rs` 实现一致；
  RFC 6062 双向已实现且默认关；`cargo tree` 87 行、直接依赖 10/15；`Cargo.toml` 仅注释改动、
  version/features/dependencies/target deps 与 HEAD 相同；`Cargo.lock` 无 diff；体积数字与
  README/Dockerfile/docs/book/src/docker.md/release.yml 一致；全部本地门禁通过；范围无越界；
  活文档旧事实残留清零。

## 远端 CI（提交 `56316d2`）

- CI run `50581026428`（https://github.com/exvlan/rstun/actions/runs/50581026428）：success
  （全部作业通过）。
- Docs run `50581026363`（https://github.com/exvlan/rstun/actions/runs/50581026363）：success
  （`docs/book/src/protocol.md` / `turn.md` 命中路径，重建并部署 Pages）。
- Schedule guard run `50581026345`：success。
