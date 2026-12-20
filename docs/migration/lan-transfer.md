# 局域网快传 · LAN

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

1.x 源码取自 [lan-transfer 1.1.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/manifest.json)。随宿主内置 1.1.0。声明的能力包括 `lan.transfer`。

2.0 已接入[独立插件](../../plugins/lan-transfer/app.json)、[原生窗口](../../plugins/lan-transfer/ui/mod.rs)、[手机页面](../../plugins/lan-transfer/service/mobile.html)及[回环测试](../../plugins/lan-transfer/service/tests.rs)。启停、复制、选文件、发送和撤销复用 [公共工具栏按钮](../../runtime/ui/src/kit.rs)，窄窗检查换行、禁用和危险状态。默认关闭服务。HTTP 明文传输，仅在可信网络中启用。

本机验收使用合成文件，仅绑定 127.0.0.1。两项回环测试覆盖手动和票据配对、换码、在线设备、双向多行消息、下载与撤销、非法文件名、同名保留、删除、大小与并发限制、传输中断清理和服务关闭。测试需使用应用允许的临时目录，例如 Windows 用户目录下的 AppData/Local/Temp。受保护的 AppData/Local/Packages 临时目录会被路径检查拒绝。

**共 14 项**　有对应实现 14　部分对应 0　缺少功能 0　待核实 0　按隔离约束保留差异 0

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 功能明细

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| LAN-001 | 服务启停与网卡选择 | 有对应实现 | 仅监听所选私网 IPv4、链路本地地址或本机回环，切换时断开并撤销共享 | 切换网卡后检查新地址与停止后的可达性 | [旧A·130](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L130) [旧A·145](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L145) [新](../../plugins/lan-transfer/service/mod.rs#L281) |
| LAN-002 | 连接二维码、放大与复制访问地址 | 有对应实现 | 访问地址不含票据，二维码可点击放大 | 解码与当前服务地址比对 | [旧A·379](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L379) [旧A·406](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L406) [新](../../plugins/lan-transfer/service/mod.rs#L44) |
| LAN-003 | 一次性配对码、复制与撤销换码 | 有对应实现 | 6 位一次性 PIN，5 分钟内有效，手动换码撤销全部会话 | 旧连接和旧码失效，新码能建立会话 | [旧A·153](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L153) [旧A·439](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L439) [新](../../plugins/lan-transfer/service/mod.rs#L288) |
| LAN-004 | 扫码直接配对开关 | 有对应实现 | 扫码配对用 URL 片段传递一次性票据，开关复用应用设置 | 关闭后确认必须手动配对 | [旧A·161](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L161) [旧A·461](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L461) [新](../../plugins/lan-transfer/service/mod.rs#L257) |
| LAN-005 | 手机网页与已连接设备状态 | 有对应实现 | 浏览器轮询，10 秒无活动标记离线，支持主动断开 | 新设备接入、离开后状态变化 | [旧A·495](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L495) [旧H·1327](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts#L1327) [新](../../plugins/lan-transfer/service/http.rs#L168) |
| LAN-006 | 接收目录选择及定位 | 有对应实现 | 目录偏好与应用设置共用，默认用户目录下 Downloads/局域网快传 | 更换后新文件进入指定目录 | [旧A·170](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L170) [旧A·181](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L181) [新](../../plugins/lan-transfer/service/mod.rs#L261) |
| LAN-007 | 手机拍摄、选择与上传进度 | 有对应实现 | 手机拍照或选择多文件，依次发送并显示进度与错误 | 图片和普通文件上传后核对大小及失败说明 | [旧H·1438](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts#L1438) [旧H·1502](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts#L1502) [新](../../plugins/lan-transfer/service/mobile.js) |
| LAN-008 | 上传大小与并发边界 | 有对应实现 | 每个 HTTP 请求限一项 256 MiB，最多两个并发上传，手机每批最多 16 项、512 MiB | 异常请求不覆盖已接收内容 | [旧H·725](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts#L725) [旧H·726](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts#L726) [新](../../plugins/lan-transfer/service/http.rs#L251) |
| LAN-009 | 电脑端接收清单、打开和定位 | 有对应实现 | 保存最近 1000 项，常用媒体、PDF 和文本需确认打开，其他类型仅定位 | 核对名称、大小、时间和路径 | [旧A·235](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L235) [旧A·242](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L242) [新](../../plugins/lan-transfer/service/mod.rs#L319) |
| LAN-010 | 删除接收项 | 有对应实现 | 确认后删除磁盘文件和记录，已修改文件拒绝删除 | 核对实际文件和记录的删除范围 | [旧A·249](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L249) [旧H·857](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts#L857) [新](../../plugins/lan-transfer/service/mod.rs#L337) |
| LAN-011 | 电脑选择或拖入共享文件 | 有对应实现 | 文件选择器单选或在共享页拖入多项，共享仅保存在内存 | 手机端显示新增项目并可下载 | [旧A·187](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L187) [旧A·198](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L198) [新](../../plugins/lan-transfer/service/mod.rs#L296) |
| LAN-012 | 撤销共享 | 有对应实现 | 撤销后禁止旧链接下载，停止服务时移除全部共享 | 取消后旧链接及手机端条目失效 | [旧A·227](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L227) [旧H·1537](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts#L1537) [新](../../plugins/lan-transfer/service/mod.rs#L318) |
| LAN-013 | 电脑与手机双向文本消息 | 有对应实现 | 双端保留最近 50 条，每条最多 64 KiB | 两端分别发送多行文本并检查顺序 | [旧A·259](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L259) [旧A·748](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L748) [新](../../plugins/lan-transfer/service/mod.rs#L148) |
| LAN-014 | 消息复制和清空 | 有对应实现 | 双端可复制，电脑确认后清空消息，文件保留 | 清空后核对消息与文件相互独立 | [旧A·123](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L123) [旧A·272](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx#L272) [新](../../plugins/lan-transfer/service/mod.rs#L354) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/lan-transfer/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/lan-transfer/src/App.tsx) |
| 旧H | [apps/host/src/main/services/lan-transfer-service.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/services/lan-transfer-service.ts) |
