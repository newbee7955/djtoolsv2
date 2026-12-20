# 桌面文件暂存岛 · DS

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)　·　[界面验收](../UI.md#交付检查)

豆角功能迁移核对 · 2026-12-20 · 1.x 1.7.1 → 2.0 Preview 12

1.x 源码取自 [drop-shelf 1.0.1](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/manifest.json)。随宿主内置 1.0.1。声明的能力包括 `drop.shelf`、`clipboard.history`。

2.0 已接入[独立插件](../../plugins/drop-shelf/app.json)、[原生窗口](../../plugins/drop-shelf/ui/mod.rs)和[控制器](../../plugins/drop-shelf/service/mod.rs)。

独立副本以普通本地文件保存。引用路径和偏好使用当前 Windows 用户保护的索引。抽屉的跨屏停靠和多应用拖放需在真实桌面复验。

**共 14 项**　有对应实现 14　部分对应 0　缺少功能 0　待核实 0　按隔离约束保留差异 0

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 功能明细

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| DS-001 | 工作台呼出、收起和关闭浮窗抽屉 | 有对应实现 | 工作台打开独立的置顶抽屉，展开、收起和关闭共用同一份清单 | 切换后两个入口显示同一批项目 | [旧W·184](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L184) [旧A·149](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L149) [新](../../plugins/drop-shelf/ui/drawer.rs) |
| DS-002 | 拖入文件、图片与文本 | 有对应实现 | 主窗口与抽屉通过 Windows OLE 接收多文件、目录、Unicode 文本、PNG 和位图。仅接受复制，松手才读取 | 核对混合内容及无效输入提示 | [旧A·158](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L158) [旧A·172](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L172) [新](../../plugins/drop-shelf/ui/receive.rs) |
| DS-003 | 剪贴板按钮与快捷键粘贴 | 有对应实现 | 接受粘贴文件、文字或图片。输入框内保留系统编辑行为，图像解码后存成 PNG | 文本输入框内粘贴不触发外部收纳 | [旧A·73](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L73) [旧A·136](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L136) [新](../../plugins/drop-shelf/ui/mod.rs) |
| DS-004 | 选择文件加入暂存 | 有对应实现 | 原生多选文件对话框，目录也可单独添加。批量失败撤销本批新增副本 | 多选后核对项目数、名称、路径和大小 | [旧A·259](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L259) [旧W·134](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L134) [新](../../plugins/drop-shelf/ui/native.rs) |
| DS-005 | 原路径引用与复制为独立副本 | 有对应实现 | 默认建立副本，引用可转副本。拒绝链接和重解析点，单项上限 8 GiB、目录最多 10000 个条目 | 移动源文件后比较两种模式可用性 | [旧W·309](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L309) [旧W·326](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L326) [新](../../plugins/drop-shelf/service/mod.rs) |
| DS-006 | 单项及全部原生拖出 | 有对应实现 | 原生 Shell 拖出单项或全部，向目标声明只复制 | 拖到测试目录并比对输出 | [旧A·210](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L210) [旧A·217](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L217) [新](../../plugins/drop-shelf/ui/native.rs) |
| DS-007 | 悬停唤起和侧边标签投放 | 有对应实现 | 折叠时仍接受拖入，悬停展开，投放后工作台和浮窗同步 | 折叠状态拖入后核对接收与展开 | [旧A·282](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L282) [旧A·301](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L301) [新](../../plugins/drop-shelf/ui/drawer.rs) |
| DS-008 | 标签移动、边缘停靠与跨屏 | 有对应实现 | 拖动标题或侧标，按当前显示器工作区和缩放吸附较近一边 | 拖动后核对停靠位置及缩放变化 | [旧A·309](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L309) [旧A·322](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L322) [新](../../plugins/drop-shelf/ui/drawer.rs) |
| DS-009 | 快捷键与自动折叠配置 | 有对应实现 | 快捷键在插件运行期间注册，冲突提示。0 秒保持展开，最长 120 秒 | 修改后重开并验证按键冲突提示 | [旧A·335](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L335) [旧A·574](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L574) [新](../../plugins/drop-shelf/service/mod.rs) |
| DS-010 | 容量统计、列表与过滤检索 | 有对应实现 | 按文件类型、名称或路径筛选，列出条数与加入时的大小，最多 500 项 | 混合项目检索后核对统计口径 | [旧W·259](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L259) [旧W·380](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L380) [新](../../plugins/drop-shelf/ui/mod.rs) |
| DS-011 | 打开项目与单条移除 | 有对应实现 | 双击或点击打开，其他类型可定位。移除引用不删除原件，移除副本须确认 | 双击打开后移除引用，原文件保留 | [旧A·636](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L636) [旧W·431](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L431) [新](../../plugins/drop-shelf/service/mod.rs) |
| DS-012 | 复制路径清单 | 有对应实现 | 将所有路径逐行复制到剪贴板 | 多项复制后逐行核对路径 | [旧A·248](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L248) [旧W·163](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L163) [新](../../plugins/drop-shelf/ui/mod.rs) |
| DS-013 | 打包 ZIP 与保存 | 有对应实现 | 导出所有暂存项，保留目录层级，同名条目加序号，禁止覆盖已有 ZIP | 解压核对数量、内容和同名项 | [旧A·225](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L225) [旧W·141](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L141) [新](../../plugins/drop-shelf/service/mod.rs) |
| DS-014 | 二次确认清空 | 有对应实现 | 确认后删除托管副本并清空清单，保留引用源文件 | 取消时保留暂存，确认后两处列表同步 | [旧A·275](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx#L275) [旧W·502](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx#L502) [新](../../plugins/drop-shelf/service/mod.rs) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/drop-shelf/src/components/ShelfDrawerView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfDrawerView.tsx) |
| 旧W | [plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/drop-shelf/src/components/ShelfWorkbenchView.tsx) |
