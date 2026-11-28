# YouTube 插件（`community.youtube` · Protocol 2 / ABI 2）

面向 [Iris](https://github.com/Alpenl/iris)（`v0.0.3+`）的**独立 Wasm 沙箱插件**，完全基于公开的 `iris-plugin-sdk` 构建，零主体代码侵入。

## 核心特性

1. **双后端多客户端容灾流解析**：
   - 默认走原生 **YouTube InnerTube 多客户端级联**（`ANDROID_VR` 免 JS 签名直出 4K60 VP9/AV1 分轨流 → `IOS` 客户端与自适应 HLS → 已登录 `WEB` 客户端 → 自动回退 **Piped / Invidious** 实例）。
   - 支持切换为优先使用公共或局域网自建的 **Piped / Invidious** 实例；配置内网地址（如 `http://192.168.1.x:3000`）时，自动接入 Iris 宿主的 `OriginLookup` + `RequestOrigin` 私网授权闭环（局域网地址自动直连不绕行代理）。
2. **最高 4K60 音画分轨与直播 HLS**：
   - 点播视频通过 `DirectHttp` 主视频流 + 多语言/原声 `Attachment` 独立高码率 Opus/AAC 音轨合成播放，并提供画质/编码切换菜单（`4K60` / `2K` / `1080P` / `720P` / `纯音频`）。
   - 直播间自动走 `hlsManifestUrl` 受控回环重写播放。
3. **链接直达与六大媒体源**：
   - 侧栏内置：`首页与搜索`（支持视频/直播/片单/频道类型筛选与游标翻页）、`热门趋势`、`订阅动态`、`收藏与片单`（支持展开 `PL...` / 稍后观看 / 点赞片单及 `UC...` 频道目录）、`观看历史`、`正在直播`。
   - 注册 `url_patterns`：在 Iris 中按 `Ctrl+U` / `⌘U`（打开网络地址）粘贴 `youtube.com/watch?v=...`、`youtu.be/...`、`youtube.com/shorts/...`、`youtube.com/live/...` 即可直接起播。
4. **播放增强全家桶（`media_enhance`）**：
   - **多语言字幕**：自动抓取 YouTube `json3` / XML / VTT 字幕并在沙箱内清洗转换为标准 UTF-8 WebVTT 临时产物挂载。
   - **视频章节 + Most Replayed 高能热力条**：同时解析视频简介时间戳章节、`/youtubei/v1/next` 官方章节面板与高频重播热力图曲线。
   - **SponsorBlock 跳过区间**：自动拉取并去重合并赞助商广告、片头、片尾、三连提醒等区间，渲染在进度条上供一键跳过。
5. **系统凭据库安全登录（`secrets`）**：
   - 支持直接粘贴浏览器 `Cookie`（含 `SAPISID` / `__Secure-3PAPISID`，插件内置纯 Rust SHA-1 动态计算 `SAPISIDHASH` 鉴权头）、Netscape `cookies.txt` 导出文本，或 OAuth `Bearer` 令牌；所有凭据均加密保存在 macOS Keychain / Windows 凭据管理器中。

## 安装方式

1. 前往本仓库 **Releases** 页面下载最新版的 `community.youtube.irisplugin`（并提供 `SHA256SUMS` 校验）。
2. 打开 **Iris → 设置 → 插件 → 安装插件包**，选择 `community.youtube.irisplugin` 并确认权限审查。
3. 若处于代理或透明网关（TUN / Fake-IP）网络环境，Iris `v0.0.3+` 内核已内置系统/自定义代理（`HTTP CONNECT` / `SOCKS5h`）与受限域名自动 DoH 解析，无需插件额外配置。

## 本地开发与可重现打包

```bash
# 1. 运行完整单元测试与宿主契约校验
cargo test --locked

# 2. 编译 Wasm 并执行双次可重现校验打包
rustup target add wasm32-unknown-unknown
python3 -B package.py --locked --verify-reproducible --versioned-copy
```

构建产物输出至 `dist/community.youtube.irisplugin` 与 `dist/SHA256SUMS`。

## 许可证

采用 `MIT OR Apache-2.0` 双重许可发布。
