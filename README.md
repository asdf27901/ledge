# Ledge

零 WebView2、纯原生 **Rust + Slint + 共享 DX12 (wgpu)** 打造的 Windows 灵动岛个人工作台（支持顶部横岛 + 左右侧边风道双态停靠）。

## 核心特性

- **双态灵动岛与按应用自动切换**：
  - 支持 **顶部横岛 / 左侧风道 / 右侧风道** 三边自由停靠与平滑拖动记忆位置，支持浅色 / 深色 / 跟随系统主题；
  - 支持**按应用自定义自动切换规则**（如平时顶部横岛，浏览器最大化/全屏时自动切换至右侧风道或自动隐藏），采用 DWM 合成层原子切换消除切边残影；
  - 侧边态内置 B1 液位原地通知、全部状态微件适配，全屏游戏与视频自动隐藏，透明外围区自动鼠标穿透。
- **剪贴板、统一命令面板与桌面贴片**：
  - SQLite + FTS5 全文与中文拼音首字母检索，支持自定义历史容量上限、置顶豁免、敏感应用过滤、DPAPI 本地图片加密与不抢焦点粘贴；
  - 剪贴板搜索框内置统一前缀命令面板（`>` 快捷指令、`=` 实时表达式计算、`t` 时间戳转换、`/` 接口抓包直达）；
  - 支持 FIFO 待粘队列与全局热键；
  - 支持拖出为置顶桌面贴片，按字节数与图片宽高比自动调整窗口大小，内置图片标注工具（矩形 / 箭头 / 马赛克 / 序号 + `Ctrl+Z` 撤销）与桌面角色守卫。
- **暂存台**：文件拖拽中转托盘（支持 `CF_HDROP` 一键复制真实文件）与本地自动保存便签。
- **工具箱与超大 JSON / JSONC 极速检索**：
  - 本地免证书 HTTP 代理捕获大体积 JSON 响应，自动提取长域名差异环境标（如 `testing` / `production`）、按域名筛选与单条/按域名清空；
  - 毫秒级解析 10MB+ 响应，兼容 Postman / Apifox 带注释、尾逗号及 `{{变量}}` 占位符的 JSONC，支持转义 JSON 一键反转义、键/值/JSONPath 极速检索、树形懒加载与原文编辑模式切换；
  - 内置时间戳双向转换、快捷指令与片段、顶岛番茄钟。
- **60fps 角色展示台与健康联动**：
  - 4 位内置角色支持独立开关、自定义昵称、原著招式与分角色动作演练场，支持自定义角色包热加载（协议见 [docs/custom-characters.md](docs/custom-characters.md)）；
  - 非阻塞打字连击节拍联动（横岛逆风冲刺 / 侧边垂直风道加速，仅统计敲击频次，绝不读取按键内容）与智能久坐喝水提醒。

## 项目结构

```text
Cargo.toml                  Rust Workspace 根配置
crates/
  ledge-core/               领域模型、智能识别、设置存储、HTTP 捕获代理、超大 JSON 引擎与工具函数
  ledge-storage/            SQLite + FTS5 + 拼音检索 + Windows DPAPI 图片加密存储
  ledge-win32/              Win32 剪贴板监听、不抢焦点粘贴、顶岛定位穿透、输入节拍、系统监控与开机自启
apps/
  native/                   纯原生 Slint + winit + 共享 DX12 桌面主程序、UI 界面与内置角色资产
docs/
  custom-characters.md      自定义角色包开发与热加载规范
```

## 本地开发与构建

前置要求：Windows 10/11 x64、Rust (`rustup`)、Visual Studio C++ Build Tools (MSVC)。

```powershell
# 运行工作区全部单元测试
cargo test --workspace

# 编译 Release 版本
cargo build --release

# 启动
.\target\release\ledge-native.exe
```
