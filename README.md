# maomao-cat

macOS 和 Windows 桌面猫咪，用 Rust、AppKit 和 Win32 实现。支持键帽高亮、鼠标跟随、闲置休息、换肤，以及本机 Agent 完工提醒。

## 安装

安装包和 SHA-256 校验文件都在 [GitHub Releases](https://github.com/WoyouWoyou/maomao-cat/releases/latest)。

- **macOS 12+**：下载 `macos-universal.zip`，解压后把 `maomao-cat.app` 拖到「应用程序」。通用包支持 Apple Silicon 和 Intel Mac。
- **Windows 10/11 x64**：下载 `windows-x64.zip`，解压后双击 `maomao-cat.exe`。在系统托盘打开菜单，可以换肤、隐藏桌宠或打开鼠标穿透。

### 从源码构建

macOS 构建需要 Rust stable 和 Xcode Command Line Tools。Windows 在安装 Rust MSVC 工具链和 Visual Studio Build Tools 后，可以运行 `cargo build --release --locked`。

```sh
git clone https://github.com/WoyouWoyou/maomao-cat.git
cd maomao-cat
./tools/build-app.sh
open target/maomao-cat.app
```

可以把应用拖到「应用程序」。菜单栏的 🐈 可以切换皮肤、隐藏桌宠或打开鼠标穿透。全局按键动画需要在「隐私与安全性 → 输入监控」授权，授权后重新打开应用。临时签名构建升级后，macOS 可能保留旧条目，此时移除旧条目，再添加当前应用。已有代码签名身份的开发者可以设置 `MAOMAO_SIGNING_IDENTITY` 来构建。

## 换肤

macOS 菜单栏或 Windows 系统托盘 → **换肤**，可直接选择肥肥、煤球或奶油。新版预设使用肥肥，也会读取以前保存的皮肤选择。Windows 的皮肤目录为 `%LOCALAPPDATA%\maomao-cat\skins`。自定义皮肤放在「打开皮肤文件夹」显示的目录，每个皮肤一个子目录。

```text
~/Library/Application Support/maomao-cat/skins/
└── my-cat/
    ├── skin.json
    ├── idle.png
    └── resting.png
```

`skin.json` 示例为 `{"name":"我的猫咪"}`。文件夹名用小写英文字母、数字、连字符或下划线。图片是透明 PNG，推荐 **192 × 208**，单张最多 **768 × 768**、**2 MiB**，各帧的脚底位置应一致。

`idle.png` 必填。可选动作有 `left.png`、`right.png`、`mouse.png`、`resting.png` 和八个方向的 `up.png`、`up-right.png`、`look-right.png`、`down-right.png`、`down.png`、`down-left.png`、`look-left.png`、`up-left.png`。缺少动作时会使用待机图。放好文件后在菜单里点 **重新扫描皮肤**，再选中皮肤即可。

## Agent 完工提醒

maomao-cat 运行时，让 Agent 在工作流的完成步骤调用下面的命令。示例假设应用已放进用户的「应用程序」目录。

```sh
"$HOME/Applications/maomao-cat.app/Contents/MacOS/maomao-cat" \
  notify "任务完成" "构建和测试已通过"
```

猫咪附近会显示约 8 秒的通知。标题必填，正文可省略。命令成功代表应用已接受提醒，失败会返回非零退出码。连续提醒会用新消息更新气泡。

Windows 可以在解压目录用 PowerShell 调用：

```powershell
& .\maomao-cat.exe notify "任务完成" "构建和测试已通过" | Out-Host
```

各语言也可以直接连接本机接口。macOS 使用 Unix 套接字，Windows 使用当前用户的命名管道。`maomao-cat socket-path` 输出当前用户的地址。每次连接写入一行 UTF-8 JSON，以换行符结尾，读取一行响应。

```json
{"title":"任务完成","message":"测试已通过"}
```

成功响应为 `ok`。标题最多 40 字，正文最多 160 字。通知接口只面向当前用户，应用不用监听 TCP 端口。应用不会把按键或通知内容写入日志。

## 开发

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked --manifest-path tools/skin-art/Cargo.toml
./tools/build-app.sh
./target/maomao-cat.app/Contents/MacOS/maomao-cat --smoke
```

发布时推送与 `Cargo.toml` 和 `Info.plist` 版本一致的带注释标签（如 `v0.2.2`）。GitHub Actions 会在 macOS 和 Windows runner 上运行测试，构建并验证双平台 ZIP，再发布到同一个 GitHub Release。标签注释用作发布说明。

开源许可为 MIT。项目起源来自 KuroCat 的桌宠交互思路。[KuroCat 上游项目](https://github.com/qianyiai/kurocat)
