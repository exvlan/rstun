# 修正 --alt-listen 未传 --tcp 也绑定 TCP 监听器

## Goal

修复 `bind()` 在启用 RFC 5780 `--alt-listen` 时无条件加入 `plan.tcp_listeners()` 的问题：
未传 `--tcp` 时不应绑定任何 TCP listener；传入 `--tcp` 时行为不变（两个 IP 的 primary 端口）。

## Scope

- `src/main.rs::bind`：仅当 `tcp == true` 时才把 `plan.tcp_listeners()` 加入绑定集。
- 单测：无 `--tcp` 时 `bound.tcp` 为空；有 `--tcp` 时仍为 2 个 listener（保留去重用例）。
- `CHANGELOG.md` Unreleased 记录行为修正。
- 不改 `rfc5780.rs` 的地址计算/协议语义；不改 CLI 帮助文字（本就写「and TCP with --tcp」）。

## Acceptance Criteria

- [x] `--alt-listen` 不传 `--tcp` 时只绑定 4 个 UDP socket，不监听 TCP。
- [x] `--alt-listen --tcp` 行为与之前一致（2 个 plan TCP listener + 额外 --listen 地址）。
- [x] `cargo test --no-default-features`、`cargo test --all-features`、`cargo fmt --all -- --check` 全绿。
- [x] `bash script/ci/check-docs.sh --no-build` 通过。
