# 组件实测

## 静态网页发现

在本机 Windows 上，旧便携版内置 Scrapling 与新的 Rust release 测试程序各启动 7 次，请求同一个本地 HTTP 重定向样本。每次都比对最终页面标题及 10 项资源的 URL 和类型。用 5 ms 间隔采样进程树工作集之和，按每次运行峰值取中位数。

| 实现 | 冷进程端到端中位时间 | 进程树峰值工作集中位数 |
| --- | ---: | ---: |
| 旧 Scrapling 单文件辅助进程 | 3388.3 ms | 71.1 MiB |
| Rust 原生静态解析 | 65.8 ms | 11.4 MiB |

时间包括启动进程、请求、提取和退出。样本用于比较静态解析路径的开销，无法代表真实网站网络延迟、浏览器开销或 GUI 总内存。工作集为采样值，其中共享页面可能重复计入。Rust 计时从测试进程启动，实际应用使用进程内调用。

用 `cargo test --release --locked --no-run` 构建测试程序，再执行 `python tools/measure_discovery.py --baseline <旧抓取组件> --native-test <测试程序>`。测量脚本需要 psutil。

## 动态网页抓取

旧版抓取 EXE 曾由 104,762,276 字节降至约 61.5 MB，保留 Patchright 驱动。当前标准包由 Rust 直接控制本机浏览器，Scrapling 保留为可选组件。

在同一台 Windows 机器上，用 Edge 分别运行原生和 Scrapling 路径各 5 次。本地页面经过重定向，用脚本插入有签名参数的 PDF 链接，并加载一个 MP4 和一个无扩展名的 HLS。两条路径均发现 PDF 与 MP4，原生路径还识别出 HLS。按 5 ms 间隔采样整个进程树的工作集。

| 路径 | 发现到返回的耗时中位数 | 进程树峰值工作集中位数 |
| --- | ---: | ---: |
| Scrapling + 浏览器 | 5662.63 ms | 683.55 MiB |
| Rust + 浏览器 | 2555.75 ms | 486.46 MiB |

额外验证跨站嵌入框架的媒体及来源页、HTTP 代理认证、404、空页面和临时配置清理。此对照仅覆盖本地样本，跨站点兼容与浏览器真实页面内存会随页面变化。使用 `python tools/verify_dynamic.py --test-exe <release 测试程序> --baseline <Scrapling EXE> --samples 5` 复现。表中是历史对照，当前 Scrapling 路径也会用 MIME 识别无扩展名的 HLS，并忽略失败的媒体请求。

