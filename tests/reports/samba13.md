# Samba 自定义端口与登录回归

## 触发条件和修复

NAS 返回 `STATUS_LOGON_FAILURE` 表示登录阶段被拒，单凭此状态无法认定是密码、端口或服务器策略导致。本次在客户端确认了两个可复现的代码缺陷。没有连接用户设备，不能据此确定用户设备的唯一原因。

1. 账户域为空时，客户端原来在登录处理中代入服务器目标名或 WORKGROUP，发出的账户域却为空。测试服务器也做了相同回填，掩盖了不一致。现统一使用用户提供的账户域，测试服务器只使用收到的域。可对照 [Microsoft MS-NLMP AUTHENTICATE_MESSAGE 的 DomainName 定义](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-nlmp/033d32cc-88f9-4483-9bf2-b273055038ce)。
2. 修改已保存连接的主机、端口、共享、域或用户名时，留空的密码过去可能作为空值写回，后续登录丢失凭据。现对有密码的具名连接在变更后要求重新输入密码，校验失败不发起连接且不覆盖原记录。切换匿名访问需同时清空用户名、域、密码。失效的档案 ID 不再回退到另一条配置。

## 逐层检查

| 路径 | 结果 |
| --- | --- |
| `plugins/samba-manager/ui/modals.rs` | 新建、编辑均使用掩码输入，不预填原密码。密码按原文读取，保留首尾空格。端口留空使用 445，指定值须在 1 至 65535 之间。保存成功由单次回执关闭表单，保存失败保留编辑内容。 |
| `plugins/samba-manager/service/store.rs` | 测试与保存共用配置解析，使用项目凭据库。原档案保留密码需匹配主机、端口、共享、域和用户名。没有档案 ID 时沿用原有规则，只有唯一完全匹配的身份可以复用。公开视图只返回是否有密码。 |
| `plugins/samba-manager/service/mod.rs` | 连接前重新载入档案。保存成功清理旧 SMB 会话与串流授权。认证失败提示端点、域是否填写、密码来自输入还是已保存档案及服务器状态，区分共享名错误和起始路径错误。 |
| `crates/smb2/src/{guard,client,ntlm}.rs` | 兼容独立域字段及 `域\用户名`，两处冲突在联网前拒绝。保留 UPN 原文。客户端对端口 0 兼容为 445，自定义端口用同一个连接及登录流程。不会自动枚举域或改用匿名方式重试。 |
| `crates/studio/src/samba.rs` 与 `SmbConfig` | 调试输出不含明文密码。 |

## 隔离验收

在 desktop-v2 目录执行下列命令。测试使用临时目录、合成账号和本机回环动态端口，不需要 NAS 或个人档案。

```powershell
cargo test -p dj-smb2 --locked --release --features test-server
cargo test -p dj-plugin-service --locked --release --no-default-features --features samba --lib samba -- --nocapture
```

- `build/smbtest13.log` 显示 6/6 通过，含自定义端口文件操作、空域、域与用户名分离、默认端口归一和跨目标保护。端口 445 仅验证配置归一，未尝试绑定或访问实际 445 服务。
- `build/smb-svc13.log` 显示 Samba 服务层 4/4 通过，测试运行共 0.32 秒。包含下面两项流程和两项播放器定位测试。
- `signed_nas_saved_credentials_and_port_edits` 覆盖强制签名服务、中文账号、带首尾空格密码、测试后保存、重建服务后留空测试、档案连接、变更端口和账号等字段时拒绝覆盖、重新输入密码后保存、旧会话清理及新密码落盘。
- `end_to_end_samba_workflows_against_mock_server` 覆盖登录失败与共享名错误区分、加密落盘、变更主机阻止复用、目录和已有传输预览流程。

## 实际窗口与模拟共享

在隔离桌面用独立配置启动客户端，界面新建连接时填动态端口、空域和含首尾空格的合成密码。测试成功后保存，点选保存的条目，连接状态变为绿色，目录可见测试文件 `signed-fixture.txt`。预览 12 截图修订版单独升级 Samba 也通过了该流程。测试依赖 Pillow、96 DPI 和本地测试服务。

```powershell
cargo build --release --locked -p dj-smb2 --features test-server --example fixture13
python -B tests/perf/samba13.py dist/Doujiao2-Preview13-win-x64/Doujiao2-Preview13/dj-core.exe --screens build/samba-window --fixture target/release/examples/fixture13.exe
```

## 仍需设备验收

本地账号使用空域。域账号任选其一填写独立域或 `域\用户名`。老版本修改过端口的档案可能已经丢失密码，需要在正确端口重新输入一次再保存。模拟环境无法覆盖具体 NAS 固件、域控策略和远程端口转发。未读取个人凭据，未改变签名、协议协商或服务端策略。
