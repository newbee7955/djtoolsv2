# 远程协助 2.10.2 验收记录

本地构建，Windows x64。对照组为 2.0.3 完整包内的远程协助 2.10.1。新插件经宿主校验独立升级。回归使用全新的临时配置、独立 Windows 桌面、回环信令和合成内容。测试伙伴只提供查看权限，未读取用户桌面，未向系统注入远程输入。

## 画面延迟

旧版低延迟模式仍以画面周期刷新两端界面。控制器等待界面请求后才处理已完成的采集和远程事件。新版本仅在桌面共享连接期间独立处理，低延迟模式的等待上限为 6 毫秒，普通模式为 12 毫秒。低延迟查看端每 16 毫秒尝试获取新状态，最多一个在途请求。相同状态跳过重绘。发送端短暂拥塞时只保留最新待发帧，超过 500 毫秒丢弃。采集仍受所选帧率限制。

同机 Release 构建交替跑三轮，每轮每个尺寸对同一合成桌面编码 11 次，记录每轮中位数。计时区间从已有的 BGR 缓冲区开始，到 JPEG 编码完成为止。1080p 的两个实现均请求质量 84。旧版未开放 2K 和 4K。

| 编码路径 | 第一轮 | 第二轮 | 第三轮 | 三轮中位数 | JPEG 字节数 |
|---|---:|---:|---:|---:|---:|
| 2.10.1 软编码 1080p | 31.967 ms | 31.079 ms | 31.171 ms | 31.171 ms | 316319 |
| 2.10.2 WIC 1080p | 3.623 ms | 3.668 ms | 3.704 ms | 3.668 ms | 300206 |
| 2.10.2 WIC 2K | 6.644 ms | 6.681 ms | 6.722 ms | 6.681 ms | 526095 |
| 2.10.2 WIC 4K | 14.517 ms | 15.003 ms | 14.789 ms | 14.789 ms | 1184398 |

上述结果仅衡量编码，未计入屏幕读取、网络传输、解码、显示器刷新和输入响应。30 帧为目标上限，实际帧率受机器和带宽影响。高噪声画面可能需要多次调整压缩质量以满足 1536 KiB 上限。

## 回归结果

- 旧版在 1920 × 1080 显示器点击全屏后，画面仍在 1136 × 739 的插件子窗口内。新版在同一显示器创建无父窗口的全屏视图，客户区与实际窗口矩形均为 1920 × 1080。原标签窗口句柄保持不变。初版反复销毁全屏窗口后曾出现画面停更，最终包在同一会话复用窗口，断开时释放。
- 最终签名包在原版宿主连续三轮通过完整回环流程。普通窗口依次解码 1080p、2K、4K，点击进入全屏，验证工具栏自动收起与顶边唤回。在全屏中切换至 1080p，Esc 返回后切到 2K，F11 进入和退出后切到 4K，再进全屏并由对端断开。除档位回报外，脚本还检查由实际编码尺寸决定的灰度标记。显示器为 1080p，4K 帧在本机按比例显示。
- 受控端共享条由 484 × 80 缩小至 278 × 42，详情为 488 × 70（96 DPI）。隐藏主窗口、配对后仅查看、关闭拒绝、等待超时、再次确认、展开、断开及直接点停止均通过。安卓信令使用模拟来访，未采集桌面。远程协助普通窗口、窄窗、深色宽松 16 号字、浅色紧凑 14 号字和标签复用通过。
- 服务测试 62 项通过，5 项默认跳过。其中 VP8、编码计时和桌面测试伙伴分开运行，未运行无关的主程序更新和 FFmpeg 公网安装用例。插件窗口与共享界面测试共 14 项通过。界面契约、原生依赖边界、Markdown 编辑器菜单及 Samba 图片和短视频回环回归通过。
- 用 2.0.3 在线版空配置安装最终 ZIP 中的插件，校验签名及界面预检，通过停用、重启、启用、卸载和重装。用已发布的完整包和本地组装的签名测试目录运行兼容测试，远程协助 2.10.1 升至 2.10.2、回滚、重启以及其他插件状态保持均通过。一次并行运行中旧版视频下载器安装因 Windows 拒绝访问中断，新临时配置复跑通过。
- 旧配置的原均衡档迁移为 1080p，保留原有帧率和低画质选择。选择 2K 和 4K 需要两端支持，旧端回退至原有档位范围。签名插件可单独安装，无需更新 2.0.3 宿主。

未覆盖两台物理电脑之间的输入延迟、跨公网或 TURN 中继实测、实体 4K 和多屏混合缩放、真实安卓手机及多显示器拖动体验。

## 插件发行

在 2.0.2 完整包中单独升级远程协助后，签名插件也通过了上述全屏、分辨率切换及断线恢复流程。最低宿主版本沿用 2.0.2。两台电脑都要升级远程协助才能使用 2K 和 4K。

[远程协助 2.10.2](https://github.com/newbee7955/djtools-plugins/releases/tag/remote-assist-2.10.2) 以 `plugins-2.0.3-r2` 的已验签目录为基础，目录序号从 `1797947873` 增至 `1797986094`。16 个条目中只变更远程协助，保留另外 15 项的版本、地址和摘要。

| 文件 | 字节数 | SHA-256 |
| --- | ---: | --- |
| remote-assist-2.10.2.zip | 12,972,794 | `afcf44c82d6eb3cb9504f09d05c2d199267e69cc146afd487556fe7bf522b0d3` |
| remote-assist-2.10.2.djn | 33,753,393 | `1fc89975f05eec1a163fd38b24c3b4d58872681c09549b6ee32f0560d51c869b` |

## 复验入口

先在仓库根目录运行以下 PowerShell 命令。使用构建输出中实际显示的测试程序路径，避免误用其他插件的同名测试二进制。

```powershell
./build.ps1 -Plugin remote-assist -OutputDirectory build/assist-verify
$env:DJ_VERIFY_KEY = (cargo run --release --locked -q -p xtask -- public-key).Trim()
cargo test --release --locked -p dj-plugin-service --lib --no-default-features --features assist -- --test-threads=1
```

将 `$core` 指向新解压的原始 2.0.3 完整包中的 dj-core.exe，将 `$fixture` 指向上一步输出中 Running unittests 所列的 exe。以下窗口脚本使用 96 DPI 单显示器，截图目录每次取新路径。

```powershell
$pkg = Resolve-Path build/assist-verify/2.0.3-Packages/remote-assist-2.10.2.djn
& $fixture desktop_timings --ignored --nocapture --test-threads=1
python -B tests/perf/assist_desktop.py $core $fixture --baseline --screens build/assist-before
python -B tests/perf/assist_desktop.py $core $fixture --upgrade $pkg --screens build/assist-after
python -B tests/perf/assist282.py $core --upgrade $pkg --paired --hide --expire --screens build/assist-consent
python -B tests/perf/plugins13.py $core --packages (Split-Path $pkg) --only remote-assist --appearance --screens build/assist-views
```
