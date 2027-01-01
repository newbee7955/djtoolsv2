# 远程协助 2.10.5 独立升级验收

2027-01-01，Windows x64。针对双核显及 TURN 中继场景下「H.264 启动几秒后误回退至 JPEG、随后高码率 JPEG 打爆中继使 RTT 飙升」问题，修复硬编稳定性、传输拥塞控制与画面推送延迟。

## 发行包

使用 `build.ps1 -Plugin remote-assist` 独立打包。从 GitHub 取得上一版 `samba-manager-2.11.4` 的目录和签名并验签，再用 `tools/plugin_release.py` 生成增量目录。目录序号从 `1798559267` 增至 `1798812995`。远程协助从 `2.10.4` 升至 `2.10.5`，最低宿主保持 `2.0.2`，运行时 ABI（`8c9eac7a53704068a12a6034e23345f681ea1419d99f367ab7633ecf58c6340f`）和其余 15 个插件的完整条目保持不变。宿主与此前发布的附件均不变。

| 产物 | 字节 | SHA-256 |
| --- | ---: | --- |
| `remote-assist-2.10.5.zip` | 13,394,004 | `5887172fd8fe683fbb950fd51128a0b0a35f3ae2a2d48d0cfadaf0a47e6534c5` |
| `remote-assist-2.10.5.djn` | 35,054,445 | `a778e09068083e89dccdac7c62b0f148e33d7dc219f247c2e8b51fbceb670fb3` |

- `Release confirmation`：`93c5fa2d478c7a2e4b2051b93405c7b4bf2b51ecdd95872cc4b8e48812bd2c43`

## 主要变更

- **硬件编码与采集稳定性**：流中动态改码率 `hardware.bitrate(bps)` 容错不中断硬编；异步 MFT `need`/`have` 计数完整排空事件；分离 2 秒静态桌面心跳（P 帧）与强插关键帧，GOP 拉长至 `fps * 10` 并设置 `CODECAPI_AVEncCommonBufferSize`；修复静止满 700 ms 误判 `hardware encoder stalled`（改为超 80 ms 主动喂帧冲出缓存、真正无输出超 3 秒才判定卡死）；缓存 VPS/SPS/PPS 自动补齐缺头关键帧；瞬态 `DXGI_ERROR_ACCESS_LOST` / `DXGI_ERROR_SESSION_DISCONNECTED` 自动重建采集；支持带 `seq_scaling_matrix_present_flag` 的 H.264 High Profile SPS；解码端放宽 NV12 对齐上限至 `w+256 / h+256` 并复用 `ID3D11VideoProcessorOutputView`。
- **传输拥塞、JPEG 兜底限流与原因可见**：`Assembler` 支持最多 3 帧的有界乱序重组使 WebRTC NACK 重传生效；`wire::run` 改为 2 线程 Tokio 运行时；视频发送端采用独立 2-slot 队列与轻量 RTP pacing；仅在 `"connected"` 会话期间启用 1 ms 系统定时器精度；`Rate::bps_for` 按实际输出分辨率与是否 `TURN 中继` 限流，`Rate::observe_rtt` 基于 RTT 排队延迟退让与恢复，JPEG 兜底同步按中继和 RTT 动态降质限帧；放宽 `link.tx` 请求与发送预留阈值避免误丢 P 帧；回退时通过 `fallback_with` 展示精简中文原因，共享端状态行直接展示 `v.media`。
- **实时推送与共享内存复用**：新增 `Server::AssistEvent` 与 `Event::AssistTick` 合并唤醒，查看端免高频轮询且不阻塞 `self.busy` 输入通道，连接态兜底轮询放宽至 250 ms；查看端 `surface::Reader` 跨帧复用共享内存只读映射，写端锁等待放宽至 16 ms。

## 回归范围

| 检查 | 结果 |
| --- | --- |
| 媒体核心库（`dj-assist-video`） | `cargo test --release --locked -p dj-assist-video -- --include-ignored --nocapture` 9 项全通过，覆盖 `hardware_roundtrip`（AVC 120 帧 2.158 s / HEVC 120 帧 2.528 s）、乱序与 `u16` 回绕重组、缺包超时、参数集补齐与 High Profile scaling matrix SPS 解析 |
| 协议库（`dj-studio`） | `cargo test --release --locked -p dj-studio` 9 项全通过 |
| 插件控制器（`dj-plugin-service --features assist`） | 79 项通过、7 项默认忽略（含新增实际分辨率/中继码率、RTT 退让恢复、JPEG 限流与 `fallback_with` 测试）；另单独运行本机核显 `desktop_rtp_hardware_loopback`（AVC 26.6～27.6 fps、HEVC 57.0 fps、RTT 2～3 ms、回退 JPEG 均通过）与 `uhd_reopens_after_failed_60fps_switch` 通过 |
| 宿主与边界检查 | `cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host` 47 项通过（含内置版本一致性校验）；`py -3 -B tests/ui-contract.py` 与 `./tests/native-split.ps1` 通过；`build.ps1 -Plugin remote-assist` 零警告打包通过 |
| 增量发行目录核验 | `tools/plugin_release.py` 确认运行时 ABI 一致且仅 `remote-assist` 条目变化；`tools/confirm_plugins.py --check` 通过 |

未在两台真实核显电脑 + 公网 TURN 中继环境下完成端到端实测，未重跑隔离窗口脚本 `tests/perf/assist_desktop.py`。本地发行附件保存在 `build/remote-assist-2105-release/`。
