# 文件索引

按仓库相对路径记录现有职责。F 为职责，R 为强关联，A 为调用契约，S 为关键约束。

| 文件 | F | R | A | S |
| --- | --- | --- | --- | --- |
| `Cargo.toml` | 声明 Rust 应用构建边界 | `Cargo.lock`, `build.rs` | cargo build --locked | 发布程序取 Windows x64，辅助工具从运行目录启动 |
| `build.rs` | 将图标编入 Windows 可执行文件 | `resources/app.ico`, `Cargo.toml` | Cargo 构建脚本 | 图标变更触发重建。临时打包产物不触发资源编译 |
| `README.md` | 说明桌面应用和打包用法 | `FUNCTIONS.md`, `tools/build_dist.ps1` | 运行、设置和打包入口 | 区分标准包和可选的 Scrapling 兼容包 |
| `FUNCTIONS.md` | 记录用户可见功能 | `src/ui.rs`, `spec/README.md` | 界面与功能检查清单 | 不把未验证的目标放进已支持功能 |
| `spec/README.md` | 记录组件契约和验收标准 | `spec/file-index.md`, `spec/measurements.md` | 项目工程规格入口 | 兼容范围与实测证据分别记录 |
| `spec/file-index.md` | 保存人工编写的文件级 FRAS | `tools/verify_spec.py`, `spec/README.md` | 路径与 F/R/A/S 表 | R 使用可验证的仓库相对路径 |
| `spec/measurements.md` | 留存组件对照测量和样本范围 | `tools/measure_discovery.py`, `tools/verify_hls.py`, `tools/verify_dynamic.py` | 指标与复现命令 | 局部样本结论不得外推到所有链接 |
| `src/main.rs` | 启动 Windows GUI | `src/ui.rs`, `src/paths.rs` | Windows 入口 | 发布程序无控制台 |
| `src/browser_choice.rs` | 识别默认浏览器和登录状态读取错误 | `src/ui.rs`, `src/model.rs`, `src/core/media.rs`, `src/core/resolver.rs` | `system_default`, `BROWSERS`, `SessionIssue` | 默认浏览器取自 HTTPS 协议关联，错误提示使用所选浏览器的显示名称 |
| `src/audio_format.rs` | 识别类型、声道和可直存的音频参数 | `src/core/audio.rs`, `src/http_asset/transfer.rs`, `src/model.rs` | `inspect`, `AudioSource`, `AudioKind` | 轻量 MP3 路径确认相邻帧，PCM WAV 读取实际声道和采样位宽 |
| `src/audio_format/frame.rs` | 读取 MP3、ADTS 和 Dolby 音频帧头 | `src/audio_format.rs`, `src/core/segments/packed.rs`, `src/resource_format.rs` | `parse`, `pair` | 按真实帧长定位下一帧并比对参数，Dolby 声道计数包含 LFE |
| `src/resource_format.rs` | 匹配已知二进制文件、清单、网页和媒体的文件头 | `src/http_asset/probe.rs`, `src/http_asset/transfer.rs`, `src/audio_format.rs`, `src/matroska.rs` | `signature`, `FileSignature` | 只读取调用者提供的前缀，格式推断不替代后续清单或种子解析 |
| `src/ui.rs` | 维护输入、选择和任务状态 | `src/core.rs`, `src/model.rs` | `run` | 未确认的解析结果不得进入下载队列 |
| `src/model.rs` | 保存配置、解析结果和任务模型 | `src/ui.rs`, `src/core.rs` | `Config`, `WebScraping`, `Link`, `Task` | 旧配置采用新的抓取默认值，之后保存的两个抓取开关独立保留 |
| `src/page_resources.rs` | 给网页资源标注类型，分组并提取用户勾选的文件 | `src/model.rs`, `src/ui.rs`, `src/static_page.rs`, `src/resource_type.rs` | `category`, `prepare_choices`, `take_selected` | 默认折叠并取消勾选次要项，添加后保留剩余项原有的分组 |
| `src/core.rs` | 调度下载及组件准备 | `src/core/resolver.rs`, `src/bt.rs`, `src/ui.rs` | `Core`, `Event`, `TaskPatch` | 阻塞操作在工作线程，结果通过事件返回 |
| `src/core/resolver.rs` | 执行有界解析队列 | `src/routing.rs`, `src/http_asset.rs`, `src/static_page.rs`, `src/core/media.rs` | `start` 接收解析请求 | 每个请求串行选择后端，最多两项解析同时运行 |
| `src/routing.rs` | 规范化和分类输入链接 | `src/model.rs`, `src/core/resolver.rs`, `src/ui.rs` | `first_url`, `classify`, `kind`, `host_matches` | 主机使用标签边界，后缀仅取路径末段，保留签名查询和有效尾字符 |
| `src/http_asset.rs` | 提供 HTTP 客户端并调度直链传输 | `src/http_asset/probe.rs`, `src/core/resolver.rs`, `src/http_asset/transfer.rs` | `client`, `download`, `download_mp4`, `torrent_file` | 使用资源所属页面的 Referer，保留服务端附件文件名 |
| `src/http_asset/probe.rs` | 根据响应头和有界前缀判断资源 | `src/resource_format.rs`, `src/static_page.rs`, `src/core/audio.rs`, `src/mp4_metadata.rs` | `inspect`, `inspect_response`, `read_prefix` | 附件与明确媒体类型优先。校验部分响应的首偏移和长度，失败时用普通 GET 重试有界探测，复用已读的媒体元数据 |
| `src/http_asset/resume.rs` | 维护直链传输的暂存文件、验证器和排他锁 | `src/http_asset/transfer.rs`, `src/model.rs` | `Partial` | 暂存记录不写入明文 URL，只用强 ETag 和最终地址指纹验证 |
| `src/http_asset/transfer.rs` | 流式分段传输并发布普通文件或媒体 | `src/http_asset/resume.rs`, `src/resource_format.rs`, `src/core/progressive.rs` | `download_to`, `download_into` | 只追加匹配的范围，原先从文件头判断的类型须复验，完整下载后以重命名发布 |
| `src/static_page.rs` | 读取有界响应并解析 HTML 资源 | `src/http_asset.rs`, `src/static_page/feed.rs`, `src/routing.rs`, `src/dynamic_page.rs` | `scan`, `extract_with_network` | DOM、订阅与网络发现共享同一资源清单契约 |
| `src/static_page/feed.rs` | 提取 RSS、Atom 和 JSON Feed 的附件 | `src/static_page.rs`, `src/resource_format.rs`, `src/core/resolver.rs` | `extract` 接收最终 URL、已下载正文和可选字符编码 | 仅添加 HTTP(S) 附件，保留来源和签名，限制 XML 节点并拒绝 DTD |
| `src/resource_type.rs` | 统一识别 HTTP 响应和网页声明的资源类型 | `src/routing.rs`, `src/http_asset/probe.rs`, `src/static_page.rs`, `src/dynamic_page.rs`, `src/scrape.rs` | `mime_kind`, `declared_kind`, `observed_kind` | 浏览器响应的明确 MIME 优先，普通脚本、样式表及页面请求不自动列入 |
| `src/scrape.rs` | 选择抓取组件并合并资源清单 | `src/dynamic_page.rs`, `src/static_page.rs`, `tools/scrape-worker/main.py`, `src/core/resolver.rs` | `available`, `discover` | 正文与网络证据都交给 Rust 发现，支持旧版清单响应 |
| `src/dynamic_page.rs` | 发现脚本生成和网络加载的资源 | `src/dynamic_page/cdp.rs`, `src/static_page.rs` | `probe` | 最终网页 URL 决定来源页，导航与 DOM 读取均有限时 |
| `src/dynamic_page/browser.rs` | 创建一次性浏览器进程与临时配置 | `src/dynamic_page/cdp.rs`, `src/process.rs` | `open` | 保持浏览器沙盒，控制端口动态分配且限本机 |
| `src/dynamic_page/cdp.rs` | 管理 DevTools 连接和事件 | `src/dynamic_page/browser.rs`, `src/dynamic_page/proxy.rs` | `call`, `read` | 有界消息大小，按请求 ID 匹配响应 |
| `src/dynamic_page/proxy.rs` | 解析显式代理并处理认证挑战 | `src/dynamic_page/browser.rs`, `src/dynamic_page/cdp.rs` | `prepare`, `answer` | 只向同主机端口的代理挑战提供凭据 |
| `src/process.rs` | 启动无控制台的 Windows 辅助进程 | `src/dynamic_page/browser.rs`, `src/core/media.rs` | `command`, `capture`, `spawn_owned` | 元数据命令有超时与输出上限，Windows Job 负责进程树收尾 |
| `src/core/media.rs` | 适配 yt-dlp 的解析和下载 | `src/model.rs`, `src/routing.rs`, `src/core/transcode.rs`, `src/process.rs` | `probe`, `download` | 选择器保留用户已选的视频档位，X 编号视频的解析和下载都限定到同一附件 |
| `src/core/progressive.rs` | 探测直链 MP4 并调度下载和转换 | `src/routing.rs`, `src/http_asset/transfer.rs`, `src/core/transcode.rs`, `src/mp4_metadata.rs`, `src/core/segments/range.rs` | `probe`, `download` | 优先解析原生元数据，额外范围最多 128 KiB 且验证强 ETag，格式变化才启动 FFmpeg |
| `src/mp4_metadata.rs` | 解析自包含 MP4 的单视频轨高度、帧率及标题 | `src/core/progressive.rs`, `src/http_asset/probe.rs` | `locate`, `parse`, `read_at` | 验证原子大小、轨道处理器、本地数据引用与样本时间表，拒绝多视频轨及分片元数据 |
| `src/matroska.rs` | 读取 WebM 和 Matroska 的 EBML 元数据 | `src/resource_format.rs`, `src/http_asset/probe.rs`, `src/core/web_video.rs` | `container`, `inspect`, `Source` | DocType 决定容器，前缀必须有完整的 Info 和 Tracks，拒绝多视频轨和编码保护 |
| `src/core/web_video.rs` | 调度原始 WebM/MKV 保存及本地转换 | `src/matroska.rs`, `src/http_asset/transfer.rs`, `src/core/transcode.rs` | `probe`, `download` | 原始视频不启动辅助进程，转换只发布有效成品 |
| `src/core/audio.rs` | 探测音频直链，选择原始字节或本地转换 | `src/audio_format.rs`, `src/core/progressive.rs`, `src/core/transcode.rs`, `src/http_asset/transfer.rs` | `probe`, `download` | 优先内置头部探测，格式或声道变化才启动 FFmpeg，完成前保留暂存 |
| `src/core/hls.rs` | 调度 HLS 原生下载及兼容回退 | `src/core/media.rs`, `src/core/resolver.rs`, `src/model.rs` | `probe`, `download` | 兼容回退必须匹配选中的画质 |
| `src/core/hls/playlist.rs` | 读取 HLS 清单、解析轨道和片段范围 | `src/core/hls/master.rs`, `src/core/hls/keys.rs`, `src/core/hls/transfer.rs`, `src/core/segments.rs` | `probe`, `load`, `segments` | 相对地址按重定向后的清单解析，隐式范围沿用同 URI 上一段，探测不拉取密钥 |
| `src/core/hls/keys.rs` | 读取 HLS 密钥标签的实际作用范围 | `src/core/hls/playlist.rs`, `src/core/segments/encryption.rs` | `read`, `Rules::plan` | 区分初始化段与媒体段，保持轮换、隐式 IV 及 METHOD=NONE |
| `src/core/hls/master.rs` | 解析画质、组关联与默认音轨 | `src/core/hls/playlist.rs`, `src/core/hls/transfer.rs` | `levels`, `Selection::decode` | 每个画质按其音轨组选择，交织流保留旧地址格式 |
| `src/core/hls/transfer.rs` | 调度 HLS 下载、临时文件与转换 | `src/core/hls/playlist.rs`, `src/core/segments.rs`, `src/core/transcode.rs` | `download` | 音频导出跳过独立视频，共用限速，并在完成或失败后清理暂存 |
| `src/core/segments.rs` | 为 HLS 与 DASH 流式写入媒体分片 | `src/core/hls/transfer.rs`, `src/core/dash.rs`, `src/core/segments/range.rs` | `Part`, `Track`, `Transfer` | 合并索引分片的相邻请求，写入时仍逐段检查标记和长度，限速贯穿整个任务 |
| `src/core/segments/encryption.rs` | 只为所选轨道取得密钥并分块读取密文 | `src/core/hls/keys.rs`, `src/core/segments/cipher.rs`, `src/core/segments.rs` | `Key`, `Cipher`, `Protection` | 密钥响应严格为 16 字节，同一声明内复用，保留最后一块核验填充 |
| `src/core/segments/packed.rs` | 校验和拼接带 ID3 时间戳的 HLS 音频帧 | `src/core/segments.rs`, `src/core/hls/transfer.rs`, `src/audio_format.rs` | `copy`, `PackedAudio` | 校验跨段采样时钟、帧长度和音频参数，声道匹配的恒定码率 MP3 可直接保存 |
| `src/core/segments/cipher.rs` | 管理 Windows CNG AES-128 CBC 密钥与解密调用 | `src/core/segments/encryption.rs`, `Cargo.toml` | `AesKey` | 输入、输出和 IV 缓冲相互独立，退出时释放密钥句柄 |
| `src/core/segments/range.rs` | 发起分片或元数据范围请求并验证 HTTP 响应 | `src/core/segments.rs`, `src/core/dash/indexed.rs`, `src/core/progressive.rs`, `src/http_asset.rs` | `open_part`, `RangeSource` | 校验准确范围和传输编码，后续请求匹配同一地址、长度和可用的强 ETag |
| `src/core/dash.rs` | 调度 DASH 档位探测、分片和本地封装 | `src/core/dash/manifest.rs`, `src/core/segments.rs`, `src/core/transcode.rs` | `probe`, `download` | 选中的画质与档位 ID 必须一致，音频输出只取音轨 |
| `src/core/dash/manifest.rs` | 读取 MPD 的音视频轨、路径继承和寻址方式 | `src/core/dash/template.rs`, `src/core/dash/indexed.rs`, `src/core/segments.rs` | `load`, `Manifest`, `Representation` | 限制清单及寻址大小，同一时段只处理可确认的 fMP4 轨道 |
| `src/core/dash/template.rs` | 编译 DASH 模板并展开选中档位的分片 | `src/core/dash/manifest.rs`, `src/core/segments.rs` | `AddressTemplate` | 校验时间、重复次数及编号，只展开选中的轨道 |
| `src/core/dash/indexed.rs` | 读取并验证选中轨道的 SIDX，生成媒体范围 | `src/core/dash/manifest.rs`, `src/core/segments/range.rs` | `Indexed::new`, `track` | 校验盒边界、时标、初始偏移、分片长度与 HTTP 资源总长，隔离嵌套索引 |
| `src/core/gallery.rs` | 解析并保存图集 | `src/routing.rs`, `src/core/resolver.rs` | `note_ref`, `note_probe`, `download_note` | 站点专用重定向必须保持同族主机，图片候选按原图优先 |
| `src/core/transcode.rs` | 将已下载媒体转换为用户格式 | `src/core/media.rs`, `src/core/web_video.rs`, `src/model.rs` | `convert_output`, `convert_matroska`, `mux_tracks` | 原始媒体尽可能转封装，转换调用者在成功后发布成品 |
| `src/core/components.rs` | 准备 Windows 媒体工具 | `src/core.rs`, `tools/build_dist.ps1` | `install_components` | 缺失的运行库可以独立于普通文件路径安装 |
| `src/bt.rs` | 适配 BT 工作进程 | `tools/bt-worker/main.go`, `src/model.rs` | `probe`, `download` | 选择通过种子内部索引传递，同一 infohash 不得并发创建写任务 |
| `src/paths.rs` | 定位程序及数据根目录 | `tools/PortableLauncher.cs`, `tools/Setup.cs` | `root`, `bin`, `data` | 便携主程序位于 `data/app`，配置相对便携启动器 |
| `src/runtime.rs` | 按需准备便携版内置辅助程序 | `tools/PortableLauncher.cs`, `tools/build_dist.ps1`, `src/core.rs`, `src/bt.rs`, `src/scrape.rs` | `available`, `prepare` | 可用性检查不解包，同组加锁、流式校验后整体发布 |
| `src/home_messages.rs` | 加载随机首页文案 | `resources/home_messages.json` | `pick` | 自定义文件格式无效时保留原文件 |
| `src/shortcut.rs` | 创建 Windows 启动快捷方式 | `src/main.rs`, `src/paths.rs` | `install` | 便携模式由入口跳过 |
| `tools/scrape-worker/main.py` | 使用 Scrapling 获取正文和网络证据 | `src/scrape.rs`, `tools/scrape-worker/test_worker.py` | stdin 请求 JSON，stdout 返回 `capture-v1` | 只发送有界正文和成功响应的元数据，保留来源帧 |
| `tools/bt-worker/main.go` | 读取并分发单次工作请求 | `src/bt.rs`, `tools/bt-worker/transfer.go` | stdin JSON 与 stdout JSON 行 | stdin 关闭时取消任务 |
| `tools/bt-worker/go.mod` | 声明 BT 辅助进程的 Go 依赖 | `tools/bt-worker/go.sum`, `tools/build_dist.ps1` | go build -mod=readonly | anacrolix/torrent 依赖必须验证纯 v2 与文件选择回归 |
| `tools/bt-worker/main_test.go` | 校验本地 swarm 的分片验证与文件选择 | `tools/bt-worker/metadata.go`, `tools/bt-worker/transfer.go` | go test -mod=readonly | 测试使用本机节点与真实种子字节 |
| `tools/bt-worker/metadata.go` | 读取种子并验证文件清单 | `tools/bt-worker/main.go`, `tools/bt-worker/transfer.go` | `loadSpec`, `manifest` | 拒绝路径逃逸、符号链接及重名文件，保留种子文件索引 |
| `tools/bt-worker/transfer.go` | 验证并下载所选文件 | `tools/bt-worker/metadata.go`, `tools/bt-worker/main_test.go` | `run` | 共享分片所需数据不应写入取消选择的文件 |
| `tools/build_dist.ps1` | 打包两种 Windows 启动器 | `tools/build_scrape.ps1`, `tools/Setup.cs`, `tools/PortableLauncher.cs`, `src/runtime.rs` | `-Out` | 两个包使用同一载荷，附带分组文件的摘要和大小 |
| `tools/build_scrape.ps1` | 冻结网页辅助进程与许可 | `tools/scrape-worker/requirements-lock.txt`, `tools/build_dist.ps1` | `-Out`, `-Python` | 打包需包含浏览器驱动的数据文件 |
| `tools/PortableLauncher.cs` | 按版本准备便携目录并启动主程序 | `src/paths.rs`, `src/runtime.rs`, `tools/build_dist.ps1`, `tools/measure_startup.ps1` | 便携 exe | 通过文件映射只解包 GUI 和组件清单，相同路径的程序运行时拒绝覆盖 |
| `tools/Setup.cs` | 将运行文件安装到用户目录 | `src/paths.rs`, `tools/build_dist.ps1` | 安装 exe | 更新应保留用户配置 |
| `tools/measure_discovery.py` | 对照静态抓取实现的延迟和内存 | `src/static_page.rs`, `src/scrape.rs`, `tools/scrape-worker/test_worker.py` | `--baseline`, `--native-test`, `--capture`, `--fixture` | 核对资源类型和来源页，以冷进程采样整个进程树 |
| `tools/verify_dist.ps1` | 验证安装版和便携版的载荷 | `tools/build_dist.ps1`, `tools/PortableLauncher.cs`, `src/runtime.rs` | `-Out`, `-IncludeScrapling` | 校验两个载荷和索引中的各组件文件 |
| `tools/verify_portable_runtime.py` | 核验便携版冷启动与按需组件 | `src/runtime.rs`, `tools/PortableLauncher.cs`, `tools/verify_dist.ps1` | `--portable`, `--test-exe`, `--include-scrapling`, `--baseline` | 从真实便携 EXE 启动，验证实际路由、并发解包、缓存修复、更名和升级 |
| `tools/verify_hls.py` | 对照原生与兼容 HLS 并核验媒体属性 | `src/core/hls.rs`, `src/core/hls/transfer.rs`, `tools/measure_discovery.py` | `--bin`, `--test-exe`, `--samples` | 服务器验证签名参数、来源页及所选变体，ffprobe 验证输出 |
| `tools/verify_hls_aes.py` | 验证 AES-128 HLS、选轨、成品与开销 | `src/core/hls/keys.rs`, `src/core/segments/encryption.rs`, `tools/verify_hls.py` | `--bin`, `--test-exe`, `--samples` | 独立生成密文，核对 IV 和轮换、媒体摘要、密文错误与未选轨道的请求 |
| `tools/verify_hls_packed.py` | 对照 HLS 纯音频成品和组件开销 | `src/core/segments/packed.rs`, `tools/verify_hls.py`, `tools/verify_hls_aes.py`, `tools/verify_portable_runtime.py` | `--bin`, `--test-exe`, `--samples`, `--portable` | 独立生成分片边界和时间戳，核对音频字节、解码结果、回绕、异常清理和便携组件释放 |
| `tools/verify_hls_tracks.py` | 核验独立 HLS 音视频与选择完整性 | `src/core/hls/master.rs`, `src/core/hls/transfer.rs`, `tools/verify_hls.py` | `--bin`, `--test-exe`, `--samples` | 检查请求范围、默认音轨选择、TS 与 fMP4 的相对时间戳及视频 SHA256 |
| `tools/verify_dash.py` | 验证 DASH 点播的选轨、输出与进程开销 | `src/core/dash.rs`, `src/core/segments.rs`, `src/core/dash/indexed.rs`, `tools/verify_hls.py` | `--bin`, `--test-exe`, `--samples` | 核验签名、范围合并、轨道变更拒绝和兼容回退，ffprobe 和视频摘要核验成品 |
| `tools/verify_asset.py` | 验证原始字节传输、跨进程续传及故障恢复 | `src/http_asset/transfer.rs`, `src/http_asset/resume.rs` | `--test-exe`, `--mib` | 本地服务器记录 Range，比较成品 SHA256 并检查并发写入 |
| `tools/verify_mp4.py` | 验证 MP4 直链的路径、输出与开销 | `src/core/progressive.rs`, `src/mp4_metadata.rs`, `src/http_asset/transfer.rs` | `--bin`, `--test-exe`, `--samples` | 对照 Rust、ffprobe 与兼容路径的摘要，检查元数据位置、请求范围、版本变化及转换输出 |
| `tools/verify_web_video.py` | 验证 WebM/MKV 直链、原始输出和转换 | `src/core/web_video.rs`, `src/matroska.rs`, `src/core/transcode.rs` | `--bin`, `--test-exe`, `--samples` | 核对有无后缀、响应类型、轨道变化、原始摘要和转封装包摘要 |
| `tools/verify_audio.py` | 校验音频直链的原始字节、转换和性能 | `src/core/audio.rs`, `src/audio_format.rs`, `tools/verify_mp4.py` | `--bin`, `--test-exe`, `--samples` | 覆盖有后缀和无后缀地址、声道变化、可移除的辅助进程与 SHA256 |
| `tools/verify_sniff.py` | 核验模糊类型的路由、请求和成品 | `src/http_asset/probe.rs`, `src/resource_format.rs`, `src/core/resolver.rs` | `--bin`, `--test-exe`, `--samples` | 夹具限制前缀发送，检查错误范围、改版、原始字节和确切的辅助程序边界 |
| `tools/measure_startup.ps1` | 对照便携版首次启动与常驻开销 | `tools/PortableLauncher.cs`, `spec/measurements.md` | `-Baseline`, `-Candidate`, `-Samples` | 隔离目录交替测量，同时记录已解包的组件字节数 |
| `tools/verify_dynamic.py` | 验证动态发现和对照其进程开销 | `src/dynamic_page.rs`, `tools/scrape-worker/main.py` | `--test-exe`, `--baseline`, `--samples` | 同页校验 JS 资源、媒体 MIME、代理认证、错误与配置目录清理 |
| `tools/scrape-worker/test_worker.py` | 核验 Scrapling 组件及应用接入 | `tools/scrape-worker/main.py`, `tools/build_scrape.ps1`, `src/scrape.rs` | 本机 HTTP 样本、`SCRAPE_WORKER` 与 `JIUDOWN_TEST_EXE` | 验证静态和动态选择、响应类型、来源页和原始文件输出 |
| `tools/verify_spec.py` | 校验 FRAS 覆盖、引用和文件指纹 | `spec/file-index.md`, `spec/README.md` | check, baseline | 校验工具生成指纹，FRAS 的语义维护由人或代理完成 |
