# 观影读记 · MediaLog RS

一款使用 **Rust** 重制的轻量级本地个人书影手账桌面应用——单文件免安装、零外部运行依赖、数据完全存于本地。

## 核心特性

- **七大作品类型**：电影、剧集、动画、漫画、轻小说、图书、游戏统一归档。
- **暖纸书影手账界面**：支持平铺/按题材书架视图、网格/列表切换、日间暖纸与夜间暗色主题、右侧抽屉详情页与快捷状态/评分修改。
- **在线元数据检索与补全**：内置豆瓣与 Bangumi 检索、粘贴条目链接一键抓取、封面本地缓存与批量补全。
- **多格式导入导出**：支持 CSV（含豆瓣/Goodreads/Letterboxd 常见表头与多编码自动识别）与 JSON 导入（含预览与去重策略）及一键导出。
- **数据统计与收藏**：按类型/状态/评分分布/年份/高频标签自动汇总，支持「特别喜欢」快捷视图与自定义题材管理。
- **极致轻量单文件**：后端采用 `Axum + Tokio + rusqlite (bundled SQLite)`，桌面壳采用 `tao + wry (WebView2)`，前端资源编译期静态内嵌，打包后单个 `.exe` 约 6.5 MB。

## 直接下载使用（Windows）

前往本仓库的 [Releases](https://github.com/Kirin0-ay/movie-diary-rs/releases) 页面下载 `观影读记-Rust.exe`，双击即可运行。

- 所有数据默认保存在可执行文件同级 `data/` 目录（`medialog.db`、`genres.json`、`covers/`）。
- 支持无头 Web 服务模式启动：

```powershell
.\观影读记-Rust.exe --no-window --port 8765 --data-dir .\my-data
```

## 从源码编译

需要安装 [Rust 工具链](https://rustup.rs/)（Windows 需 MSVC Build Tools）：

```powershell
.\build.ps1
```

脚本会自动运行 `cargo test` 单元测试、`cargo build --release` 并在 `dist\观影读记-Rust.exe` 生成单文件可执行程序。

## License

[MIT](./LICENSE)
