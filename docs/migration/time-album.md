# 时光相册 · AL

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.8.2 → 2.0 Preview 13

1.x 源码取自 [time-album 1.8.2](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/manifest.json)。2.0 已完成独立原生迁移，对应 [time-album 2.8.0](../../plugins/time-album/app.json)，由纯 Rust 离线核心库 [dj-time-album](../../crates/time-album/src/lib.rs)、模型管理库 [dj-album-models](../../crates/album-models/src/lib.rs)、[服务控制器](../../plugins/time-album/service/mod.rs) 与 [原生 GPUI 界面](../../plugins/time-album/ui/mod.rs) 组成。

往年今日只查询当前来源的往年同月同日、未删除的图片，取最近六张，首屏预取缩略图，点击直接打开。旧人物缓存首次进入人物页时后台整理并备份。已命名、手动拆分、同图不同脸及异常向量需要保护。详见[回归与恢复](../../tests/reports/album13.md)。

**共 47 项**　有对应实现 47　部分对应 0　缺少功能 0　待核实 0　按隔离约束保留差异 0

## 来源、索引与时间轴

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AL-001 | 选择、定位及切换本地目录 | 有对应实现 | `AddLocalSource` / `SelectSource` 支持本机、挂载盘及中文路径 | 空目录、挂载路径、中文路径分别核对 | [旧A·1137](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L1137) [新UI·52](../../plugins/time-album/ui/timeline.rs#L52) |
| AL-002 | 新增、编辑、删除对象存储来源 | 有对应实现 | S3/OSS/COS/MinIO/R2/Custom 配置使用 DPAPI 加密存储于 `album-s3-profiles.dat`，按来源隔离 | 重开后配置与密钥按来源隔离 | [旧R·109](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/StorageSourceModal.tsx#L109) [新SM·46](../../plugins/time-album/ui/source_modal.rs#L46) |
| AL-003 | 连接测试、获取存储桶和错误提示 | 有对应实现 | `TestS3Connection` 支持桶级 `max-keys=1` 测试，`ListAllMyBuckets` 返回 403 时给出明确手填桶名提示 | 无列桶权限时仍有明确处理方式 | [旧R·158](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/StorageSourceModal.tsx#L158) [新S3·210](../../crates/time-album/src/s3.rs#L210) |
| AL-004 | 云相册连接、桶选择与切换 | 有对应实现 | `ConnectS3Source` 与数据库 `source_id` 严格隔离照片、人物与备份 | 切换后照片与人物不得串源 | [旧R·204](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/StorageSourceModal.tsx#L204) [新DB·33](../../crates/time-album/src/db.rs#L33) |
| AL-005 | 切换源时中止旧源后台任务 | 有对应实现 | `source_gen` 世代校验 + `cancel_job` 在切换来源时立即终止旧缩略图与后台扫描 | 旧结果返回时不覆盖新源 | [旧A·1099](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L1099) [新AC·561](../../plugins/time-album/service/actions.rs#L561) |
| AL-006 | 云端元信息、照片加载和重新扫描 | 有对应实现 | `ListObjectsV2` 分页扫描、Range `0-131071` 拉取 EXIF、`prune_missing_keys` 清理已删除对象 | 核对更新、删除与新增对象 | [旧A·272](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L272) [新AC·700](../../plugins/time-album/service/actions.rs#L700) |
| AL-007 | 本地缩略图队列与增量更新 | 有对应实现 | `RequestThumbs` 按当前页批量异步生成并缓存 JPEG 缩略图，坏图跳过不阻塞队列 | 快速切换页面后缩略图先显示 | [旧A·537](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L537) [新TH·66](../../plugins/time-album/service/thumb.rs#L66) |
| AL-008 | 读取缓存、后台检查与失联重试 | 有对应实现 | 原目录脱机时保留 SQLite 元信息与 `thumbs/` 缓存并标示离线缓存，恢复后可重扫 | 断开来源仍可看缓存，恢复后可重扫 | [旧A·1605](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L1605) [新DB·172](../../crates/time-album/src/db.rs#L172) |
| AL-009 | 按拍摄时间分组浏览与网格切换 | 有对应实现 | 右侧悬浮年、月导航，随可见照片高亮，可跨年跳转、翻页、回顶部和放映。按日显示照片 | 跨月、跨年与无 EXIF 照片可定位 | [旧T·83](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/TimelineGallery.tsx#L83) [新TL·120](../../plugins/time-album/ui/timeline.rs#L120) [实窗复验](../../tests/perf/album.py) |
| AL-010 | 往年今日横幅与时间轴定位 | 有对应实现 | `on_this_day` 查询同月同日历史年份照片并直接点开查看 | 有历史照片时可从横幅直达图片 | [旧B·21](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/OnThisDayBanner.tsx#L21) [新TL·95](../../plugins/time-album/ui/timeline.rs#L95) |
| AL-011 | 照片、人物、标签和时间段组合检索 | 有对应实现 | `query_photos` 支持关键词、人物交集、地点、颜色、标签与日期组合筛选及重置 | 多条件叠加及一键恢复全部 | [旧A·1291](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L1291) [新QR·16](../../crates/time-album/src/query.rs#L16) |
| AL-012 | 自定义日期、今年、去年与清除 | 有对应实现 | `DatePreset::{All, ThisYear, LastYear, Custom}` 覆盖起止日期边界 | 覆盖起止日期与跨年边界 | [旧A·1447](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L1447) [新TL·132](../../plugins/time-album/ui/timeline.rs#L132) |
| AL-013 | 端侧智能识别开关、颜色和智能筛选 | 有对应实现 | 主色调 10 色筛选 + 仅看截图 + `ToggleAiConsent` 开关约束 | 按颜色与截图筛选及重置 | [旧A·1343](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L1343) [新TL·150](../../plugins/time-album/ui/timeline.rs#L150) |
| AL-014 | 批量识别、后台状态与结果更新 | 有对应实现 | 需先同意授权，支持批量视觉标签更新与后台索引进度条及 Pause/Cancel | 未开通时不处理，开启后更新标签 | [旧A·708](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx#L708) [新JB·135](../../plugins/time-album/service/jobs.rs#L135) |

## 浏览、编辑与放映

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AL-015 | 原图查看、前后切换及键盘操作 | 有对应实现 | 全屏查看器支持上下张切换、异步原图加载与 `Esc` 退出 | 首尾、退回与原图分辨率加载 | [旧V·104](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoViewerModal.tsx#L104) [新VW·42](../../plugins/time-album/ui/viewer.rs#L42) |
| AL-016 | 滚轮缩放、拖移、旋转和复位 | 有对应实现 | 滚轮和按钮缩放，拖移画面，按 EXIF 自动摆正后可临时旋转 90° 并复位。源文件保持原样。 | 放大、复位及不同 Orientation 照片 | [旧V·128](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoViewerModal.tsx#L128) [新EX·23](../../crates/time-album/src/exif.rs#L23) |
| AL-017 | 拍摄时间、文件详情与 EXIF | 有对应实现 | 纯 Rust TIFF/EXIF 解析相机机型、光圈、快门、ISO、焦距、尺寸及地点 | 相机参数完整与缺失字段展示 | [旧V·437](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoViewerModal.tsx#L437) [新EX·90](../../crates/time-album/src/exif.rs#L90) |
| AL-018 | 关联、移除或新建人物 | 有对应实现 | 查看器侧栏直接关联或取消人物关联，与人物页双向同步 | 人物页与图片详情双向一致 | [旧V·239](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoViewerModal.tsx#L239) [新VW·48](../../plugins/time-album/ui/viewer.rs#L48) |
| AL-019 | 自定义标签增删与智能标签查看 | 有对应实现 | `AddCustomTag` / `RemoveCustomTag` 与智能标签展示持久化到 SQLite | 重开保留，搜索可命中 | [旧V·254](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoViewerModal.tsx#L254) [新VW·128](../../plugins/time-album/ui/viewer.rs#L128) |
| AL-020 | 从当前相册或某张照片开始放映 | 有对应实现 | 从当前筛选、某个月份或当前照片开始，在插件视区内循环放映。可暂停、切换 3/5/10 秒间隔、左右翻页及按 Esc 关闭。 | 连续翻页浏览与 `Esc` 退出 | [旧S·110](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/SlideshowModal.tsx#L110) [新VW·76](../../plugins/time-album/ui/viewer.rs#L76) |
| AL-021 | 复制图片、文件名与完整路径 | 有对应实现 | 可按原始分辨率复制图片，按 EXIF 方向摆正。支持复制文件名、本地路径或对象键 | 分别检查本地来源与 S3 来源 | [旧C·95](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoContextMenu.tsx#L95) [2.5 实现](../../plugins/time-album/ui/viewer.rs) |
| AL-022 | 资源管理器定位与重命名 | 有对应实现 | `RevealInExplorer` 定位文件，`RenamePhoto` 检查重名冲突并保护路径边界（S3 只读禁止重命名） | 冲突提示与安全校验 | [旧C·100](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoContextMenu.tsx#L100) [新AC·260](../../plugins/time-album/service/actions.rs#L260) |
| AL-023 | 删除照片和索引刷新 | 有对应实现 | `TrashPhotos` 移入回收站、`RestorePhotos` 恢复、`PurgePhotos` 仅清理本地索引（不删源磁盘） | 取消与恢复前后列表一致 | [旧C·109](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoContextMenu.tsx#L109) [新AC·285](../../plugins/time-album/service/actions.rs#L285) |

## 人物

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AL-024 | 离线人脸模型准备及状态提示 | 有对应实现 | 沿用 `dj-album-models`（SCRFD `det_500m.onnx` + ArcFace `w600k_mbf.onnx`），缺失时阻断扫描并引导至设置页 | 模型缺失、就绪状态识别 | [旧P·750](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L750) [新实现·82](../../crates/time-album/src/face.rs#L82) |
| AL-025 | 空闲扫描、避让与异常图片处理 | 有对应实现 | 同时开启智能分析和闲时扫描且模型就绪时，每 30 秒检查一次系统输入。空闲 60 秒触发增量扫描，检测到输入后在照片间让行，异常照片计数留待重试。 | 切换来源及后台暂停中止表现 | [旧P·739](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L739) [新实现·158](../../plugins/time-album/ui/mod.rs#L158) |
| AL-026 | 手动全速增量扫描 | 有对应实现 | `ScanFaces { only_missing: false }` 仅选未扫描和内容已变更的照片，五点对齐后限制小脸、弱纹理和重复框，任务结束释放会话 | 仅扫描新增照片并显示进度 | [旧P·82](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L82) [新实现·381](../../plugins/time-album/service/jobs.rs#L381) |
| AL-027 | 补扫旧版未检出面孔 | 有对应实现 | `ScanFaces { only_missing: true }` 仅重扫尚未检出人脸的图像 | 只重读符合条件照片 | [旧P·97](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L97) [新实现·185](../../crates/time-album/src/db/people.rs#L185) |
| AL-028 | 使用缓存重新分组 | 有对应实现 | `ReclusterCachedFaces` 支持手动阈值 0.30–0.80。旧来源自动分组且预先备份，同图互斥，手动归属和排除优先。单张和疑似重复分别复核 | 保留手动关联并更新自动分组 | [旧P·110](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L110) [新实现·202](../../crates/time-album/src/db/people.rs#L202) |
| AL-029 | 清空自动归类再扫描 | 有对应实现 | `ResetAndRescanFaces` 先创建备份快照再清空自动标记重新扫描 | 确认后保留手动标记并重建 | [旧P·123](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L123) [新实现·854](../../crates/time-album/src/db.rs#L854) |
| AL-030 | 旧分组备份查看 | 有对应实现 | `list_cluster_backups` 与 `RestoreClusterBackup` 按来源区分，精确快照含原 ID、特征、归属和人物档案。主动恢复前提示对后续编辑的影响 | 按来源列出摘要并恢复 | [旧P·765](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L765) [新实现·391](../../crates/time-album/src/db/people.rs#L391) |
| AL-031 | 建立、重命名和删除人物 | 有对应实现 | `CreatePerson`、`RenamePerson`、`DeletePerson` 支持生日与家庭成员标记 | 删除分组后照片仍在图库 | [旧P·178](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L178) [新PP·68](../../plugins/time-album/ui/people.rs#L68) |
| AL-032 | 合并人物与拆出新人物 | 有对应实现 | `MergePeople` 与 `SplitPersonPhotos` 在界面直接操作并迁移手动标记 | 比较前后照片集合与头像 | [旧P·300](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L300) [新PP·115](../../plugins/time-album/ui/people.rs#L115) |
| AL-033 | 批量添加照片和移除关联 | 有对应实现 | 时间线选中多张照片后批量加入人物或从查看器移除单张关联 | 批量加入与移除后保留原图 | [旧P·206](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L206) [新PP·159](../../plugins/time-album/ui/people.rs#L159) |
| AL-034 | 设置封面与人物画卷 | 有对应实现 | `SetPersonCover` 持久化 `cover_photo_id` 并展示人物专属照片画廊 | 重开保留封面与关联列表 | [旧P·202](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx#L202) [新PP·156](../../plugins/time-album/ui/people.rs#L156) |

## 智能搜索、整理和回忆

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AL-035 | 本地图像索引进度、暂停、续建及失败 | 有对应实现 | `RunVisualIndex` 按模型版本及照片变化量续建本地语义向量，支持实时更新、暂停、中止和重试。远端批量读取需手动开始 | 新增图片后可断点续建 | [旧D·150](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Discover.tsx#L150) [新实现·269](../../plugins/time-album/service/jobs.rs#L269) |
| AL-036 | 自然语言、人物、年份和画面组合搜图 | 有对应实现 | `VisualSearchText` 在本机将中文和照片编码到同一向量空间，结合已有元数据、OCR、已命名人物及年份。低相关候选可展开 | 过滤条件组合检索结果 | [旧D·187](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Discover.tsx#L187) [新实现·89](../../crates/time-album/src/semantic.rs#L89) |
| AL-037 | 拖入参考图、以图搜图和查找相似照片 | 有对应实现 | 发现页接收单张参考图拖放或文件选择，可同时限定年份和人物。查看器查相似图排除自己。关闭分析时按结构和颜色匹配。 | 两种入口均可返回相似照片 | [旧D·192](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Discover.tsx#L192) [新实现·53](../../plugins/time-album/service/search.rs#L53) |
| AL-038 | 重复照片分组及优选建议 | 有对应实现 | dHash 汉明距离 ≤ 6 与 3 秒连拍聚类，综合清晰度（Laplacian）+ 分辨率给出优选标记，仅人工移入回收站 | 不自动删除，手动移出非最佳 | [旧O·160](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Organize.tsx#L160) [新OR·14](../../plugins/time-album/ui/organize.rs#L14) |
| AL-039 | 场景归类 | 有对应实现 | 保留本地颜色与构图分组。确认后可将所选缩放图逐张发送到已配置的视觉模型，按旧版十类场景写入可筛选标签。模型和旧版本地向量算法不同，结果可能不同。 | 不同场景筛选结果一致 | [旧O·10](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Organize.tsx#L10) [新OR·50](../../plugins/time-album/ui/organize.rs#L50) |
| AL-040 | 选择多个人物查合照 | 有对应实现 | `QueryGroupPhotos` 对所选多人计算照片 ID 交集 | 只显示同时出现所有人物的照片 | [旧O·118](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Organize.tsx#L118) [新OR·69](../../plugins/time-album/ui/organize.rs#L69) |
| AL-041 | 中英文照片文字识别与检索 | 有对应实现 | 复用 Windows WinRT OCR 对相册内照片后台识别、暂停与 `SearchPhotoOcr` 原文检索 | 识别截图文字后检索命中 | [旧O·140](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Organize.tsx#L140) [新OR·100](../../plugins/time-album/ui/organize.rs#L100) |
| AL-042 | 旧照片位置信息补读及暂停 | 有对应实现 | `BackfillMissingGps` 使用 S3 Range 或本地文件头补读 GPS 坐标并离线匹配 `places.json` | 补读前后有坐标照片数量增加 | [旧M·40](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Memories.tsx#L40) [新MM·46](../../plugins/time-album/ui/memories.rs#L46) |
| AL-043 | 照片地图、定位、选择及地图加载异常 | 有对应实现 | 照片地图默认离线，可开启在线底图。地图随窗口调整，地点和地点内照片单独滚动，窄窗口上下排列 | 按地点筛选与纯离线模式检查 | [旧G·81](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoMap.tsx#L81) [2.5 实现](../../plugins/time-album/ui/map.rs) [实窗复验](../../tests/perf/album.py) |
| AL-044 | 旅行分组浏览 | 有对应实现 | 独立的旅行分组页，按 48 小时和 120 公里分组，点击旅行筛选照片 | 从旅行卡片跳转对应照片 | [旧M·52](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Memories.tsx#L52) [新MM·55](../../plugins/time-album/ui/memories.rs#L55) [实窗复验](../../tests/perf/album.py) |
| AL-045 | 家庭成员与成长时间轴 | 有对应实现 | 人物页设置家庭成员生日，按拍摄年龄聚合成长记录 | 设定生日后查看年龄分段记录 | [旧M·61](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Memories.tsx#L61) [新MM·79](../../plugins/time-album/ui/memories.rs#L79) [实窗复验](../../tests/perf/album.py) |
| AL-046 | 本地视频选取、抽帧索引、暂停续建 | 有对应实现 | `AddLocalVideo` + FFmpeg 就绪且后台空闲时自动按 0.5 fps 抽帧，融合色彩与 OCR 建立关键帧索引，可手动重新抽取 | 重选视频抽帧及断点中止 | [旧Q·66](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/VideoSearch.tsx#L66) [新VS·18](../../plugins/time-album/ui/video_search.rs#L18) |
| AL-047 | 视频画面搜索、按时间定位与播放 | 有对应实现 | `SearchVideos` 在当前来源的全部关键帧中查询标题、描述和 OCR，授权后用本地模型按画面内容检索，点选命中帧后调用窗口内 FFmpeg MJPEG + WinMM waveOut 播放器播放/暂停/跳转 | 搜索命中时间点并在窗内定位播放 | [旧Q·121](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/VideoSearch.tsx#L121) [新VS·58](../../plugins/time-album/ui/video_search.rs#L58) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/time-album/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/App.tsx) |
| 旧B | [plugins/time-album/src/components/OnThisDayBanner.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/OnThisDayBanner.tsx) |
| 旧C | [plugins/time-album/src/components/PhotoContextMenu.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoContextMenu.tsx) |
| 旧D | [plugins/time-album/src/components/Discover.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Discover.tsx) |
| 旧G | [plugins/time-album/src/components/PhotoMap.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoMap.tsx) |
| 旧M | [plugins/time-album/src/components/Memories.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Memories.tsx) |
| 旧O | [plugins/time-album/src/components/Organize.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/Organize.tsx) |
| 旧P | [plugins/time-album/src/components/PeopleView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PeopleView.tsx) |
| 旧Q | [plugins/time-album/src/components/VideoSearch.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/VideoSearch.tsx) |
| 旧R | [plugins/time-album/src/components/StorageSourceModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/StorageSourceModal.tsx) |
| 旧S | [plugins/time-album/src/components/SlideshowModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/SlideshowModal.tsx) |
| 旧T | [plugins/time-album/src/components/TimelineGallery.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/TimelineGallery.tsx) |
| 旧V | [plugins/time-album/src/components/PhotoViewerModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/time-album/src/components/PhotoViewerModal.tsx) |
| 新AC | [plugins/time-album/service/actions.rs](../../plugins/time-album/service/actions.rs) |
| 新DB | [crates/time-album/src/db.rs](../../crates/time-album/src/db.rs) |
| 新DS | [plugins/time-album/ui/discover.rs](../../plugins/time-album/ui/discover.rs) |
| 新EX | [crates/time-album/src/exif.rs](../../crates/time-album/src/exif.rs) |
| 新FC | [crates/time-album/src/face.rs](../../crates/time-album/src/face.rs) |
| 新FP | [crates/time-album/src/fingerprint.rs](../../crates/time-album/src/fingerprint.rs) |
| 新JB | [plugins/time-album/service/jobs.rs](../../plugins/time-album/service/jobs.rs) |
| 新MM | [plugins/time-album/ui/memories.rs](../../plugins/time-album/ui/memories.rs) |
| 新OR | [plugins/time-album/ui/organize.rs](../../plugins/time-album/ui/organize.rs) |
| 新PP | [plugins/time-album/ui/people.rs](../../plugins/time-album/ui/people.rs) |
| 新QR | [crates/time-album/src/query.rs](../../crates/time-album/src/query.rs) |
| 新S3 | [crates/time-album/src/s3.rs](../../crates/time-album/src/s3.rs) |
| 新SM | [plugins/time-album/ui/source_modal.rs](../../plugins/time-album/ui/source_modal.rs) |
| 新TH | [plugins/time-album/service/thumb.rs](../../plugins/time-album/service/thumb.rs) |
| 新TL | [plugins/time-album/ui/timeline.rs](../../plugins/time-album/ui/timeline.rs) |
| 新UI | [plugins/time-album/ui/mod.rs](../../plugins/time-album/ui/mod.rs) |
| 新VS | [plugins/time-album/ui/video_search.rs](../../plugins/time-album/ui/video_search.rs) |
| 新VW | [plugins/time-album/ui/viewer.rs](../../plugins/time-album/ui/viewer.rs) |

## R4 专项复验

旧版“有对应实现”的检查只覆盖索引操作和已有关键词命中，不能证明本地模型按画面工作，也不能用检测框数衡量人物数。R4 将无语义提示的文件名、真实模型及首图核对列为验收条件。参见 [R4 测试记录](../../tests/reports/S14-R4.md)。人脸测试分别统计检测数、分组成员、手动归属和需复核分组。合成旧库只检验迁移正确性，不计入真实识别准确率。
