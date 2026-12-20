# 屏幕录制与 GIF · REC

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.x Preview 13.1

1.x 源码取自 [screen-recorder 1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/manifest.json)。不在随包内置清单中。声明的能力包括 `screen.record`、`workspace`。

2.8.2 的[主界面](../../plugins/screen-recorder/ui/mod.rs)使用 API 3 共享组件。[录制控制器](../../plugins/screen-recorder/service/mod.rs)负责选区、浮栏、音视频处理及退出清理。[测试记录](../../tests/reports/recorder13.md)区分合成验证和设备复验。

独立录制控制、区域选择和录后处理为同一个插件的不同阶段。

## 2.8.2 工作台复验

- 顶部固定录制操作和当前范围、格式、帧率、声音摘要。选择显示器时核对按钮由「框选后录制」切换为「开始录制」。录制中应显示计时、「停止并保存」和「取消」。取消需要确认。
- 宽窗左侧设置画面，右侧设置声音与保存位置。缩窄后按顺序纵向滚动，检查长目录、设备名称、深浅主题、不同 DPI 下的换行和控件可达性。切换 GIF 时用最大宽度选项替换声音设置，切回 MP4 后保留原音频选项。
- 未配置 FFmpeg 时核对录制入口禁用，直接显示设置和重新检测。配置完成后展开「检测详情」查看组件核验摘要、显示器和麦克风数量。保存后核对成品路径、大小、打开和定位。

**共 16 项**　已实现 16，真实设备与双屏操作待复验

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。“已实现”表示已有入口与对应执行路径，不代表设备场景全部实测。

## 功能明细

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| REC-001 | 环境探测、录制支持及重新检测 | 已实现 | 配置组件校验、显示器及输入设备枚举，缺失可跳转设置重新检测 | 依赖缺失时明确提示，恢复后可重检 | [旧A·56](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L56) [旧H·365](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/screen-recording-service.ts#L365) [新](../../plugins/screen-recorder/service/mod.rs) |
| REC-002 | 启动及返回窗口时同步录制状态 | 已实现 | 仅活动任务轮询，回到标签保持计时与静音状态 | 切出应用再返回，计时和控制项不重置 | [旧A·73](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L73) [旧A·89](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L89) [新](../../plugins/screen-recorder/ui/mod.rs) |
| REC-003 | 区域录制和当前屏幕录制 | 已实现 | 指定活动显示器或跨屏框选，物理坐标裁剪，Esc 或右键取消 | 多屏、不同缩放和取消选区 | [旧A·245](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L245) [旧H·413](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/screen-recording-service.ts#L413) [新](../../plugins/screen-recorder/service/overlay.rs) |
| REC-004 | MP4 与 GIF 输出模式 | 已实现 | MP4 与无声 GIF，可选最大宽度 640、960、1280、1920 | 切换后音频选项按模式约束 | [旧A·257](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L257) [旧A·273](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L273) [新](../../plugins/screen-recorder/service/encode.rs) |
| REC-005 | 录制系统声音 | 已实现 | 默认播放设备 WASAPI 回环，默认关闭 | 有声样本对照音轨与时长 | [旧A·284](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L284) [旧O·570](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L570) [新](../../plugins/screen-recorder/service/audio.rs) |
| REC-006 | 麦克风选择、授权失败与静音 | 已实现 | 选择默认或指定麦克风，可静音，设备失败给出权限提示 | 拒绝授权或中途静音时状态同步 | [旧A·294](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L294) [旧O·585](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L585) [新](../../plugins/screen-recorder/service/audio.rs) |
| REC-007 | 混合音轨和悬浮栏音频控制 | 已实现 | 双轨按时间轴写入，停止时重采样并混为 AAC，两端可分别静音 | 回放核对同步及静音片段 | [旧O·598](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L598) [旧O·631](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L631) [新](../../plugins/screen-recorder/service/encode.rs) |
| REC-008 | 帧率、时间上限、指针可见性 | 已实现 | 按格式选帧率和秒数，可留空不限时，支持鼠标开关 | 检查实际帧率、到时结束和光标 | [旧A·302](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L302) [旧A·308](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L308) [新](../../plugins/screen-recorder/service/encode.rs) |
| REC-009 | 输出目录选择 | 已实现 | 默认保存到下载目录下的录屏文件夹，允许选择其他本地文件夹 | 更换后核对新生成文件位置 | [旧A·209](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L209) [旧A·313](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L313) [新](../../plugins/screen-recorder/service/mod.rs) |
| REC-010 | 开始录制与重复启动限制 | 已实现 | 按钮启动，录制及保存期间拒绝第二任务 | 已有录制时不能重复占用 | [旧A·144](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L144) [旧H·64](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/screen-recording-service.ts#L64) [新](../../plugins/screen-recorder/service/mod.rs) |
| REC-011 | 可拖动悬浮控制栏、计时与折叠 | 已实现 | 可拖动折叠，精简模式保留可见计时和停止、取消入口 | 移动控制条后停止入口可达 | [旧O·82](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L82) [旧O·525](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L525) [新](../../plugins/screen-recorder/service/overlay.rs) |
| REC-012 | 透明画板、指针模式、画笔和颜色 | 已实现 | 独立透明层，指针穿透、画笔、荧光笔、矩形、箭头、五色三档粗细 | 核对操作穿透与输出批注 | [旧O·447](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L447) [旧O·477](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L477) [新](../../plugins/screen-recorder/service/overlay.rs) |
| REC-013 | 批注撤销、清屏和快捷键 | 已实现 | 撤销、清屏、画板焦点下 Ctrl + Z，Esc 收起工具 | 只移除批注，录制继续 | [旧O·486](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L486) [旧O·748](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts#L748) [新](../../plugins/screen-recorder/service/overlay.rs) |
| REC-014 | 从工作台或悬浮栏停止保存 | 已实现 | 两处可停止，显示真实处理时长，成功后无覆盖发布 | 核对可播放文件与完成提示 | [旧A·173](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L173) [旧H·205](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/screen-recording-service.ts#L205) [新](../../plugins/screen-recorder/service/mod.rs) |
| REC-015 | 取消录制及退出清理 | 已实现 | 确认放弃、退出取消，工作目录随任务释放，子进程纳入 Job | 临时文件清理，不删除已有输出 | [旧A·196](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L196) [旧H·326](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/screen-recording-service.ts#L326) [新](../../plugins/screen-recorder/service/mod.rs) |
| REC-016 | 打开成品及所在目录 | 已实现 | 仅打开或定位本次输出，检查文件时间及长度 | 仅定位当前任务产生的文件 | [旧A·357](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx#L357) [旧H·388](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/screen-recording-service.ts#L388) [新](../../plugins/screen-recorder/service/mod.rs) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/screen-recorder/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/screen-recorder/src/App.tsx) |
| 旧H | [apps/host/src/main/services/screen-recording-service.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/screen-recording-service.ts) |
| 旧O | [apps/host/src/main/services/recording-overlay-manager.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/recording-overlay-manager.ts) |
