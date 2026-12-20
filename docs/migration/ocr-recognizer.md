# OCR 文字识别 · OCR

[返回总表](README.md)　·　[源码与验收口径](README.md#核对口径)　·　[公共依赖](interfaces.md)

豆角功能迁移核对 · 2026-12-18 · 1.x 1.7.3 → 2.0 Preview 9

1.x 源码取自 [ocr-recognizer 1.0.0](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/manifest.json)。不在随包内置清单中。声明的能力包括 `screen.capture`、`clipboard.history`、`workspace`、`network.request`。

2.0 未找到对应的独立插件。核对依据为 [发行目标](../../build.ps1) 和 [随包清单](README.md#发行范围)。表内“未迁移”指从该插件入口无法完成此流程。

知识库和设置使用 Windows OCR，独立识别工作台、Tesseract 路径与专用输出需要单独判断。

**共 12 项**　未迁移 12

复验要点是待执行的检查。源码行中“旧”指 1.x，“新”指 2.0，末尾数字为行号。缺少功能时，2.0 链接指向目前最接近的实现。

## 功能明细

| ID | 1.x 用户操作 | 2.0 状态 | 当前差异或可用范围 | 复验要点 | 源码行 |
| --- | --- | --- | --- | --- | --- |
| OCR-001 | 从独立识别窗口发起屏幕划选 | 未迁移 | 无本插件入口 | 截图后显示图像和结果，取消保持原状态 | [旧A·116](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L116) [旧A·343](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L343) |
| OCR-002 | 快捷键或按钮粘贴剪贴板图片 | 未迁移 | 无本插件入口 | 无图时有提示，重复粘贴能更新预览 | [旧A·59](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L59) [旧A·128](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L128) |
| OCR-003 | 选择及拖放图片 | 未迁移 | 无本插件入口 | 多个格式验证预览和异常文件反馈 | [旧A·104](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L104) [旧A·538](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L538) |
| OCR-004 | Tesseract 离线引擎与语言包切换 | 未迁移 | 无本插件入口 | 分别测试简中英文、纯英文数字、繁中英文 | [旧A·169](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L169) [旧A·384](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L384) |
| OCR-005 | 视觉模型识别、地址与模型选择 | 未迁移 | 无本插件入口 | 使用测试服务，核对错误、超时和敏感信息保护 | [旧A·198](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L198) [旧A·411](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L411) |
| OCR-006 | 引擎、语言及识别偏好持久化 | 未迁移 | 无本插件入口 | 重开后恢复设置，不复用旧版明文凭据 | [旧A·85](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L85) [旧A·93](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L93) |
| OCR-007 | 进度、图像缩放与左右对照 | 未迁移 | 无本插件入口 | 切换图片后不显示过期结果 | [旧A·451](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L451) [旧A·487](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L487) |
| OCR-008 | 修改识别正文与保留历史 | 未迁移 | 无本插件入口 | 打开历史时核对对应内容 | [旧A·622](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L622) [旧A·264](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L264) |
| OCR-009 | 合并换行、清除空格 | 未迁移 | 无本插件入口 | 含中英文和空行的样本逐一比对 | [旧A·289](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L289) [旧A·297](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L297) |
| OCR-010 | 复制全文及单行 | 未迁移 | 无本插件入口 | 核对剪贴板行与选择一致 | [旧A·277](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L277) [旧A·284](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L284) |
| OCR-011 | 识别结果保存到文件 | 未迁移 | 无本插件入口 | 导出中文文本后检查编码和目标 | [旧A·303](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L303) |
| OCR-012 | 近期识别历史抽屉与条数限制 | 未迁移 | 无本插件入口 | 超过 15 条后重开，检查最近记录 | [旧A·93](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L93) [旧A·637](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx#L637) |

## 源文件索引

| 标识 | 相对源码根目录的路径 |
| --- | --- |
| 旧A | [plugins/ocr-recognizer/src/App.tsx](https://github.com/newbee7955/djtools/blob/aa9fc347c27488d0758bd677df20c2e45545d1ad/plugins/ocr-recognizer/src/App.tsx) |
