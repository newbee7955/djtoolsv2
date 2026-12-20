# Preview 13 · AI 视频分析 2.8.0

[31 项迁移表](../../docs/migration/video-analyzer.md) · [协议](../../crates/studio/src/analyzer.rs) · [界面](../../plugins/video-analyzer/ui/mod.rs) · [控制器测试](../../plugins/video-analyzer/service/tests.rs)

## 已运行的范围

Windows x64 Release 过滤测试共 9 项通过。构建机日志为 `build/anatest13c.log`。全部使用临时配置和合成素材。模型请求仅发往测试进程的回环监听器。下载公开测试权重后按固定摘要校验；没有启动 1.x、登录真实账户或操作用户文档。

| 用例 | 迁移项与实际断言 |
| --- | --- |
| queues_profile_and_rejection | VA-001、006、007、014、020。重复、缺失与本地来源筛选，拒绝非法预算、错误组件及未就绪保存，偏好可重开，移除不删源。 |
| bili_season_selection | VA-002、003、005。三类合集地址，非法档位拒绝，指定清晰度及备用清晰度。 |
| selection_and_subtitle_boundaries | VA-011、016。毫秒、换行、反向区间、无效文本，2 至 500 项抽稀首尾。 |
| synthetic_video | VA-005、011、013 至 017、022。合成 4 秒 MKV 内嵌中文字幕，8 帧预算、有效拼图、截去后半段后拒绝。 |
| signed_visual_fixture | VA-008、015。固定摘要 SqueezeNet 离线导入，系统 ONNX 对合成图执行两次分类，维度 1000，归一化向量点积超过 0.999。 |
| synthetic_speech | VA-007、009、010、012、015。官方 ZIP 和 Tiny 模型离线导入，合成英文音轨无字幕，实际执行 Whisper.cpp，识别出三段，SRT 落盘，静态背景只保留首尾。 |
| no_network_without_approval_and_chat_isolation | VA-019、022、023、025、029。仅保留本地、缺模型拒绝、停止标志检查、两项会话隔离与清空保留报告。 |
| binding_retry_and_scoped_follow_up | VA-019、020、023、024、028。过期绑定拒绝，回环假模型首次 400 后关闭流式重试；带图首版和不带图的追问，后者包含报告和问题且无单次提示。 |
| stream_and_json_and_split_credentials | VA-023 至 025。内存 SSE 分离正文和推理字段，普通 JSON 回退，跨包回显密钥拦截，缺少结束事件拒绝。 |

## 计时和资源采样

分别新启用例进程各三次，单次运行一个过滤测试，包含临时目录与测试框架。下表耗时用测试内部 `Instant` 计量。每约 15 ms 读取测试进程的 `PeakWorkingSet64` 与 `TotalProcessorTime`，记录进程退出前观察到的最大值。CPU 和工作集不包含 FFmpeg、Whisper 子进程、GPUI 或宿主。内存与 CPU 的采样边界比内部计时宽，同时还存在其他编译负载。不得据此推算整机峰值或相对 1.x 的提升。

| 场景 | 任务耗时 ms，三次 | 采样工作集峰值 B，三次 | 采样 CPU ms，三次 |
| --- | --- | --- | --- |
| 320×180、12 fps、4 秒、8 帧预算，从预处理入口到返回结果 | 494 / 465 / 563 | 15634432 / 15683584 / 15728640 | 234.375 / 250 / 218.75 |
| 已安装的 SqueezeNet，校验、创建会话和两次合成推理 | 57 / 55 / 60 | 45809664 / 45260800 / 45879296 | 234.375 / 187.5 / 234.375 |
| 约 9 秒英文语音与静态视频，含抽帧、转写、拼图和保存 | 2163 / 2230 / 2174 | 24334336 / 24309760 / 24268800 | 578.125 / 640.625 / 578.125 |

资源边界由实现约束。每个窗口同时只运行一个处理批次，单帧解码和单张分镜合成后释放，视图只传当前任务详情和本机路径。仅任务期间约 350 ms 轮询，关闭插件或静置时不常驻模型会话。远程 HTTP 的同步读取可能等待超时，停止后不再接受追加正文。最大队列 128，视频最长 24 小时，预览字幕 512 KiB，发送最多八张分镜。磁盘保留完整字幕、候选帧、打分及时间表，清理队列不释放这些磁盘结果。只有临时预览路径会随任务移除而失效。

## 在构建机复现

