# sheng 306 本地候选版

[项目说明](../README.zh-CN.md) · [设备配置](../devices/sheng.toml) · [离线验证器](../tools/verify-sheng.py)

本分支把 `sheng-v0.5.1`（`a5e5177`）与上游 `v0.7.0`（`5a2e966`）合并。目标为小米平板 6S Pro 12.4 国行版，代号 `sheng`，Android 16，A/B 布局。唯一打包基线为 `OS3.0.306.0.WNXCNXM`。本地构建的 IMG 和 ZIP 均标记为**候选，实机待验**。ZIP 内只有一个 IMG，不能当作 OTA 或安装脚本包。

原厂 `images/recovery.img` 长度为 104,857,600 字节，SHA-256 为 `6262172299c1a4b275d262fcead0b72f27a2775cae345df1e0c3e9ae0b646bce`。打包器检查完整原厂镜像的摘要。可使用本地线刷包，或通过配置中完整 OTA 的 `recovery` 分区独立核对。避免混用其他版本的启动文件。

## 离线复现

使用 Linux 或 WSL 的 Bash、Rust 1.100.0、Clippy、`aarch64-linux-android`、cargo-ndk 4.1.2、Android NDK r29（29.0.14206865，API 30）、Python 3.11 以上、binutils、lz4、util-linux。挂载传播实验需要可用的无特权用户命名空间。依赖必须已缓存，初次准备可执行 `cargo fetch --locked`。构建脚本关闭 Cargo 网络访问，不连接设备，不启动线刷包中的脚本。

在干净的本地仓库中执行以下命令。`IMAGES` 指向原厂线刷包的 `images` 子目录，输出目录必须尚未存在。使用无空格的原生 Linux 路径存放构建缓存。

```bash
export ANDROID_NDK_HOME="$HOME/ndk/android-ndk-r29"
export CARGO_TARGET_DIR="$HOME/.cache/skyward-sheng/306-$(git rev-parse --short=12 HEAD)"
IMAGES="/path/to/sheng_images_OS3.0.306.0.WNXCNXM_16.0/images"
bash tools/build-sheng.sh "$IMAGES" "$HOME/sheng-306-$(git rev-parse --short=12 HEAD)"
```

从 `git archive` 导出的源码没有 `.git`，应在导出时将完整的提交 SHA 写入环境变量 `SOURCE_COMMIT`。同一提交另取一份干净源码、使用空的独立缓存和另一输出目录，设置 `REBUILD_ONLY=1` 可只做第二次发布构建、打包和解包核验。分别比较两个目录的 `SHA256SUMS`，并用 `cmp` 检查 IMG 和 ZIP。第二次构建不会重复运行第一轮测试。

| 输出 | 复核内容 |
|---|---|
| `*.img`、`*.zip`、`SHA256SUMS` | 镜像和归档分别计算摘要。ZIP 采用固定时间戳，解压后应与 IMG 逐字节一致 |
| `checks/source-commit.txt`、`checks/toolchain.txt` | 完整源码 SHA、工具链、锁文件和设备配置 |
| `checks/hardware.log` | [本地检查工具](../crates/skyward-sheng-check/src/main.rs) 只读解析稀疏 super 和 EROFS，检查 ODM 机型、版本、密度、原厂服务、驱动和 WLAN 文件 |
| `checks/host-*.log`、`checks/android-*.log` | 宿主机测试、编译检查和两套 Clippy，Android 只交叉编译 |
| `checks/namespace.log`、`checks/rejected-stock.log` | 临时内存文件系统上的传播对照实验，以及故意写错配置摘要时的预期拒绝 |
| `checks/landscape/`、`checks/portrait/`、`checks/phone/` | 配置驱动的中文预览，部分数据由样例生成 |
| `checks/verification.json`、`checks/*.list` | 独立核对 AVB 哈希描述符、回滚索引、v4 头部、CPIO 文件与权限、初始化顺序、ELF 依赖、字体和许可证 |

## 合并约定

- 原生横屏 3048 × 2032，400 dpi。平板短边达到 600 dp 就使用上游 `Split`，手机沿用上游阈值。方向切换保留导航、文档、任务和终端。多点触控先映射到原生屏，再换算逻辑方向，最后交给对应栏。动画中的触点在全部抬起前不触发操作。
- 平板采用 `sheng-v0.5.1` 的 A 版侧栏，宽度为屏幕的三分之一，横屏 1016 px、竖屏 677 px。标题与搜索框固定，菜单行高 48 dp，“关于本机”和 WLAN 独立成组，“双系统”排在“安装”之后。低电量、待合并更新、下次启动槽位及硬件缺失等提醒按需保留，使用同一套 `Split` 处理触摸、按键和返回。
- sheng 没有振动马达。背光正常范围为 1 至 4095，休眠时面板可完全关闭。触控器唤醒后的重写延迟暂定 300 毫秒，落在 400 毫秒的防误触时间内，需要硬件验证。Fastbootd 保持原生方向。返回 recovery 时重新收集已启动的服务并恢复 WLAN 设置。
- 早期服务在原厂固件挂载后、等待电池前接管 ADSP 初始化。固件隔离失败时界面保留诊断。安装前检查 RAM 副本、loop 和原分区引用。按设备号和 inode 核对实际文件句柄，追踪 loop 库包的源分区，先释放空闲映射。救援会话逐包复查，释放失败后禁止在同一会话继续写入。
- 启动分区还原到当前槽，备份来源槽只作记录。共享校准分区只允许 `persist`。二进制扩展属性、缺失文件和旧清单分别测试。NTFS 通过内核或静态 NTFS-3G 只读访问，备份功能也不能把它重挂为可写。
- 原厂回滚索引予以保留。候选沿用项目的未签名 vbmeta、调试属性和 sheng 的 SELinux 宽松设置。启用 ADB 时允许未经授权确认的 root 调试连接，只应在受控环境下评估。离线摘要检查只验证内容一致性，不验证厂商签名或可启动性。

## 实机状态

用户曾反馈上一版 `e2242b3` 可以进入 Recovery。当前 A 版侧栏候选重新构建，实机验证仍暂缓。启动、触摸、方向、刷新率、充电、无线、USB、解密、备份、还原、同版安装和跨版本升级均未用此候选实测。数据备份与完整恢复准备按未就绪记录。既有[历史验证记录](sheng-install-validation.md)仅保留其原始适用范围。
