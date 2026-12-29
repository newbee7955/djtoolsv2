# Samba 文件管理 2.11.4 独立升级验收

2026-12-29，Windows x64。本次为 Samba 文件管理插件新增基于 SQLite 快照的双向/单向目录同步与后台定时调度能力，并将底层 SMB 客户端升级至 SMB 3.1.1 及全双工自适应流水线传输。

## 发行包

使用 `build.ps1 -Plugin samba-manager` 独立打包。从 GitHub 取得上一版 `plugins-2.0.5` 的目录和签名并验签，再用 `tools/plugin_release.py` 生成增量目录。目录序号从 `1798521039` 增至 `1798559267`。Samba 文件管理从 `2.10.4` 升至 `2.11.4`，最低宿主保持 `2.0.2`，运行时 ABI（`8c9eac7a53704068a12a6034e23345f681ea1419d99f367ab7633ecf58c6340f`）和其余 15 个插件的完整条目保持不变。宿主与此前发布的附件均不变。

| 产物 | 字节 | SHA-256 |
| --- | ---: | --- |
| `samba-manager-2.11.4.zip` | 9,919,030 | `71952503e04e7aea525b8085d231893da1e34be936383aa1024461438caae3b1` |
| `samba-manager-2.11.4.djn` | 25,171,814 | `4dc1e59240451752df20d409930ec9eb76b10fb8d5b2e1fc21424d8a20e10486` |

- `Release confirmation`：`6dd1ced683b669d590a1b179378fa684fbb5071d1242d71fa1cc2a3fab1c218d`

## 主要变更

- **目录同步与后台调度**：支持双向同步及单向同步（本机 → 远端、远端 → 本机）、定时后台同步（`background: true`，有启用规则时关闭标签继续按计划执行，无启用规则时自动退出后台控制器）、独立 SQLite 基线（`<profile>/samba-sync/state.sqlite3`）、非破坏性试跑预览、删除忽略（双向不删对端且不重新拉回，单向同步时源目录删除文件不同步到目标目录）与冲突副本（`*.sync-conflict-YYYYMMDD-HHMMSS-remote.*`）三种处置方式。
- **SMB 3.1.1 协议与传输优化**：新增 SMB 3.1.1（`0x0311`）协商、SHA-512 预认证完整性哈希链、非匿名 `TREE_CONNECT` 强制 AES-128-CMAC 签名（数据阶段沿用服务端策略），「测试连接」展示协商协议版本；实现真全双工流水线写入、`FileEndOfFileInformation` 预分配、渐进自适应分块窗口（`128 KiB × 256 KiB` 起步，按实测速率自动升至 `1 MiB × 8 MiB` 或弱网降档至 `64 KiB × 128 KiB`）、`SmbAbort` 竞态安全秒级取消及断链短路重连。

## 回归范围

全部自动化测试均使用临时目录、独立配置与进程内回环 Mock SMB 服务器，未使用真实用户数据。

| 检查 | 结果 |
| --- | --- |
| SMB 核心库（`dj-smb2`） | `cargo test --release --locked -p dj-smb2` 15 项全通过，覆盖 SMB 2.1 / SMB 3.1.1（可选签名与强制签名、匿名访客）、预认证哈希与签名往返、`LARGE_MTU` 全双工大块读写、乱序响应、预分配、`SmbAbort` 取消与断链短路 |
| 插件控制器（`dj-plugin-service --features samba`） | 60 项通过、2 项忽略（与本次无关的便携更新夹具与外网 FFmpeg 下载），覆盖双向/单向增量同步、删除忽略与恢复、冲突副本与处置、试跑非破坏性、无界面后台调度、传输中取消清理 `.part`、断网退避与连接档案变更自动暂停 |
| 宿主与边界检查 | `cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host` 47 项通过（含内置版本一致性校验）；`py -3 -B tests/ui-contract.py` 与 `./tests/native-split.ps1` 通过；修改文件 `rustfmt --edition 2021 --check`、`ruff check` 与 `ruff format --check` 通过 |
| 增量发行与回环升级 | `tools/confirm_plugins.py --check` 通过；`tests/perf/plugin_feed.py` 使用 2.0.5 在线宿主与 `samba-manager-2.10.4.djn` 完成在线目录核验、旧目录拒绝、从 `2.10.4` 升级至 `2.11.4`、回滚至 `2.10.4` 及 15 个未变更插件条目一致性验证 |
| 真实 NAS 人工验证 | 用户在公网反向穿透 Samba 4.x 环境完成 `2.11.4` 签名包实测，SMB 3.1.1 协商及文件上传/同步速率恢复正常 |

未执行需要独立桌面的完整 16 插件视觉回归（`views15.py`）与物理局域网多端并发压测；本地发行附件与校验记录保存在 `build/samba-2114-release/`。
