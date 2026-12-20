# 智能助手 · AI

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)

豆角功能迁移核对 · 2026-12-18 · 1.x 1.7.3 → 2.0 Preview 9

1.x 源码取自 [ai-assistant 1.0.4](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/manifest.json)。随宿主内置 1.0.4。声明的能力包括 `ai.assistant`。

2.0 未找到对应的独立插件。核对依据为 [发行目标](../../build.ps1) 和 [随包清单](README.md#发行范围)。表内“未迁移”指从该插件入口无法完成此流程。

全局模型、工具授权和 MCP 是共用能力。助手窗口、会话、审批及定时任务需要单独核对。

**共 51 项**　未迁移 51

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 对话、执行与审批

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AI-001 | 会话初始化与模型工具能力提示 | 未迁移 | 无本插件入口 | 在有、无工具调用能力的模型之间切换，核对可用动作 | [旧A·70](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L70) [旧C·612](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L612) |
| AI-002 | 新建会话并选择可选目录 | 未迁移 | 无本插件入口 | 分别建立绑定与未绑定会话，在目录分组找回 | [旧N·54](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/NewSessionModal.tsx#L54) [旧N·71](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/NewSessionModal.tsx#L71) |
| AI-003 | 按目录分组历史、续聊、同目录新建 | 未迁移 | 无本插件入口 | 切换两组会话，核对消息与工作目录不串用 | [旧C·439](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L439) [旧C·573](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L573) |
| AI-004 | 删除会话二次确认 | 未迁移 | 无本插件入口 | 取消保留，确认后重开列表不再出现 | [旧C·372](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L372) [旧C·1031](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L1031) |
| AI-005 | 标准确认与目录完全访问 | 未迁移 | 无本插件入口 | 同一会话切换权限，验证另一会话仍沿用原授权 | [旧N·201](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/NewSessionModal.tsx#L201) [旧C·383](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L383) |
| AI-006 | 发送消息与连续答复 | 未迁移 | 无本插件入口 | 连续提问并中断一次，确认输入及状态恢复 | [旧A·235](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L235) [旧C·424](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L424) |
| AI-007 | 按轮展示 Markdown 与思考过程 | 未迁移 | 无本插件入口 | 多轮含代码块的回复可以展开和折叠 | [旧C·142](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L142) [旧C·804](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L804) |
| AI-008 | 按工具调用展示参数、结果和错误 | 未迁移 | 无本插件入口 | 多步任务分别显示待确认、成功与失败 | [旧A·26](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L26) [旧C·872](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L872) |
| AI-009 | 实时输出与停止执行 | 未迁移 | 无本插件入口 | 启动耗时测试任务，从聊天和记录查看输出并停止 | [旧C·893](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx#L893) [旧U·94](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/AuditAndPermissionsView.tsx#L94) |
| AI-010 | 审批单次允许、拒绝及最小化恢复 | 未迁移 | 无本插件入口 | 缩起审批再返回，拒绝后操作未执行 | [旧P·43](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ApprovalCard.tsx#L43) [旧P·212](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ApprovalCard.tsx#L212) |
| AI-011 | 会话内同类写入与编辑命令复核 | 未迁移 | 无本插件入口 | 编辑待审内容，确认重新校验且授权限当前会话 | [旧P·193](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ApprovalCard.tsx#L193) [旧P·199](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ApprovalCard.tsx#L199) |
| AI-012 | 产物列表与受控工具联动 | 未迁移 | 无本插件入口 | 打开测试产物，核对路径、复制动作和目标插件 | [旧T·19](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ArtifactsBar.tsx#L19) [旧H·109](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L109) |
| AI-013 | 按来源过滤运行审计与查看详情 | 未迁移 | 无本插件入口 | 分别定位对话、预制场景、定时任务的运行记录 | [旧U·40](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/AuditAndPermissionsView.tsx#L40) [旧U·94](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/AuditAndPermissionsView.tsx#L94) |
| AI-014 | 授权办公目录及撤销 | 未迁移 | 无本插件入口 | 添加测试目录，再撤销并验证后续访问被拒 | [旧A·256](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L256) [旧U·198](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/AuditAndPermissionsView.tsx#L198) |

## 预制办公场景

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AI-015 | 参数表单、运行进度与待确认步骤 | 未迁移 | 无本插件入口 | 必填校验、逐步执行、拒绝与错误可以定位 | [旧S·59](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ScenariosView.tsx#L59) [旧S·279](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ScenariosView.tsx#L279) |
| AI-016 | 周报、日报生成及多种输出目标 | 未迁移 | 无本插件入口 | 对照近期记录核对报告，核实 Markdown、剪贴板和知识库出口 | [旧SCI·76](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L76) [旧SCI·171](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L171) |
| AI-017 | 会议录音或录屏转纪要 | 未迁移 | 无本插件入口 | 长录音分段转写，核对纪要文件与可选入库 | [旧SCI·226](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L226) [旧SCI·278](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L278) |
| AI-018 | 目录内办公文档批量汇总 | 未迁移 | 无本插件入口 | 多格式样本生成跨文档报告，核对来源覆盖 | [旧SCI·346](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L346) [旧SCI·413](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L413) |
| AI-019 | Excel 合并、对比、统计和导出 | 未迁移 | 无本插件入口 | 对照已知表头、关键列及合计值检查导出 | [旧SCI·460](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L460) [旧SCI·546](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L546) |
| AI-020 | OCR 排版与票据字段提取 | 未迁移 | 无本插件入口 | 同一图片分别输出 Markdown 和结构化字段 | [旧SCI·591](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L591) [旧SCI·673](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L673) |
| AI-021 | 文件夹整理归档 | 未迁移 | 无本插件入口 | 在副本目录预览并核对最终分类与操作结果 | [旧SCI·768](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L768) |
| AI-022 | 电脑健康巡检 | 未迁移 | 无本插件入口 | 检查诊断项目和报告，验证只读边界 | [旧SCI·886](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts#L886) [旧H·125](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L125) |

## 定时调度

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AI-023 | 场景或自由提示词任务的增删改与启停 | 未迁移 | 无本插件入口 | 保存后重开，禁用任务不触发，删除后清单更新 | [旧J·105](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L105) [旧J·127](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L127) |
| AI-024 | 每日、每周、每月、间隔、启动延迟、单次触发 | 未迁移 | 无本插件入口 | 六种各验证下一次触发，检查最短间隔 | [旧J·458](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L458) [旧J·553](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L553) |
| AI-025 | 无人值守授权与错过任务策略 | 未迁移 | 无本插件入口 | 核对标准和自动权限，模拟休眠后跳过或补跑一次 | [旧J·580](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L580) [旧J·596](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L596) |
| AI-026 | 立即试跑与结果跳转 | 未迁移 | 无本插件入口 | 检查运行反馈和同一任务的详情定位 | [旧J·216](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L216) [旧J·311](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L311) |
| AI-027 | 失败暂停、通知级别与托盘调度 | 未迁移 | 无本插件入口 | 多次失败后检查暂停，核对完成、失败及静默通知 | [旧J·350](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L350) [旧J·632](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L632) |

## 调度与审计操作

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AI-028 | 全局暂停与恢复任务调度 | 未迁移 | 无本插件入口 | 暂停后核对所有计划的触发状态，恢复不重复运行 | [旧J·281](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L281) [旧A·465](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L465) |
| AI-029 | 从任务页申请开启自启动 | 未迁移 | 无本插件入口 | 拒绝、允许、系统设置变更分别核对 | [旧J·330](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx#L330) [旧A·469](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L469) |
| AI-030 | 将运行记录转为会话并继续提问 | 未迁移 | 无本插件入口 | 核对历史来源、产物和后续对话隔离 | [旧A·498](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L498) [旧A·502](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L502) |
| AI-031 | 按批次撤销文件整理 | 未迁移 | 无本插件入口 | 在临时副本恢复，核对冲突、丢失及已改文件 | [旧A·393](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L393) [旧A·420](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L420) [旧A·509](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx#L509) |

## 助手工具与插件联动

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AI-032 | 复用宿主工具并区分场景内部与模型可见范围 | 未迁移 | 无本插件入口 | 授权前后核对工具清单，截图与识别不能因复用自动开放 | [旧H·120](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L120) [旧H·121](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L121) |
| AI-033 | 带授权和结果反馈的受控命令任务 | 未迁移 | 无本插件入口 | 用无副作用样本检查拒绝、允许、输出和超时 | [旧H·135](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L135) [旧SH·13](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/shell-tool.ts#L13) |
| AI-034 | 受控 Python 数据处理任务 | 未迁移 | 无本插件入口 | 用合成表格核对审批、产物和运行失败提示 | [旧H·143](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L143) [旧PY·64](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/python-tool.ts#L64) |
| AI-035 | 按文件名、扩展名、大小、时间筛选和查看属性 | 未迁移 | 无本插件入口 | 按授权范围核对过滤结果、目录和属性 | [旧H·163](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L163) [旧FS·267](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L267) [旧FS·277](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L277) |
| AI-036 | 全文关键词、正则检索及 ZIP 清单预览 | 未迁移 | 无本插件入口 | 检查无匹配、非法表达式和受限文件 | [旧FS·267](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L267) [旧FS·277](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L277) |
| AI-037 | 创建目录和文本文件，追加或覆盖内容 | 未迁移 | 无本插件入口 | 区分新建、追加和覆盖确认，拒绝后原文件完整 | [旧FS·541](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L541) [旧FS·551](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L551) |
| AI-038 | 办公目录内的复制、移动和移入回收站 | 未迁移 | 无本插件入口 | 用副本核对同名冲突、未授权路径和取消 | [旧FS·652](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L652) [旧FS·662](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L662) |
| AI-039 | 目录打包与 ZIP 解压 | 未迁移 | 无本插件入口 | 核对目录层级、重名项和失败恢复 | [旧FS·783](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L783) [旧FS·793](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts#L793) |
| AI-040 | 读取网页正文、公开接口与资源链接列表 | 未迁移 | 无本插件入口 | 使用测试页面核对正文、跳转和异常反馈 | [旧H·170](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L170) [旧NET·234](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/net-tools.ts#L234) |
| AI-041 | 批量获取公开文档及图片 | 未迁移 | 无本插件入口 | 核对输出目录、超量提示和部分失败 | [旧NET·319](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/net-tools.ts#L319) [旧NET·322](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/net-tools.ts#L322) |
| AI-042 | 解析视频链接、口令、分集和画质 | 未迁移 | 无本插件入口 | 用获授权的多分集测试视频核对清单 | [旧H·177](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L177) [旧VD·68](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/video-tools.ts#L68) |
| AI-043 | 从助手下载选定视频及音视频合成 | 未迁移 | 无本插件入口 | 检查用户选择、目标路径、任务结果和依赖缺失 | [旧VD·153](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/video-tools.ts#L153) [旧VD·156](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/video-tools.ts#L156) |
| AI-044 | 调用本机转写工具处理音视频 | 未迁移 | 无本插件入口 | 用测试语音核对语言、时间段及缺失模型提示 | [旧H·275](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L275) [旧LK·44](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/linkage-tools.ts#L44) |
| AI-045 | 按时间范围汇总近期已授权资料 | 未迁移 | 无本插件入口 | 核对 Markdown、剪贴板历史和知识库的时间范围，确认跳过私密资料 | [旧LK·111](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/linkage-tools.ts#L111) |
| AI-046 | 用目标插件打开助手产物 | 未迁移 | 无本插件入口 | 目标停用、缺失或文件不存在时有明确提示 | [旧LK·223](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/linkage-tools.ts#L223) |

## 预制场景内部工具

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| AI-047 | 枚举授权办公文件、解析文档正文 | 未迁移 | 无本插件入口 | 分别核对不同格式和部分不可读文件 | [旧H·152](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L152) [旧OFF·119](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts#L119) [旧OFF·140](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts#L140) |
| AI-048 | 工作表预览、确定性转换和新建工作簿 | 未迁移 | 无本插件入口 | 对照多工作表、行数、表头和导出文件 | [旧OFF·159](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts#L159) [旧OFF·178](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts#L178) [旧OFF·203](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts#L203) |
| AI-049 | 按确认方案移动文件并隔离重复项 | 未迁移 | 无本插件入口 | 核对预览与结果一致，失败项可追溯 | [旧OFF·224](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts#L224) [旧OFF·226](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts#L226) |
| AI-050 | 读取系统概况及进程资源信息 | 未迁移 | 无本插件入口 | 核对时间、单位和只读边界 | [旧H·126](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts#L126) [旧DIAG·234](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/system-diag.ts#L234) [旧DIAG·274](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/system-diag.ts#L274) |
| AI-051 | 网络诊断、事件日志和启动环境查看 | 未迁移 | 无本插件入口 | 检查权限不足的降级与结果来源 | [旧DIAG·343](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/system-diag.ts#L343) [旧DIAG·409](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/system-diag.ts#L409) [旧DIAG·463](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/system-diag.ts#L463) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/ai-assistant/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/App.tsx) |
| 旧C | [plugins/ai-assistant/src/components/ChatView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ChatView.tsx) |
| 旧DIAG | [apps/host/src/main/assistant/tools/system-diag.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/system-diag.ts) |
| 旧FS | [apps/host/src/main/assistant/tools/fs-tools.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/fs-tools.ts) |
| 旧H | [apps/host/src/main/assistant/service.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/service.ts) |
| 旧J | [plugins/ai-assistant/src/components/SchedulesView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/SchedulesView.tsx) |
| 旧LK | [apps/host/src/main/assistant/tools/linkage-tools.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/linkage-tools.ts) |
| 旧N | [plugins/ai-assistant/src/components/NewSessionModal.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/NewSessionModal.tsx) |
| 旧NET | [apps/host/src/main/assistant/tools/net-tools.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/net-tools.ts) |
| 旧OFF | [apps/host/src/main/assistant/tools/office-tools.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/office-tools.ts) |
| 旧P | [plugins/ai-assistant/src/components/ApprovalCard.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ApprovalCard.tsx) |
| 旧PY | [apps/host/src/main/assistant/tools/python-tool.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/python-tool.ts) |
| 旧S | [plugins/ai-assistant/src/components/ScenariosView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ScenariosView.tsx) |
| 旧SCI | [apps/host/src/main/assistant/scenarios/index.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/scenarios/index.ts) |
| 旧SH | [apps/host/src/main/assistant/tools/shell-tool.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/shell-tool.ts) |
| 旧T | [plugins/ai-assistant/src/components/ArtifactsBar.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/ArtifactsBar.tsx) |
| 旧U | [plugins/ai-assistant/src/components/AuditAndPermissionsView.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ai-assistant/src/components/AuditAndPermissionsView.tsx) |
| 旧VD | [apps/host/src/main/assistant/tools/video-tools.ts](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/apps/host/src/main/assistant/tools/video-tools.ts) |
