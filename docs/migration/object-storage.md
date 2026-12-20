# 对象存储管理 · OS

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)

豆角功能迁移核对 · 1.x 1.7.1 → 2.x Preview 13 · 对象存储管理 2.8.0

1.x 源码取自 [object-storage 1.0.5](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/manifest.json)。随宿主内置 1.0.5。声明的能力包括 `download.enqueue`、`object.storage`。

独立插件使用 [API 3 清单](../../plugins/object-storage/app.json)、[Studio 协议](../../crates/studio/src/storage.rs) 和公共 Kit。宿主不持有凭据，也不加载 S3 或媒体逻辑。详见[验证与限制](../../tests/reports/storage13.md)。

多厂商对象存储管理与时光相册中的云相册是不同入口。相同底层服务在两处分别核对。

**共 20 项**　已接入 20 项。已接入表示存在实现和操作入口，实测范围见验证报告。

旧版链接保留原核对行号。新实现采用相对链接。复验要点同时适用于新解压包与升级配置。

## 连接和浏览

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| OS-001 | S3、MinIO、OSS、COS、R2 连接模板 | 已接入 | AWS S3、MinIO、阿里云 OSS、腾讯云 COS、Cloudflare R2 和自定义。R2 需填写账号端点，厂商实际兼容性待验证。 | 逐项核对默认服务地址与参数 | [旧P·83](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx#L83) [旧P·209](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx#L209)  [新](../../plugins/object-storage/ui/mod.rs) |
| OS-002 | 新增、编辑、切换、删除连接 | 已接入 | 按配置用 dj-profile vault 加密保存。切换、编辑或移除时清空旧视图。更换端点或 TLS 必须重填凭据。 | 重开后核对保留项和敏感字段 | [旧P·55](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx#L55) [旧P·116](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx#L116)  [新](../../plugins/object-storage/service/mod.rs) |
| OS-003 | 路径样式、SSL 和 CDN 域名 | 已接入 | 支持路径及虚拟主机样式、HTTPS、内网 HTTP 与 CDN 路径前缀。公网拒绝明文连接。 | 分别核对连接与外链构造 | [旧P·348](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx#L348) [旧P·368](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx#L368)  [新](../../plugins/object-storage/service/s3.rs) |
| OS-004 | 测试连接与列出存储桶 | 已接入 | 草稿测试与持久化分开。限定桶直列该桶，未指定时列桶，可筛选。 | 失败不污染原配置，限定桶仍可访问 | [旧P·96](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx#L96) [旧A·132](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L132)  [新](../../plugins/object-storage/service/s3.rs) |
| OS-005 | 对象列表、前缀目录、面包屑与返回上层 | 已接入 | 按前缀列目录，支持面包屑、上层和滚动续载。逐批请求并保留已加载条目，切换桶或前缀后作废旧游标。 | 跨桶切换后不显示上一桶内容 | [旧A·155](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L155) [旧A·194](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L194)  [新](../../plugins/object-storage/ui/browser.rs) |
| OS-006 | 列表、网格与缩略图 | 已接入 | 列表和网格共用选区。每页 24 项，手动加载本页小图，原图上限 4 MiB。 | 切换视图核对选中项和缩略图 | [旧A·523](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L523) [旧A·641](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L641)  [新](../../plugins/object-storage/ui/browser.rs) |
| OS-007 | 名称、大小、时间排序 | 已接入 | 按名称、大小或修改时间在已载入项中排序。目录始终置前，再次点击反向。 | 逐项升降序并验证目录位置 | [旧A·727](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L727) [旧A·747](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L747)  [新](../../plugins/object-storage/ui/browser.rs) |
| OS-008 | 多选、全选和容量统计 | 已接入 | 多选与已载入全选，显示已载入和选中容量。目录本身按 0 字节计，不递归访问子项。 | 选择变化后核对数量与字节汇总 | [旧A·232](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L232) [旧A·878](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L878)  [新](../../plugins/object-storage/ui/browser.rs) |

## 对象操作

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| OS-009 | 选择文件、拖入与上传准备 | 已接入 | 文件对话框或批量拖入。显示目标桶与前缀，允许移除，切换目录清空待上传列表。 | 目录切换后核对目标前缀 | [旧A·514](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L514) [旧U·37](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/UploadModal.tsx#L37)  [新](../../plugins/object-storage/ui/browser.rs) |
| OS-010 | 批量上传、单项进度与清理 | 已接入 | 按批次串行执行，8 MiB 分块，记录已确认字节、失败与取消状态。正常结束刷新，取消时提示手动核对。 | 检查部分失败、成功刷新与队列清理 | [旧U·66](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/UploadModal.tsx#L66) [旧U·107](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/UploadModal.tsx#L107)  [新](../../plugins/object-storage/service/transfer.rs) |
| OS-011 | 新建文件夹 | 已接入 | 在当前前缀写入空目录标记，检查非法名称与重名。 | 重名与非法名称均有反馈 | [旧A·514](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L514) [旧N·22](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/NewFolderModal.tsx#L22)  [新](../../plugins/object-storage/service/transfer.rs) |
| OS-012 | 重命名对象 | 已接入 | 复制后检查响应和目标大小，再按原 ETag 条件删除原键。复制失败保留原对象，不做递归目录改名。 | 检查新旧键和内容，失败保留原对象 | [旧A·695](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L695) [旧R·25](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/RenameModal.tsx#L25)  [新](../../plugins/object-storage/service/transfer.rs) |
| OS-013 | 下载文件 | 已接入 | 单项及批量下载由插件任务队列管理。流式写入同目录临时文件，校验大小后无覆盖发布。 | 核对任务记录与下载内容 | [旧A·252](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L252) [旧A·678](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L678)  [新](../../plugins/object-storage/service/transfer.rs) |
| OS-014 | 单项及批量删除 | 已接入 | 单项或批量确认后删除文件及空目录，逐项保留结果，不递归删除非空目录。 | 取消时无副作用，失败项仍可定位 | [旧A·264](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L264) [旧A·280](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx#L280)  [新](../../plugins/object-storage/service/transfer.rs) |
| OS-015 | 限时预签名链接及复制 | 已接入 | 1 秒至 7 天的 SigV4 GET 链接。由控制器直接复制，签名 URL 不经过视图。 | 到期不可继续访问，重建后可用 | [旧S·33](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ShareModal.tsx#L33) [旧S·96](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ShareModal.tsx#L96)  [新](../../plugins/object-storage/service/s3.rs) |
| OS-016 | 公共或 CDN 直链 | 已接入 | 优先 CDN，否则按实际桶样式构造公开地址。对象键按 UTF-8 编码，访问仍需公开权限。 | 核对自定义域名及中文对象键 | [旧S·131](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ShareModal.tsx#L131) [旧S·53](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ShareModal.tsx#L53)  [新](../../plugins/object-storage/service/s3.rs) |

## 在线预览

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| OS-017 | 图片预览、缩放、旋转和复位 | 已接入 | 按方向解码并限制像素，缩放、旋转及重新读取复位，原文件不变。 | 核对分辨率与视图重置 | [旧V·78](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L78) [旧V·144](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L144)  [新](../../plugins/object-storage/service/media.rs) |
| OS-018 | 媒体预览、视频倍速与不支持格式降级 | 已接入 | 媒体缓存到临时文件后通过 Windows MCI 播放、暂停、跳转及调速。系统解码器或倍速不支持时可下载。 | 播放失败仍可下载 | [旧V·184](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L184) [旧V·302](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L302)  [新](../../plugins/object-storage/service/media.rs) |
| OS-019 | 文本、代码预览与复制 | 已接入 | UTF-8 文本及代码预览，上限 512 KiB，支持复制全文。 | 多行文本与复制内容一致 | [旧V·112](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L112) [旧V·201](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L201)  [新](../../plugins/object-storage/ui/browser.rs) |
| OS-020 | 临时链接、下载与元信息 | 已接入 | 预览提供限时链接、直链、下载、类型、字节数及时间，媒体成功打开后可查看时长。 | 核对类型、时间、大小和时长 | [旧V·217](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L217) [旧V·365](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx#L365)  [新](../../plugins/object-storage/ui/browser.rs) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/object-storage/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/App.tsx) |
| 旧N | [plugins/object-storage/src/components/NewFolderModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/NewFolderModal.tsx) |
| 旧P | [plugins/object-storage/src/components/ProfileModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ProfileModal.tsx) |
| 旧R | [plugins/object-storage/src/components/RenameModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/RenameModal.tsx) |
| 旧S | [plugins/object-storage/src/components/ShareModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/ShareModal.tsx) |
| 旧U | [plugins/object-storage/src/components/UploadModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/UploadModal.tsx) |
| 旧V | [plugins/object-storage/src/components/PreviewModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/object-storage/src/components/PreviewModal.tsx) |
