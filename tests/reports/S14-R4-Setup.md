# Preview 14 R4 · Windows x64 安装版验收

## 交付物

本次用 Windows x64、Python 3.12 和 Inno Setup 6.4.1 把 [公开 R4 对应的完整 ZIP](https://github.com/newbee7955/djtools/releases/tag/v2.0.0-preview.14) 封装成单文件离线安装程序。保留 ZIP，不改变其宿主、清单和运行时。

| 文件 | 字节 | SHA-256 |
| --- | ---: | --- |
| Doujiao2-Preview14-R4-win-x64.zip | 197,798,034 | `7eea2a31bd3178b49342fb352908e84537d436013535699198741e69cbaf16ec` |
| Doujiao2-Preview14-R4-win-x64-Setup.exe | 168,445,913 | `f118565712dce8f5cfa7575697328ede67cc4f90b982ccb2d3ea54558de75f7f` |

`dist` 下另有同名 `.exe.sha256` 校验文件。安装程序外层未签 Windows Authenticode 证书。包内原有签名和摘要逐字节保留。重编 Setup 会产生新的安装文件摘要。

## 实测结果

- 在独立临时目录使用中文和空格路径，临时重定向 APPDATA、LOCALAPPDATA。使用独立配置名，不操作实际运行实例。入口为 [tests/installer.py](../installer.py)。仅在当前测试账号下没有同名安装登记、桌面及开始菜单快捷方式时运行。
- 实际运行 R3 安装程序，验证 27 个文件、系统卸载项和两个快捷方式的目标。创建独立配置，运行宿主初始化和验证。文件被拒写锁占用时，升级和卸载均拒绝继续。预先放有同名模拟文件的其他目录未被覆盖。
- 直接运行 R4 安装程序，沿用 R3 的路径。安装后的 27 个发行文件均与 R4 ZIP 一致，原相册分发包已回收。宿主自检、初始化、验证均通过，配置索引含 16 个插件，时光相册为 2.9.3。R3 降级被拦截。改动安装目录中的使用说明后重装 R4，27 个文件恢复一致。
- 实际运行卸载程序，程序主体、快捷方式及卸载登记消失。临时配置中的插件索引、模拟用户数据和放入程序目录的无关文件仍在。测试结束后清理测试目录。
- [隔离桌面测试](../perf/installer_ui.py) 逐页查看中文安装位置、快捷方式和准备安装页。桌面快捷方式默认不选。实际安装与卸载测试使用静默参数。首次检查因路径长短写法不同而失败，改为校验目标文件身份，重跑通过。
- [发行包检查](../perf/archive.py) 在新目录解压通过，含 25 项内容摘要和 16 个插件的运行时及 ABI 检查。并行开发的分发目录只有 `video-analyzer-2.9.0.djn` 与发布版不同。复测时使用先前留存的 R4 正式测试副本，未覆盖开发件。原 ZIP 与本次安装目录均为已发布版本。宿主依赖检查、公共界面检查、构建脚本参数互斥和同名安装包覆盖保护均通过。

## 复测命令

按[构建说明](../../CONTRIBUTING.md#Windows-安装包)生成 R4。以下命令仅用于干净测试账号，生成的 R3 为升级夹具。快捷方式和卸载项会临时写入当前测试账号。

```powershell
python -X utf8 -B tools/installer/build.py dist/Doujiao2-Preview14-R3-win-x64.zip --sha256 9381e608e180067a3f99f87521dd6019e36cf42491b2484641f2a4ea73ac8ca4 --output build/installer-upgrade
python -X utf8 -B tests/installer.py dist/Doujiao2-Preview14-R4-win-x64-Setup.exe --previous build/installer-upgrade/Doujiao2-Preview14-R3-win-x64-Setup.exe
$env:PYTHONPATH = (Resolve-Path build/pydeps).Path
python -X utf8 -B tests/perf/installer_ui.py dist/Doujiao2-Preview14-R4-win-x64-Setup.exe build/installer-ui
```

## 范围

本轮基于已发布 ZIP 独立编译安装程序，未重新编译完整 Rust 工程。未在其他 Windows 版本、标准账户、多屏高 DPI 环境下测试。未切换用户的真实开机启动、右键收录或数据，未对 16 个插件重新逐一开展业务回归。安装版原位更新请使用新版 Setup，应用内 ZIP 更新仍会打开另一份程序。GitHub 现有预发布未更改。
