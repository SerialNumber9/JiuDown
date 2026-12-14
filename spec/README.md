# JiuDown 工程规格

文件索引采用 AOCI 的 FRAS 方法。F 记录职责，R 记录必须联动检查的文件，A 记录调用契约，S 记录容易遗漏的约束。架构决策和验收条件写在本文件，文件级现状记录在 [FRAS 索引](file-index.md)。这是仓库内规格，采用和上游相同的字段语义。参考 [AOCI-CODE](https://github.com/aoci-spec/aoci-code) 与 [FRAS v2](https://github.com/aoci-spec/aoci-code/blob/main/spec/public/aoci-object-fras-v2.txt)。

维护时先运行 `python tools/verify_spec.py check`。检查变动文件的 FRAS 和强关联，更新索引后用 `python tools/verify_spec.py baseline` 刷新 [文件基线](file-baseline.json)，再执行 `check`。基线纳入源码、构建脚本和规格，对锁文件和资源仅记录指纹。用户数据、浏览器配置、构建缓存和发布产物各自保存，不进入源码基线。

## 目标

对用户提交且可访问的链接，优先用最小的适用组件找到可保存资源。每个新增协议或资源类型以独立适配器扩展。资源能否下载取决于实际访问权、协议、服务端是否提供可用资源及外部工具的支持范围。对于未知链接、过期资源、登录要求和 DRM，界面应明确报告可判断的原因。

## 发现和下载

1. 输入规范化保留查询参数与磁力参数。分类基于解析后的 scheme、主机、路径与来源，主机规则必须按域名边界匹配。
2. 本地种子、磁力、明确的远程种子优先走 BT。网页模式优先发现用户提交的页面资源。已确认的直链下载使用 HTTP 流。HLS 与 DASH 可按路径后缀、MIME 或清单文件头识别。常规有限点播使用原生清单与分片处理，其他媒体进入兼容解析。其他 HTTP 链接先取响应元数据，在已知通用类型或缺失 Content-Type 时读取最多 16 KiB。
3. 解析产生可选择清单，下载任务只接收已选资源。网页清单标注文件类型，按页面主体默认勾选主要内容，其他资源默认收起且未勾选。单项或批量入队时一并移走对应卡片，任务保留格式、清晰度和种子内的文件选择。下载阶段沿用解析结果，避免为下载重新启动抓取器。
4. 网页资源抓取和动态渲染默认关闭，由设置统一控制。启用资源抓取后，普通网页先检查静态 HTML 和响应类型，再按设置执行页面脚本。关闭动态渲染时仅从静态内容提取资源。关闭资源抓取时，普通媒体解析和直链下载仍可使用，媒体解析失败时也跳过网页资源回退。包含 Scrapling 的版本可优先选用其 HTTP 或浏览器抓取器。抓取器串行执行并按 URL 合并，优先保留所选抓取器返回的来源页。同类探测须受并发上限约束。
   X 帖子的编号视频链接在两种模式中都先验证对应附件的可播放格式，下载时沿用同一编号。网页资源模式将该附件作为主要内容，未能解析时显示视频错误。
5. HTTP 压缩包、图片、文档等输出原始字节。以同一链接、来源页和目录重试时，仅在强 ETag、最终 URL 和返回的字节范围都匹配时拼接暂存数据。完整下载后才公布文件路径。限制短时探测、页面及清单大小，支持状态、限速、失败重试。

HTML 资源发现覆盖声明的下载、媒体和字幕，以及可识别类型的嵌入文件、图标和媒体或字体预加载。静态发现只读取当前文档。浏览器成功响应的 MIME 和来源帧优先于 DOM 后缀推断，普通页面请求、脚本和样式表不自动列出。显式附件仍可列出。依据 [HTML 预加载和外部资源](https://html.spec.whatwg.org/multipage/links.html) 与 [HTML 嵌入元素](https://html.spec.whatwg.org/multipage/iframe-embed-object.html)。

## 组件评估

| 组件 | 边界及替换标准 |
| --- | --- |
| 链接路由 | Rust。纯规则和短时探测，独立于 UI 与实现细节 |
| 普通文件和静态网页 | 优先 Rust。复用 HTTP 栈，避免为每个文件启动解释器，比较资源抽取覆盖与进程峰值 |
| 网页兼容抓取 | Scrapling 的 HTTP 和浏览器抓取器通过一次性辅助进程接入。按需传入地址和代理，返回有界正文和响应证据，由 Rust 识别、去重并生成资源清单 |
| 动态网页 | Rust 或 Scrapling 启动本机 Edge 或 Chrome 的临时会话。读取渲染后的 DOM 和成功加载的资源 |
| yt-dlp | 拆开命令构造、提取结果与执行。用现有支持范围作为基线，原生实现只替换实际可验证的路径 |
| HLS | Rust 解析点播清单并选择同一 TS 或 fMP4 封装的音视频。支持交织流和独立音轨。保留精确选定的流、Referer 与字节范围，FFmpeg 从本地暂存文件封装或转换 |
| DASH | Rust 读取静态 MPD 中单时段的 fMP4 轨道，处理固定时长与时间线模板、`SegmentList` 的字节范围、`SegmentBase` 的单层 SIDX。复用 HLS 的流式分片传输，FFmpeg 从本地轨道封装或转换 |
| MP4 直链 | Rust 优先从有限的 MP4 容器元数据读取单轨视频画质。无法确认时由 ffprobe 限时复核，需浏览器 Cookie 时沿用兼容引擎。Rust 保存原始 MP4，格式变化时由 FFmpeg 本地转换 |
| WebM 和 Matroska 直链 | Rust 从 EBML 文件头确认容器和视频轨。保留原始文件时直接下载，改格式时由 FFmpeg 从本地文件转封装或转码 |
| 音频直链 | Rust 读取至多 16 KiB，核验可确认的 MP3、PCM WAV、FLAC、AC-3 和 E-AC-3。可按相邻 ADTS 帧识别无后缀 AAC。M4A、AAC、Ogg、Opus、AIFF 等容器用 ffprobe 读取音轨元数据。Rust 保存原始字节，格式或声道变化时 FFmpeg 从本地文件处理 |
| FFmpeg | 媒体合并与转码才需要。打包对比完整运行库与等效体积更小的构建 |
| BitTorrent | 保留 Go 引擎作为基线。元数据、数据传输、协议验证和进程入口分别维护，覆盖 v1、混合、纯 v2 和文件筛选 |
| 部署 | 安装版与便携版共享同一载荷。便携版首先解包主程序，按任务准备内置辅助工具，继续沿用配置和下载目录 |

## 验收

每个协议用可复现的本地样本验证。检查分类和启动的后端、输出字节或媒体属性、并发和异常时的收尾，并对照旧版本。性能报告记录包体积、冷启动、解析延迟、吞吐与各进程峰值工作集，说明样本、环境和未覆盖场景。语言替换需要同时证明功能覆盖及可复现的收益。

便携启动器读取 EXE 尾部的 ZIP，只展开界面程序、图标和组件索引。Rust 在组件调用入口才从同一个 EXE 流式展开 yt-dlp、FFmpeg、BitTorrent 或 Scrapling，校验文件长度和 SHA256 后按组发布目录。FFmpeg 和 ffprobe 共用依赖。每组按内容摘要缓存，并发首次使用须完成同一组的发布后再执行，失败可重试。启动器改名或迁移目录后，重新通过 EXE 启动可更新相对位置。依据 [.NET 映射视图](https://learn.microsoft.com/en-us/dotnet/api/system.io.memorymappedfiles.memorymappedfile.createviewstream?view=netframework-4.8.1)、[ZipArchive 偏移](https://docs.rs/zip/latest/zip/read/struct.ZipArchive.html#method.offset) 和 [Rust 文件锁](https://doc.rust-lang.org/std/fs/struct.File.html#method.lock)。

HLS 按 `AUDIO` 组关联独立音轨，优先选择唯一的 `DEFAULT`，其次是唯一的 `AUTOSELECT` 或组内仅有的一条音轨。无独立 URI 的音轨沿用变体中的交织轨。独立音视频本地封装时统一平移到零点，保留两条轨道的相对时间戳。音频输出在有独立音轨时跳过视频请求。依据 [RFC 8216](https://www.rfc-editor.org/rfc/rfc8216.html) 和 [FFmpeg 时间戳选项](https://ffmpeg.org/ffmpeg-formats.html)。

如果视频和纯音频变体都未指定音轨组，导出 MP3 或 WAV 优先取带宽最高的纯音频变体。导出视频继续使用所选画质的交织音频。已保存的档位继续接受普通 URL 和旧版的双轨选择记录。

HLS 原生路径支持清单提供标准密钥地址的 AES-128 点播分片。每个分片按显式 IV 或媒体序号独立解密，验证密文长度、PKCS#7 填充和解密后的容器。启用 AES-128 时，受保护的初始化段要求显式 IV。密钥只在所选轨道的下载期间保留在内存中。在 Windows 上使用 CNG 流式处理，进程内缓冲与分片长度无关。[Windows BCryptDecrypt](https://learn.microsoft.com/en-us/windows/win32/api/bcrypt/nf-bcrypt-bcryptdecrypt)

单独输出 HLS Packed Audio 时，逐段读取 ID3v2.3 或 v2.4 的 PRIV 时间戳，按帧校验 ADTS AAC、Layer III、AC-3 或独立 E-AC-3 流。90 kHz 时间戳与首段起累计的采样数相符时可跨越 33 位回绕。单个标签上限为 64 KiB。遇到附加标签、独立 MP3 文件索引、音频参数变化或需要与视频同步时进入兼容处理。声道匹配的恒定码率 MP3 可直接发布，其余音频在本地封装或转换。[RFC 8216 第 3.4 节](https://www.rfc-editor.org/rfc/rfc8216.html#section-3.4)

HLS 直播、独立视频组、默认音轨不明确、不同容器混用、样本级或其他保护方式、初始化段变化及不连续时间戳交给兼容引擎。兼容重试需匹配相同画质。Range 传输验证状态、范围和实际字节数，输出完成前只写暂存文件。依据 [RFC 8216 EXT-X-KEY](https://www.rfc-editor.org/rfc/rfc8216.html#section-4.3.2.4) 和 [RFC 8216 密钥格式](https://www.rfc-editor.org/rfc/rfc8216.html#section-5)。

DASH 以最终 MPD 地址为基准处理逐层 `BaseURL`。选择视频后按档位 ID 与画质复核清单，只请求选中的视频及音频轨。解析限制清单、重复分片数量与寻址计划的大小，拒绝外部 XML 定义。多时段、非零时间偏移、多个音轨组、嵌套索引和需要 Cookie 的清单由兼容引擎探测或下载。依据 [DASH-IF Timing Model](https://dashif.org/Guidelines-TimingModel/)。

索引轨道在下载阶段读取选中轨道的 SIDX，校验版本、范围、分片数量与媒体长度。合并相邻分片时每次最多 4 MiB，超过 4 MiB 的单个分片沿用原范围。合并读取仍逐段核验媒体边界。后续请求沿用索引响应的最终地址，并核对完整长度。服务器提供强 ETag 时，通过 `If-Match` 约束后续请求；版本变化时终止当前下载。依据 [DASH-IF 索引寻址](https://dashif.org/Guidelines-TimingModel/#indexed-addressing) 和 [RFC 9110 If-Match](https://www.rfc-editor.org/rfc/rfc9110.html#name-if-match)。

直链音频解析区分原始文件与导出设置。确认 MP3 或 PCM16 WAV 与导出格式及声道一致时，下载阶段校验参数后直接发布原始字节。原始音频可保留源格式及声道，文件名以实际容器扩展名结尾。转换在同一目标卷暂存，成品生成后再移动到保存目录。需浏览器 Cookie 或无法确认格式的链接走兼容解析。代理可用于 Rust 文件头探测，外部元数据探测沿用无显式代理的路径。

MP4 原生元数据识别复用 16 KiB 文件头探测。对明确的 MP4 直链，已确认有强 ETag 时可单独读取缺少的电影元数据，验证最终 URL、字节范围及长度。只接受完整、非分片、有一条视频轨且样本表明确的自包含 MP4。清晰度以视频样本描述为基础，高帧率按样本数及解码时长判定。异常、无法确认的文件、非 MP4 媒体由现有路径继续处理。依据 [Apple 原子格式](https://developer.apple.com/documentation/quicktime-file-format/atoms)、[视频样本描述](https://developer.apple.com/documentation/quicktime-file-format/video_sample_description) 和 [样本时间表](https://developer.apple.com/documentation/quicktime-file-format/time-to-sample_atom)。

WebM 和 Matroska 最多读取 16 KiB，从 EBML DocType、Segment 的 Info 和 Tracks 识别容器、视频高度和帧时长。单视频轨可直接保存原始字节，发布前复验容器与轨道信息。转换从本地文件选择首条视频和可用音轨，支持兼容的 H.264 和 AAC 或 MP3 流直拷。只有确认含音轨的文件可选择音频格式。未确认的容器、复杂轨道和需要浏览器 Cookie 的链接继续走兼容路径。依据 [EBML](https://www.rfc-editor.org/rfc/rfc8794.html)、[Matroska](https://www.rfc-editor.org/rfc/rfc9559.html) 和 [WebM 容器指南](https://www.webmproject.org/docs/container/)。

HTTP 文件头探测接受从偏移零开始且长度一致的部分响应。服务端忽略范围并返回完整响应时，也只读取探测上限。复用请求的来源页、签名和已经解析的音频参数。普通文件仅使用识别出的签名补齐缺失或通用后缀，发布前复验签名。已确认的附件保留服务器声明的文件名。依据 [RFC 9110 Range 响应](https://www.rfc-editor.org/rfc/rfc9110.html#name-content-range) 和 [WHATWG 文件签名](https://mimesniff.spec.whatwg.org/)。

RSS 和 Atom 读取订阅附件及 Media RSS 媒体元素，JSON Feed 读取各条目的 `attachments`。解析沿用页面资源的 4 MiB 和 500 项限制，对 XML 禁用 DTD，基于最终响应 URL 和继承的 `xml:base` 解析相对路径。允许 HTTP(S) 附件并保留用于下载的 Referer。解析阶段只读取提交的订阅，跳过文章、分页及附件本身。普通 XML 和 JSON 保留原始文件路径。依据 [RSS 2.0](https://www.rssboard.org/rss-specification)、[Atom](https://www.rfc-editor.org/rfc/rfc4287.html)、[Media RSS](https://www.rssboard.org/media-rss) 和 [JSON Feed 1.1](https://www.jsonfeed.org/version/1.1/)。

动态抓取只在用户启用时启动独立浏览器。DOM 和网络事件共享资源上限，网络资源使用所属页面或嵌入帧的 Referer。Rust 控制通道绑定回环地址，由它向匹配的代理挑战提供凭据，并在超时或结束后回收临时进程与配置目录。依据 [Chromium Headless](https://developer.chrome.com/docs/automation-and-testing/headless) 和 [Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/)。
