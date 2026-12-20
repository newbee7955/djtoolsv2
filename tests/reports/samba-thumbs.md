# Samba 文件管理 2.8.2 缩略图回归

## 验证范围

首轮服务测试使用临时配置和开启 SMB 签名的 127.0.0.1 模拟共享，全部 6 项通过，耗时 0.44 秒。设置测试环境变量后，测试会额外生成并核验 250 毫秒的蓝色 MP4。未设置该变量时测试跳过视频取帧。

- 1600 × 1200 红色 BMP 大于旧的 4 MiB 限制。验证取消后重试、输出 240 × 180 以及红色像素。
- 模拟 NAS 读取蓝色 MP4，先在无组件和无缓存时验证返回空，再通过独立范围流取帧，验证蓝色像素，最后在无组件时复用缓存。
- 另覆盖损坏的 JPEG、25 MiB 无效图片、带 EXIF 内嵌图的 JPEG、PNG、预览与播放票据隔离、跨请求剩余读量与撤销，以及原有保存凭据和非默认端口回归。

```powershell
# desktop-v2 工作目录，沿用项目的 Rust 环境和 DJ_VERIFY_KEY
$env:DJ_SAMBA_TEST_FFMPEG = "$PWD/build/media-tools/ffmpeg.exe"
cargo test --release --locked --offline -p dj-plugin-service --no-default-features --features samba --lib samba -- --nocapture
cargo build --release --locked --offline -p dj-smb2 --features test-server --example fixture13
$env:PYTHONPATH = "$PWD/build/pydeps"
python -B tests/perf/samba13.py build/verify13b/Doujiao2-Preview13/dj-core.exe --screens build/samba-thumbs-282 --upgrade dist/Preview13.1-Packages/samba-manager-2.8.2.djn --fixture target/release/examples/fixture13.exe --media build/media-tools/ffmpeg.exe
```

首轮签名实窗测试检测到网格红蓝像素均为 0。公共运行时处理 Start 时先调用 stop，提前创建的缩略图工作池已退出，串流监听器也被标记停止。现改为收到有效请求时创建工作池，停止后使用新的串流服务。端到端测试补上启动时停止、刷新、拒绝过期请求和异步生成图片的检查。

修复后再次运行服务测试，6 项全部通过。独立桌面临时配置的签名包通过登录、网格、滚动到底、返回顶部、进入空目录、返回、列表、搜索第 40 项之后的黄色图、断开。FFmpeg 位于开发工作区时会触发来源路径保护，已实测此时仍显示图片并提示视频组件缺失。正向测试采用正常的导入副本布局，写入临时 DPAPI 媒体偏好并核对实际 FFmpeg 摘要。完整包自带新版时可去掉 --upgrade 及对应路径。

## 资源和限制

- 两个生成线程，界面最多等待 12 项，同一代保留最多 128 条请求记录。按当前可见区域调度。切换目录、刷新、修改目录内容或断开时更新代号，旧结果不进入新视图。
- 每张图片至多读取 24 MiB，先尝试 JPEG 头部嵌入图。解码设置单边 16384 和 96 MiB 分配限制。视频取帧的多个 Range 共享 16 MiB 配额，最长等待 12 秒，播放票据独立。配额和解码参数不等于进程总内存上限。
- 失败显示类型占位，无可用 FFmpeg 且无缓存时提示去应用设置校验后刷新。未支持的编解码器可能无法取帧。缩略图缓存保存在独立配置的 samba-thumbs 目录，按连接、文件路径、大小和修改时间隔离，当前无磁盘总量清理策略。
- 未实测真实 NAS、慢链路、跨屏 DPI 切换、全部编解码器或峰值内存。
