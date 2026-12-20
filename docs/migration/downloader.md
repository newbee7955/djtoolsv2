# 视频下载器 · DL

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

1.x 源码取自 [video-downloader 1.0.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/manifest.json)。随宿主内置 1.0.1。声明的能力包括 `network.request`、`download.enqueue`、`media.merge`、`browser.login`。

2.0 已完成独立迁移，对应独立原生插件 [video-downloader 2.7.0](../../plugins/video-downloader/app.json)（API 3，`dj-plugin-service` `--features downloader` + `view.dll` `--features downloader`），核心解析与策略位于 [dj-video-downloader](../../crates/video-downloader/src/lib.rs)，IPC 契约位于 [studio/downloader](../../crates/studio/src/downloader.rs)。遵循 2.0 架构规范，不含 Electron/WebView2 内嵌浏览器。

目录名 downloader 对应清单 ID video-downloader。相同链接在视频分析器中属于不同操作。

**共 13 项**　有对应实现 12　部分对应 1　缺少功能 0　待核实 0　按隔离约束保留差异 0

源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。

## 功能明细

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| DL-001 | 平台切换与下载任务进度面板 | 有对应实现 | 原生 GPUI 平台切换、队列状态条、重试/取消/清理、打开下载目录 | 切换平台并核对任务进度、关闭确认与失败提示 | [旧A·21](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/App.tsx#L21) [新U·190](../../plugins/video-downloader/ui/mod.rs#L190) |
| DL-002 | 抖音授权与状态检查 | 部分对应 | 系统浏览器登录后仍需本人手动配置会话。保留本地 DPAPI、有效性检查和清除授权。没有嵌入浏览器或自动读取其他程序的登录信息。 | 保存 Cookie、验证过期与清除授权状态，确认离线探针无网络请求 | [旧D·45](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx#L45) [新S·81](../../plugins/video-downloader/service/mod.rs#L81) |
| DL-003 | 抖音单作品、合集和专题解析 | 有对应实现 | 桌面/移动端接口、HTML 备选提取与 30 分钟缓存 `ttwid` 完整迁至 Rust | 使用获授权样例核对作品、合集、专题标题、作者、时长与清晰度 | [旧D·82](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx#L82) [新C·1](../../crates/video-downloader/src/douyin.rs#L1) |
| DL-004 | 解析作品逐项选择与全选 | 有对应实现 | 逐项勾选、全选/反选与队列按勾选集合入队 | 反选后入队，确认任务仅含勾选作品 | [旧D·106](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx#L106) [新UD·124](../../plugins/video-downloader/ui/douyin.rs#L124) |
| DL-005 | 每项清晰度选择与加入下载 | 有对应实现 | 每条作品独立切换可用清晰度档位后入队 | 核对所选清晰度链接、输出文件名防冲突与任务数 | [旧D·120](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx#L120) [新UD·157](../../plugins/video-downloader/ui/douyin.rs#L157) |
| DL-006 | 按创作者查找与结果预览 | 有对应实现 | 搜索抖音创作者列表并展示账号、抖音号、粉丝数与作品数 | 同名作者按账号与作品数区分后载入主页 | [旧D·173](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx#L173) [新UD·23](../../plugins/video-downloader/ui/douyin.rs#L23) |
| DL-007 | 作者主页分页加载 | 有对应实现 | 按游标分页加载并去重累计作者作品列表 | 连续滚动接近底部，核对顺序、去重、失败重试和到底提示 | [旧D·200](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx#L200) [新S·190](../../plugins/video-downloader/service/mod.rs#L190) |
| DL-008 | 主页作品批选、清晰度与下载 | 有对应实现 | 主页作品批选、逐项清晰度选择与批量加入并发下载队列 | 混合清晰度选择后入队，核对输出文件 | [旧D·128](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx#L128) [新UD·38](../../plugins/video-downloader/ui/douyin.rs#L38) |
| DL-009 | B 站视频地址解析与回车触发 | 有对应实现 | 支持链接、`b23.tv` 短链、BV/av 号解析及输入框回车触发 | 正常及失效地址分别给出选集结果和错误提示 | [旧B·35](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/bilibili/BilibiliTab.tsx#L35) [新CB·1](../../crates/video-downloader/src/bilibili.rs#L1) |
| DL-010 | 多 P 选集、全选与取消 | 有对应实现 | 多分集勾选、全选、取消全选并保留分集编号命名 | 选中指定分集下载，确认输出文件一致 | [旧B·77](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/bilibili/BilibiliTab.tsx#L77) [新UB·1](../../plugins/video-downloader/ui/bilibili.rs#L1) |
| DL-011 | 分辨率选择与批量下载 | 有对应实现 | 画质档位选择、可用流回退与 3 并发工作池批量下载 | 检查可用清晰度档位与批量任务输出 | [旧B·89](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/bilibili/BilibiliTab.tsx#L89) [新Q·1](../../plugins/video-downloader/service/queue.rs#L1) |
| DL-012 | FFmpeg 可用时混流及不可用时单流降级 | 有对应实现 | 复用共享 `verified_ffmpeg` 校验执行 DASH 音视频 `-c copy` 混流，无 FFmpeg 时降级 DURL 单流 | 分别验证带音轨混流输出和缺失 FFmpeg 提示/降级路径 | [旧B·22](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/bilibili/BilibiliTab.tsx#L22) [新Q·150](../../plugins/video-downloader/service/queue.rs#L150) |
| DL-013 | 进度百分比、状态与失败原因 | 有对应实现 | 独立 task_id 流式进度推送、速度、字节数、错误原因、取消与重试 | 并发任务互相独立，失败原因可读且可单独重试 | [旧P·31](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/shared/DownloadProgressPanel.tsx#L31) [新UP·1](../../plugins/video-downloader/ui/progress.rs#L1) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/downloader/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/App.tsx) |
| 旧B | [plugins/downloader/src/platforms/bilibili/BilibiliTab.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/bilibili/BilibiliTab.tsx) |
| 旧D | [plugins/downloader/src/platforms/douyin/DouyinTab.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/platforms/douyin/DouyinTab.tsx) |
| 旧P | [plugins/downloader/src/shared/DownloadProgressPanel.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/downloader/src/shared/DownloadProgressPanel.tsx) |
| 新C | [crates/video-downloader/src/douyin.rs](../../crates/video-downloader/src/douyin.rs) |
| 新CB | [crates/video-downloader/src/bilibili.rs](../../crates/video-downloader/src/bilibili.rs) |
| 新S | [plugins/video-downloader/service/mod.rs](../../plugins/video-downloader/service/mod.rs) |
| 新Q | [plugins/video-downloader/service/queue.rs](../../plugins/video-downloader/service/queue.rs) |
| 新U | [plugins/video-downloader/ui/mod.rs](../../plugins/video-downloader/ui/mod.rs) |
| 新UD | [plugins/video-downloader/ui/douyin.rs](../../plugins/video-downloader/ui/douyin.rs) |
| 新UB | [plugins/video-downloader/ui/bilibili.rs](../../plugins/video-downloader/ui/bilibili.rs) |
| 新UP | [plugins/video-downloader/ui/progress.rs](../../plugins/video-downloader/ui/progress.rs) |
