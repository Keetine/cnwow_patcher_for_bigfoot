# CNWoW Patcher for Bigfoot（大脚反和谐补丁）

作为多年大脚用户，突然发现大脚上的反和谐不见了，魔兽世界原汁原味的味道没了。查了大量资料后（好吧，其实都是 AI 找的），发现大神 [Adavak](https://github.com/adavak) 已经开源了一个反和谐工具 [CNWoW Patcher](https://github.com/adavak/CNWoW_Patcher)，用起来是真爽。

于是就把 Adavak 大佬开源的项目和大脚客户端拼在了一起，做了这么个注入小工具。用它之后，可以直接在大脚客户端里像以前那样开关反和谐，然后用 CNWoW Patcher CLI 来实现反和谐。

## 用法
![反和谐开启](/images/p1.png)
![反和谐开启](/images/p2.png)

### 安装

1. 从托盘完全退出大脚（或任务管理器中杀掉大脚进程）。
2. 从release下载打包好的补丁ZIP，直接解压到大脚客户端的安装目录，让 `Install-Patch.cmd`、`Remove-Patch.cmd`、`bigfoot-patch.exe`、`cnwow.exe` 和 `bigfoot-rebuild.exe` 在同一级目录。
3. 双击运行 **Install-Patch.cmd**，看到「补丁已安装完成。」弹窗后点确定。
4. 再次打开大脚客户端，就能看到反和谐开关已经在了（老版本大脚客户端逆向找到的开关位置，用XPath查找到的css选择器）。开启后就会通过 CNWoW Patcher CLI 完成反和谐。

安装完成后整个补丁只有两个一次性操作：双击 **Install-Patch.cmd** 安装，双击 **Remove-Patch.cmd** 卸载。都同步执行，成功或失败都以弹窗提示(如果在C:/Program Files目录下请用管理员权限运行)。

### 使用

照常双击 `bigfoot-rebuild.exe` 或桌面的大脚图标启动大脚。经典布局在侧栏底部。

控制程序随大脚完全退出而结束。如果 Windows 限制了应用链接，或手动删除过注册链接，可在大脚运行时双击 **bigfoot-patch.exe** 重新连接，无需退出后重新启动；也可以继续通过这个文件启动大脚。

### AI 一键安装

如果你是豆包或其它 Agent 用户，可以直接把下面这段提示词发给它，让它一键完成补丁安装：

```text
请把这个仓库里的反和谐补丁安装到本机大脚客户端(bigfoot)。仓库地址是：https://github.com/Keetine/cnwow_patcher_for_bigfoot，读取说明后开始安装（确保安装成功即可，无需虚拟桌面验证）。
```


### 还原

先从托盘完全退出大脚，双击 **Remove-Patch.cmd**，看到「补丁已卸载完成。」后点确定。它会按原始字节还原 `web/index.html`，并移除本目录注册的应用链接。确认成功后，可移走补丁自带的四个文件及对应的 `.bigfoot-desktop-patch-<原始 SHA256>.html.bak`。只删补丁 EXE 会留下网页开关和注册链接。


### 关于Mac

目前还没有给mac大脚做这个注入工具，mac用户暂时无法用(主要是没有mac设备哈哈哈)，只能寄托于mac的大神们了。

### DD和盒子

主要是我平时只用大脚，基本上没有用DD和盒子(偶尔用DD)，这个工具暂时就没有做对应工具，反正都是AI写的，我想他们两家electron开发的客户端应该也有类似的方法可以做吧，有空了研究一下哈哈哈



## 原理

把 Adavak 的反和谐工具挂进大脚客户端，借助 Tauri（大脚客户端的底层框架）自带的应用协议入口，从页面开关唤起本机控制程序，再由控制程序启动 CLI。

具体细节(AI写的，不可能手写代码哈哈哈)：

1. **给大脚加开关**（`src/html.rs`、`src/ui.js`）：安装时备份 `web/index.html` 原文，在 `</body>` 前塞进一段带摘要的内联脚本。脚本用 XPath 在大脚侧栏（经典布局）或标题栏（简约布局）追加一个按钮，用 `MutationObserver` 应付 React 重新挂载。没有对应位置就不显示。
2. **借 Tauri 的 `open_app_protocol` 唤起控制程序**（`src/protocol.rs`、`src/client.rs`、`src/transport.js`）：大脚基于 Tauri，页面本来就能调用 `window.__TAURI_INTERNALS__.invoke("open_app_protocol", { url })` 这个通用应用链接入口。我们给当前用户注册一个专属链接 `bigfoot-patch-<路径摘要>://connect`，它固定指向同目录的 `bigfoot-patch.exe connect`，不接受任何 URL 参数。你点开关并确认后，页面才调用这个入口把控制程序唤起；只是查询状态或停止工具时走本机端口，不会唤起程序。
3. **本机令牌通信**（`src/main.rs`、`src/http.rs`）：安装时随机生成本机端口和令牌写进脚本。控制程序只在大脚运行时监听 `127.0.0.1`，严格校验 Host、页面来源和令牌，只认 `/status`、`/start`、`/stop` 三个动作。页面不接受命令、参数或路径。
4. **启动上游 CLI**（`src/tool.rs`、`src/process.rs`）：随包携带的 `cnwow.exe` 就是上游 CLI 的原版副本，文件名、SHA-256 在编译时定死，启动前再核对一次。Windows Job 只管补丁自己拉起的进程树，关掉开关就结束它。没注册服务、没设自启动、没改游戏客户端。

> 上游 CLI 会修改游戏运行内存，可能造成游戏崩溃或账号受限。开关只反映工具进程是否存活，无法判断游戏内效果。请在启动游戏前开启；看到工具提示客户端版本更新时，必须完全退出游戏再重新进入；关闭后也要完全退出对应游戏才能清除本次内存改动。工具自身的说明与许可见[CNWoW Patcher](https://github.com/adavak/CNWoW_Patcher)。


### 从源码打包

在 Windows x64 下，从本仓库根目录运行 PowerShell，需要 Rust MSVC 工具链及链接器。打包脚本会**自动从 GitHub 的 [CNWoW Patcher releases](https://github.com/adavak/CNWoW_Patcher/releases/)** 找到最新的 CLI 版本：它按资产名 `CNWoW_Patcher_CLI-*.zip` 定位 CLI 发布（`/latest` 拿到的是 GUI 版本，所以按资产名挑），用 GitHub 提供的 SHA-256 digest 校验下载内容，解压出 EXE，再把它的哈希编译进补丁启动器。最后只把两个 cmd 和两个 exe 打进 ZIP，默认输出到 `dist\patch-<时间戳>\` 并打印路径。

```powershell
.\pack.ps1
```

遇到 GitHub API 限流时，可以设置 `GITHUB_TOKEN` 提高限额；脚本也会把发布信息缓存到 `target\upstream-cli\`，限流或断网时复用缓存。想完全离线，可以先从 releases 下载 `CNWoW_Patcher_CLI-*.zip` 解压到与本仓库同级的 `CNWoW_Patcher` 目录，然后：

```powershell
./pack.ps1 -Offline
```

### 检查

先安装测试依赖（仅 `jsdom`），再运行以下检查。Rust 测试用临时目录和无害子进程，不会启动游戏。

```powershell
npm install
node --test tests/ui.test.mjs tests/transport.test.mjs
cargo test --locked
```
