# 上架流程（jiusi.statistic）

当前版本 **`0.3.0`**（Plugin API `^1.16`，最低 OpenIDEA 0.1.52）。registry 里已列 `0.1.0` / `0.1.1` / `0.2.1`，本次发布需追加 `0.3.0`，旧版本条目保留不动，老用户不会被强制升级。

> 下面的摘要与 sha256 是 **0.2.1 的历史值**，仅作格式参考。0.3.0 打包后必须以 `scripts/oiplugin.py pack` 的实际输出为准，不要照抄。

## 已验证的本机产物

| 项 | 值 |
| --- | --- |
| 包 | `dist/jiusi.statistic-0.2.1.oiplugin`（141014 字节） |
| WASM | `dist/plugin.wasm`（330 KB，`wasm32-wasip2` 组件） |
| BLAKE3 摘要 | `21116abbbc98da92bdc72ce8a9a184ef5b3f5227ed320acdb4f6870a92255764` |
| 包 sha256 | `b79fe50bef0f70bcb1df887d37ba1bbd2862c2a0ea3d139c96d2c800b5969b79` |
| 上一版 | `0.1.1`：sha256 `db5ded1708ca3a87e99a682140bf32ea8bc8e168a819957e33b1bd5d713d826b` |

面板排版调整后重新打过包，上面是**当前**包的摘要；如果之前已经上传过 Release 附件，必须替换成这个新包，再更新 registry 条目里的 sha256。
| 签名者 | `jiusi`，公钥与官方 registry 的 `publishers/jiusi.toml` 一致 |

**私钥没有复制进本仓库**，打包时直接引用了 `openidea-stock-watch/.keys/jiusi.key`。
如果要单独维护这个仓库，把同一把私钥放到本项目的 `.keys/jiusi.key`（已被
`.gitignore` 忽略），不要重新生成——换钥会让已安装的用户看到签名者变更。

## 本机构建命令（Windows / Git Bash）

默认的 MSVC 工具链在这台机器上抢到了 Git Bash 的 `link`，且没有装 VS C++
链接器，所以用 GNU 工具链：

```sh
P="F:/code/openidea-plugins/openidea-statistic"
cargo +stable-x86_64-pc-windows-gnu test --manifest-path "$P/Cargo.toml"
cargo +stable-x86_64-pc-windows-gnu build --release --target wasm32-wasip2 --manifest-path "$P/Cargo.toml"
cp "$P/target/wasm32-wasip2/release/openidea_plugin_statistic.wasm" "$P/dist/plugin.wasm"
python "$P/scripts/oiplugin.py" check "$P"
python "$P/scripts/oiplugin.py" pack "$P" --key "$P/../openidea-stock-watch/.keys/jiusi.key" --publisher jiusi \
  --out "$P/dist/jiusi.statistic-0.2.1.oiplugin"
python "$P/scripts/oiplugin.py" verify "$P/dist/jiusi.statistic-0.2.1.oiplugin"
python "$P/scripts/local_install.py" status --project "$P"
```

改过任何进包的文件都要**重新打包**：摘要认字节不认内容，`plugin.toml` 的
`change-notes`、图标、HTML、wasm 都算在内。

## 本地验收

`Settings › Plugins › Install from Disk` 选 `dist/jiusi.statistic-0.2.1.oiplugin`，
确认四件事：版本号是 `0.2.1`、右侧「代码统计」面板能出数据、切「按文件」有风险分且项目树有徽标、安装弹窗只问 `project.read` 和 `storage` 两项低风险权限。

开发期想边改边看，用 `python scripts/local_install.py link --apply --project .`；
**出包前务必 `clean --apply` 摘掉链接**，否则链接式开发插件会和安装包抢同一个 id。

## 上架步骤

1. `git push` 源码到 `haoyu688/openidea-statistic`。
2. `git tag v0.2.1 && git push origin v0.2.1`。
3. 网页发 Release：tag 选 `v0.2.1`，上传
   `dist/jiusi.statistic-0.2.1.oiplugin`（**文件名不能改**），必须点 Publish，
   不能存草稿。
4. `python scripts/check_release.py` 下载附件、核 sha256、验签、比对本地字节。
5. `open_pr.py` 会同时带上 `publishers/jiusi.toml` 和 `plugins/jiusi.statistic.toml`；
   本地的 publisher 条目与官方逐字一致，所以 PR 的实际差异只有新增的插件条目。正文用 `publish/PR.md`（首次上架）或 `publish/UPDATE-PR.md`（追加版本）。
6. `python scripts/open_pr.py --dry-run` 看计划，再 `python scripts/open_pr.py` 提 PR。
   CI 会下载附件、核 sha256、验签并跑 `openidea-plugin check`。

之后发新版（0.1.1、0.2.1…）改用 `openidea-plugin-update` skill：推进版本号、
在条目里追加 `[[versions]]`（保留旧版）、只改条目的更新 PR。