从 desktop-v2 进入项目既有的 Rust 和 MSVC 构建环境。使用可信的本地 FFmpeg。以下四个公开夹具不随包分发，分别保存至 build，测试读取时再次验证摘要。模型归一化见 [ONNX 模型说明](https://github.com/onnx/models/tree/main/validated/vision/classification/squeezenet)。

| 相对 build 的路径 | 来源 |
| --- | --- |
| media-tools/ffmpeg.exe | 测试机预备的 x64 FFmpeg |
| analyzer-squeezenet13.onnx | [官方模型](https://media.githubusercontent.com/media/onnx/models/main/validated/vision/classification/squeezenet/model/squeezenet1.1-7.onnx)，[摘要](https://raw.githubusercontent.com/onnx/models/main/validated/vision/classification/squeezenet/model/squeezenet1.1-7.onnx) |
| analyzer-whisper13.zip | [Whisper.cpp v1.9.1 x64](https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.1/whisper-bin-x64.zip) |
| analyzer-tiny13.bin | [ggml-tiny-q5_1.bin](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny-q5_1.bin) |

```powershell
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Speech
$voice=[System.Speech.Synthesis.SpeechSynthesizer]::new()
try{$voice.SelectVoiceByHints([System.Speech.Synthesis.VoiceGender]::NotSet,[System.Speech.Synthesis.VoiceAge]::NotSet,0,[System.Globalization.CultureInfo]::GetCultureInfo('en-US'));$voice.SetOutputToWaveFile((Join-Path (Get-Location) 'build/analyzer-speech13.wav'));$voice.Speak('Welcome to the video analysis test. One, two, three. The quick brown fox jumps over the lazy dog.')} finally {$voice.Dispose()};Get-Item build/analyzer-speech13.wav | Select-Object Name,Length
$ErrorActionPreference='Stop'
$env:DJ_ANALYZER_FIXTURE_FFMPEG=(Resolve-Path build/media-tools/ffmpeg.exe).Path
$env:DJ_ANALYZER_FIXTURE_MODEL=(Resolve-Path build/analyzer-squeezenet13.onnx).Path
$env:DJ_ANALYZER_SPEECH_DIR=(Resolve-Path build).Path
$env:APPDATA=$env:LOCALAPPDATA=(New-Item -Force -Type Directory build/analyzer-fixture-profile13).FullName

cargo test --locked --release -p dj-plugin-service --lib --no-default-features --features analyzer analyzer -- --include-ignored --nocapture
```

单独测量时将下方第一行替换成本次编译输出的测试程序绝对路径，沿用上文环境变量。

```powershell
$exe=(Resolve-Path target/release/build/dj-plugin-service/2a6f2720ea18ce5e/out/dj_plugin_service-2a6f2720ea18ce5e.exe).Path
foreach ($test in @('synthetic_video','signed_visual_fixture','synthetic_speech')){
 foreach($i in 1..3){
  $out="build/analyzer13-$test-$i"
  $p=Start-Process -FilePath $exe -WindowStyle Hidden -ArgumentList @("studio::analyzer_svc::tests::$test","--exact","--ignored","--nocapture") -RedirectStandardError "$out.err" -RedirectStandardOutput "$out.log" -PassThru
  $peak=0;$cpu=0
  while(!$p.HasExited){$p.Refresh();$peak=[Math]::Max([long]$peak,[long]$p.PeakWorkingSet64);$cpu=[Math]::Max([double]$cpu,[double]$p.TotalProcessorTime.TotalMilliseconds);Start-Sleep -Milliseconds 15}
  $p.WaitForExit()
  "$test $i code=$($p.ExitCode) sampledPeakBytes=$peak sampledCpuMs=$cpu"
  Get-Content "$out.err" -First 1
  if ($p.ExitCode -ne 0) {Get-Content "$out.log" -Tail 12;break}
 }
}
```

## 仍需复验

- VA-001 至 006。用获授权的在线素材验证 BV、短链、合集、抖音授权与带宽中断重试，比较多 P 实际顺序。已做离线解析分支和文件测试，未访问平台。
- VA-007 至 018、031。插件内下载和续传、模型损坏恢复、缺少 VC++ 的设备、FFmpeg Whisper 滤镜回退、中日韩及自动识别、真实 OCR 文字变化、长视频和只读磁盘未实测。系统 OCR 与外部 FFmpeg 的构建选项因设备而异。
- VA-018 至 030。真实窗口的键鼠缩放、输入法、切换主题、独立窗口、拖放与剪贴板，实际同批确认和拒绝、长上下文、实时取消、付费模型限流、知识库收录回执仍需真机确认。知识库使用受保护的 Proposal 链接，用户在知识库确认后才会入库。
- 本报告的性能数据只覆盖 2.x 合成任务。未在相同机器和输入上运行 1.x 对照，未给出加速百分比。