在 [hls.js 公开演示页](https://hlsjs.video-dev.org/demo/) 加载公开测试流时，原生抓取发现了页面实际请求的 HLS 主清单及清晰度子清单。这次只核验发现结果。

## Windows 发布包

| 产物 | 原 Scrapling 版 | 首轮重构 | HLS 与启动器更新 | 原生动态抓取标准包 |
| --- | ---: | ---: | ---: | ---: |
| 安装版 | 219,901,440 字节 | 177,098,240 字节 | 177,153,024 字节 | 116,177,920 字节 |
| 便携版 | 219,897,344 字节 | 177,094,656 字节 | 177,149,440 字节 | 116,174,336 字节 |

两个 EXE 的 SHA256 符合 `dist/SHA256SUMS.txt`，内部 ZIP 摘要一致。

标准便携包从空目录启动通过。包内也核验了运行库和可选抓取组件的状态。用同一源码构建的 Scrapling 兼容版另行校验，其产物保存在 `TEMP/native-browser-compat-dist`。

接入 Scrapling 时，安装版为 177,264,640 字节，便携版为 177,261,056 字节。与上一阶段的轻量包相比，每个 EXE 增加约 58 MiB。各做一次隔离目录冷启动时，轻量便携版与含组件的便携版分别为 2.64 s 和 2.75 s，应用空闲工作集均约 79 MiB，采样时均没有下载或抓取子进程。一次启动用于验证可运行及按需启动。

加入原生 DASH 后，安装版为 177,328,640 字节，便携版为 177,325,056 字节。新旧便携版各做一次隔离启动，程序空闲工作集分别约为 79.2 和 79.0 MiB，采样时均没有下载或抓取子进程。

加入原生 SIDX 后，两个 EXE 各增加 9,216 字节。新旧便携版各做一次隔离启动，新版空闲工作集为 79.09 MiB，旧版为 79.13 MiB，采样时均没有下载或抓取子进程。

加入 HLS 独立音轨后，两个 EXE 各增加 7,680 字节。新版便携版隔离启动时的空闲工作集为 79.17 MiB，采样时没有下载或抓取子进程。

加入直链音频后，两个 EXE 各增加 8,704 字节。新版便携版隔离启动时的空闲工作集为 79.18 MiB，采样时没有下载或抓取子进程。

加入无扩展名资源识别后，安装版和便携版分别增加 5,632 与 6,144 字节。新版便携版单次隔离启动后的空闲工作集为 79.22 MiB，采样时没有下载或抓取子进程。

## 便携启动器常驻开销

使用相同 ZIP 载荷，将等待版与交接退出版在隔离目录各冷启动 5 次。两组主程序的空闲工作集中位数均约 79 MiB。等待版启动器另占约 197 MiB 工作集，交接退出版每次采样时均已退出。两组均未观察到主程序在空闲时启动下载组件。

到启动日志的中位数分别为 3.57 s 和 3.28 s，单次最长分别为 20.89 s 和 14.40 s。冷启动受系统负载和解压波动影响，本对照主要验证常驻进程的去除。工作集可包含映射的载荷页，数值不等同于私有提交内存。

用 `tools/measure_startup.ps1 -Baseline <等待版> -Candidate <退出版> -Samples 5` 复现。

## HLS 点播

同一个本地二档清单分别走 Rust 和 yt-dlp。每条路径用 release 测试程序启动 5 次，完整下载 180P 的三个 TS 片段并输出 MP4。服务端核对签名参数与来源页。ffprobe 核对 180P、双声道、约三秒时长。

| 路径 | 解析到成品的中位时间 | 进程树峰值工作集中位数 |
| --- | ---: | ---: |
| yt-dlp 兼容路径 | 4264.35 ms | 124.91 MiB |
| Rust + FFmpeg 本地封装 | 169.18 ms | 41.34 MiB |

原生和兼容路径输出的 180P 视频解码后 SHA256 一致。另外验证 FLV、单声道 MP3、单声道 WAV 以及用无扩展名地址和四次 Range 请求获取共享初始化段与 fMP4 分片。故意让服务端返回不同范围后，任务失败且未留下输出或临时文件。此对照包含组件启动及本地封装，三个片段的小样本无法证明跨网络或长视频的吞吐。

运行 `python tools/verify_hls.py --bin <运行库目录> --test-exe <release 测试程序> --samples 5` 可复现。

### HLS 独立音轨

同一个本地 180P fMP4 视频和默认 AAC 音轨，各走 5 次发布测试。原生路径的中位耗时为 132.51 ms，yt-dlp 为 4197.69 ms。进程树峰值工作集的中位数分别为 40.55 和 124.50 MiB，解码后的视频 SHA256 一致。TS 测试人为增加音轨起始偏移，经本地封装后与原始两轨时间差相符，并检查起点归零。另核验单声道 WAV 只请求默认音轨，未发起其他音轨或视频请求。

用 `python tools/verify_hls_tracks.py --bin <运行库目录> --test-exe <release 测试程序> --samples 5` 复现。

对 Apple 的公开样本识别到 270P 至 1080P 的 6 个档位，并导出完整 600 秒单声道 MP3。完整下载 270P MP4 后，ffprobe 确认视频为 H.264、独立音轨为六声道 AC-3。归一化后的音轨从 0 秒起，视频从 0.033333 秒起，两轨原有时间差保留。样本见 [Apple 公开 Bip Bop 清单](https://devstreaming-cdn.apple.com/videos/streaming/examples/img_bipbop_adv_example_fmp4/master.m3u8)。

## HTTP 续传与 MP4 直链

本地 256 MiB 文件完整下载用时 1312.78 ms，测试进程峰值工作集 13.12 MiB。第一次传输保留 192 MiB 后退出，重启测试进程只补传 64 MiB，用时 411.99 ms，峰值 12.65 MiB，输出 SHA256 一致。验证了资源更新、弱 ETag、分段响应、错误范围、重定向目标变化和并发写入。计时受本地磁盘和系统负载影响。

普通 MP4 样本保留查询参数及 Referer，用 release 测试程序各跑 5 次。Rust 与 yt-dlp 的输出和输入文件 SHA256 一致。Rust 加 ffprobe 的耗时及进程树峰值工作集中位数为 151.02 ms、38.68 MiB，兼容路径为 3694.87 ms、115.97 MiB。样本为本地短视频，并额外核验无扩展名的 MP4 按 MIME 路由和 WAV 转换。

使用 `python tools/verify_asset.py --test-exe <release 测试程序> --mib 256` 和 `python tools/verify_mp4.py --bin <运行库目录> --test-exe <release 测试程序> --samples 5` 复现。

## 无扩展名资源

同一份本地 PDF 分别用通用二进制类型和明确响应头各跑 5 次。从解析到保存的中位时间分别为 68.26 ms 和 62.12 ms，进程树峰值工作集的中位数分别为 11.85 MiB 和 11.80 MiB。通用类型多一次有界 GET，两个路径均保留原始字节。

总共核验 18 个场景，覆盖 PDF、PNG、ZIP 原始字节、扩展名补全、拒绝发布改版后的不同类型、GET-only、错误 Content-Range 和忽略 Range 的服务器。另验证错误标为纯文本的 HTML 继续发现链接，HLS、DASH、MP3、MP4 进入对应解析器，v1 及纯 v2 种子进入种子路由。普通 M3U 和未知二进制可保存原始字节。音频、HLS、DASH、HTTP 续传及 BT 工作进程的回归通过。

使用 `python tools/verify_sniff.py --bin <运行库目录> --test-exe <release 测试程序> --samples 5` 复现。Range 忽略夹具只发送前 16 KiB 并等待后续完整下载请求，以验证探测能在剩余响应体尚未发送时结束。

## 音频直链

通过本地 HTTP 对同一双声道 MP3 各测试 5 次。原生路径的解析至成品中位耗时为 56.86 ms，yt-dlp 为 3714.13 ms。进程树峰值工作集中位数分别为 11.88 MiB 和 120.69 MiB。两条路径的成品经复测与源文件字节一致。该对照衡量本地样本及组件启动开销。

核对 MP3、WAV、FLAC、M4A、AAC、Opus、Ogg、AIFF 的导出与源文件 SHA256。MP3、WAV 和 FLAC 的直存样本在音频工具缺席时通过；另测同格式 MP3 双声道转单声道、FLAC 转 WAV、WAV 封装 MP4，以及解析后变更声道时清理暂存。无扩展名的 WAV、FLAC 和 M4A 按 MIME 路由，普通文件续传与 MP4 直链回归通过。

使用 `python tools/verify_audio.py --bin <运行库目录> --test-exe <release 测试程序> --samples 5` 复现。另对 MDN 公开双声道 MP3 测试纯 Rust 路径，39,868 字节的输出与源文件 SHA256 一致。样本见 [MDN 音频示例](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Elements/audio)。

## DASH 点播

在本机 Windows 上，用同一段三秒视频生成两档画质和独立 AAC 音轨。用 release 测试程序各启动 5 次，选择 180P，解析带签名的 MPD、获取分片并输出 MP4。用 5 ms 间隔采样进程树工作集。

| 路径 | 解析到成品的中位时间 | 进程树峰值工作集中位数 |
| --- | ---: | ---: |
| Rust 分片传输加 FFmpeg 本地封装 | 145.12 ms | 40.62 MiB |
| yt-dlp 兼容路径 | 4241.64 ms | 124.55 MiB |

两者解码后的视频 SHA256 一致。额外核验无扩展名 MPD 重定向、签名查询与 Referer、按编号仅取音轨生成单声道 WAV、按字节范围取两条轨道、错误 Range 返回且不留下成品或暂存文件。共用的 HLS 分片传输也用 TS 和 fMP4 样本回归。计时包含启动与本地封装，样本不代表公网或长视频吞吐。

使用应用的原生解析入口检查 dash.js 参考播放器的 Big Buck Bunny 公共清单，识别到 180P 至 2160P 的 8 个不同分辨率。这次只核验清单解析。测试流见 [DASH-IF 参考播放器源码](https://github.com/Dash-Industry-Forum/dash.js/blob/development/samples/dash-if-reference-player/index.html)。

使用 `python tools/verify_dash.py --bin <运行库目录> --test-exe <release 测试程序> --samples 5` 复现。清单边界参考 [DASH-IF Timing Model](https://dashif.org/Guidelines-TimingModel/) 。

### DASH 索引寻址

给同样的本地 180P 测试视频和 AAC 音轨各写一份带全局 SIDX 的 fMP4。发布测试程序各跑 5 次，原生路径从解析到成品的中位耗时为 121.11 ms，进程树峰值工作集中位数为 40.10 MiB。yt-dlp 为 4237.86 ms、124.41 MiB。原生路径每条轨道请求索引、初始化和合并媒体范围各一次，解码后的视频 SHA256 一致。

以本地服务端确认带强 ETag 的索引轨道通过 `If-Match` 下载。故意改版或损坏合并范围中的后续分片时，任务失败且不留下成品或暂存文件；无效索引可走兼容路径，仍输出选定的 180P。使用上面的 `verify_dash.py` 复现。

原生路径还实际下载了公开 Tears of Steel 样本的索引音轨。ffprobe 确认成品为 734.12 秒的单声道 MP3。这是公网音频完整性检查，耗时与本地对照分开。样本见 [公开 MPD](https://dash.akamaized.net/dash264/TestCasesHEVC/1a/1/TOS_OnDemand_HEVC_MultiRate.mpd)。

## 订阅附件发现

本地重定向样本用实际解析队列核验 RSS 2.0。客户端完成两次 HEAD 和两次 GET（各含一次 302），保留附件的签名查询和最终订阅地址，未向附件源发送请求。单元测试覆盖 Atom 命名空间、Media RSS、JSON Feed、普通 XML 和 JSON 直链、DTD 拒绝及 500 项上限。

用 `cargo test --locked` 复现订阅测试。本次也使用现有 HTTP 样本回归了 18 种内容识别场景及直链音频下载。测试均使用回环测试服务。

两份含 Scrapling 的 EXE 均比上版增加 13.5 KiB。首次冷启动抽测为旧版 3.12 s、新版 5.47 s。三组交替复测的中位数为旧版 2.98 s、新版 2.70 s，应用空闲工作集分别为 79.32 MiB 和 79.16 MiB。两版抽测时均无应用子进程。使用 `tools/measure_startup.ps1` 在空目录中复现。

## Rust 读取 MP4 元数据

本机用 release 测试程序各运行 5 次。样本为 180P、60 fps 的 3 秒 H.264/AAC MP4。对照组仍由 Rust 下载，分别用 Rust 或 ffprobe 探测；另跑原 yt-dlp 路径。表内是包括冷进程启动、解析和完成保存的中位耗时，内存为每 5 ms 采样的进程树峰值工作集中位数。

| 样本 | 元数据路径 | 耗时 | 峰值工作集 |
| --- | --- | ---: | ---: |
| 前置元数据 | Rust | 58.65 ms | 11.91 MiB |
| 前置元数据 | ffprobe | 111.78 ms | 36.14 MiB |
| 前置元数据 | yt-dlp | 3927.24 ms | 115.14 MiB |
| 尾部元数据 | Rust | 71.82 ms | 11.96 MiB |
| 尾部元数据 | ffprobe | 201.65 ms | 38.48 MiB |

确认标题和高帧率标记、原始字节 SHA256、无扩展名且通用 MIME 的地址、签名查询、Referer 和 WAV 输出。额外范围以强 ETag 约束，服务端返回 412 或首个响应没有强 ETag 时由 ffprobe 复核。回退仍有一次前缀探测的开销。测试使用回环服务，远程 RTT 和大文件的元数据大小会影响结果。

移除探测辅助程序后，原生解析还通过了 MDN 公开 MP4 的解析检查。公网样本只用于验证路由和元数据读取。[MDN 视频示例](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Elements/video#try_it)

包含 Scrapling 的新版安装版为 177,376,768 字节，便携版为 177,373,184 字节。一次隔离目录启动检查中，新旧便携版分别为 2.61 s 和 2.80 s，空闲工作集均约 79 MiB，测试期间应用没有启动下载或抓取子进程。

用 `python tools/verify_mp4.py --bin <运行库目录> --test-exe <release 测试程序> --samples 5` 复现。

## 便携版按需解包

在本机 Windows 上，旧版和新版均内置 Scrapling。用独立空目录各进行 5 次首次启动，隔轮交替测试，从启动 EXE 计时到应用写出启动日志。

| 指标 | 启动时解包所有组件 | 首次使用时解包 |
| --- | ---: | ---: |
| 冷启动耗时中位数 | 2.66 s | 1.00 s |
| 空闲应用工作集的中位数 | 79.16 MiB | 79.23 MiB |
| 完成启动时已写入的组件文件 | 300,642,130 B | 0 B |
| 便携 EXE 大小 | 177,373,184 B | 177,404,643 B |

用最终包在回环 HTTP 服务核验普通文件下载、BT 种子、yt-dlp 媒体解析和 Scrapling 抓取。FFmpeg 测试从两个不同进程同时首次调用，检查合并工具及 ffprobe 可运行，删除一项后确认缓存可以重建。核对每组缓存的 SHA256，测试 EXE 改名和旧版原地升级对用户文件的保留。需要辅助工具的任务在该组首次使用时承担解包开销。

使用 `tools/measure_startup.ps1 -Baseline <旧便携包> -Candidate <新便携包> -Samples 5` 和 `python tools/verify_portable_runtime.py --portable <新便携包> --baseline <旧便携包> --test-exe <测试程序> --include-scrapling` 复现。

## WebM 和 Matroska 直链

在本机 Windows 上，用同一段 180P、60 fps、2 秒的 VP9/Opus WebM 对照原生路径和旧 yt-dlp 路径。发布测试程序各运行 5 次，两条路径保存的文件均与 HTTP 原始字节一致。记录从冷进程启动到保存完成的中位耗时，进程树峰值工作集按 5 ms 间隔采样。

| 直链路径 | 中位耗时 | 峰值工作集的中位数 |
| --- | ---: | ---: |
| Rust 读取元数据并保存 | 55.63 ms | 11.98 MiB |
| yt-dlp 解析和下载 | 3700.82 ms | 115.78 MiB |

原生样本在解析和保存时移除了媒体辅助程序。回环服务核验了视频后缀、无后缀的 MIME 路由、无后缀且通用 MIME 的 MKV、签名参数、Referer、无音轨 WebM 和资源变化时的拒绝发布。转换核验 WebM 到 H.264/AAC MP4、MKV 中 H.264 流原样转封装到 FLV，以及 WebM 到双声道 PCM WAV。使用 `python tools/verify_web_video.py --bin <运行库目录> --test-exe <发布测试程序> --samples 5` 复现。

## 统一网页资源发现

旧 Scrapling 组件在辅助进程内生成清单。新版将有界正文和浏览器响应证据交给 Rust。用同一个发布测试程序运行两种组件，按交替顺序各运行 5 次，对照重定向的小页面及约 1.2 MiB 的密集 HTML。每次核对同样的 10 项 URL、类型和 Referer。进程树每 5 ms 采样，表中为中位数。

| 静态样本 | 旧耗时 | 新耗时 | 旧峰值工作集 | 新峰值工作集 |
| --- | ---: | ---: | ---: | ---: |
| 重定向小页面 | 2298.1 ms | 2348.6 ms | 89.2 MiB | 89.0 MiB |
| 约 1.2 MiB HTML | 2350.5 ms | 2308.1 ms | 94.7 MiB | 94.4 MiB |

用打包版组件核验嵌入式 PDF、图标、字体、外部字幕、GBK 正文、签名 URL 和 500 项清单上限。实际浏览器在跨域嵌入帧中确认误导后缀的媒体类型和显式 JSON 附件，并保留请求的帧来源。原生浏览器另核验重定向、代理、404、空页面、哈希路由及临时会话回收。无后缀 WOFF2 和 VTT 按 MIME 经普通 HTTP 下载，成品与测试响应字节一致。

静态对照使用 `python tools/measure_discovery.py --baseline <旧抓取组件> --capture <新抓取组件> --native-test <发布测试程序> --fixture redirect --samples 5` 复现，大页面将样本改为 `dense`。

## AES-128 HLS 原生下载

在本机 Windows 上生成含 180P H.264 和双声道 AAC 的 3 秒 TS 点播，用同一份具备密钥轮换的清单分别跑原生和 yt-dlp。发布测试程序每条路径运行 5 次。原生用 Windows CNG 解密，FFmpeg 只处理已经下载并校验的本地片段。输出的解码视频和音频摘要与未加密对照一致。

| 路径 | 解析到成品的中位耗时 | 进程树峰值工作集的中位数 |
| --- | ---: | ---: |
| Rust 与 CNG 处理分片，FFmpeg 本地封装 | 130.22 ms | 41.29 MiB |
| yt-dlp 兼容路径 | 4253.31 ms | 125.70 MiB |

用 Python `cryptography` 独立生成测试密文，覆盖媒体序号隐式 IV、显式 IV、密钥轮换、`METHOD=NONE`、加密 fMP4 初始化段和隐式字节范围。解析阶段只请求清单。音频导出只请求独立音轨及对应的密钥。密钥长度错误、密文长度错误和损坏的填充均拒绝发布成品并清理暂存。用 `python tools/verify_hls_aes.py --bin <运行库目录> --test-exe <发布测试程序> --samples 5` 复现。

## HLS 纯音频与 Dolby 音频直链

通过应用的解析器和下载入口，从 Apple CDN 完整下载 BipBop 的 180 个 ADTS AAC 分片。用随包的 FFmpeg 封装为 1,272,716 字节的 MP4，ffprobe 检出一条 22,050 Hz 双声道 AAC 音轨，时长 1,799.964 秒。此次公网用时约 152 秒。[Apple BipBop 纯音频示例清单](https://devstreaming-cdn.apple.com/videos/streaming/examples/bipbop_4x3/gear0/prog_index.m3u8)

本地分片样本核对四种编码导出单声道 WAV 的解码摘要、AAC 转封装、AES-128 MP3 原始字节和可变码率 MP3 的每包摘要。覆盖 33 位时间戳回绕、错误时钟、缺失帧尾和失败清理。有独立音轨组或单独的纯音频变体时，服务器记录确认导出音频只请求所需清单和分片。导出视频的对照同时包含音频和视频。直接粘贴 5.1 声道 AC-3 和 E-AC-3 文件链接也可原样保存，以 SHA256 核对源文件与成品。无后缀 E-AC-3 使用通用 MIME，识别和保存期间移除了所有媒体辅助程序。

在本机回环 HTTP 上交替运行同一份 3 秒双声道 MP3 点播，各跑 5 次。以下是从解析到保存的中位耗时，以及测试进程树峰值工作集的中位数。两条路径均产生了 116 个音频包。原生导出与原始文件逐字节一致，兼容导出的包摘要和解码摘要与原始文件有差异。

| MP3 导出路径 | 耗时 | 进程树峰值工作集 |
| --- | ---: | ---: |
| Rust 直接保存原始帧 | 79.60 ms | 12.19 MiB |
| yt-dlp 兼容路径 | 4764.51 ms | 124.09 MiB |

另以 30 段、1,818.122 秒的本地 MP3 点播运行一次，29,089,800 字节的成品 SHA256 与输入一致，耗时 388.82 ms，进程树峰值 13.16 MiB。全新便携目录中，原样导出 MP3 时辅助组件缓存为空，随后导出 WAV 时仅解包 FFmpeg 组件组。

复现 HLS 样本使用 `python tools/verify_hls_packed.py --bin <运行库目录> --test-exe <发布测试程序> --samples 5 --portable <便携版EXE>`。文件直链对照使用 `tools/verify_audio.py` 的 `--bin`、`--test-exe` 和 `--samples` 参数。

## 仍需验证

进行远程长时传输、HLS 大样本和其他媒体协议覆盖，以及动态抓取的跨站点覆盖对照。根据这些数据决定是否继续替换媒体引擎及 FFmpeg 分发构建。
