# wallet-learn

本地练习用的交易所钱包。Anvil 跑一条以太坊，Foundry 部署金库和测试代币，Rust 进程管签名和账本。

需要 [Foundry](https://book.getfoundry.sh/getting-started/installation)（`anvil`、`forge`、`cast`）和 Rust。`forge-std` 由 `foundry.lock` 固定在 v1.18.0，用 `forge install` 装到 `lib/`，不提交进仓库。账户地址在 `docs/devnet-accounts.md`。私钥不要写进 `config/devnet.toml`。

## 启动

在仓库根目录执行：

```bash
./scripts/devnet.sh
```

没有 `data/anvil-state.json` 时，脚本用 `genesis.json` 启动 Anvil（出块间隔 2 秒），部署金库和 TEST 代币，写出 `config/devnet.toml`，再把链状态存进 `data/anvil-state.json`。这份文件已经在时，脚本从它恢复，不再部署。Anvil 大约每 30 秒重写一次这个文件，退出时再写一次。脚本停在前台，Anvil 跟着这个进程活着。另开一个终端操作钱包：

```bash
cargo run -- status --config config/devnet.toml
cargo run -- balance set --config config/devnet.toml 0x21A673d0232eEf4Aa6A73435985df09651504229 eth 1000
cargo run -- balance get --config config/devnet.toml 0x21A673d0232eEf4Aa6A73435985df09651504229 eth
cargo run -- ui --config config/devnet.toml
```

余额命令的第一个参数必须是以太坊地址。`alice` 这种名字会被拒绝。这里的地址是账本编号，还不会去链上查余额。

`ui` 打印 `http://127.0.0.1:4173/` 后一直跑着。它只读 `data/wallet.db`，不写账本，也不订阅新块。左边显示 relayer 已经写入的已注册用户 ETH / TEST 余额、扫块尖端和最近 20 个交易哈希。还没有注册用户或还没有尖端时，对应位置是空的。右边直接显示 Anvil 的链头和最近打包的交易。关掉这个进程只停掉页面。

`8545` 端口已经有进程时，脚本会直接退出。

## 重置

重置会同时清掉链状态和本地账本。先在跑着 `devnet.sh` 的终端按 Ctrl-C，等 Anvil 退出并把最新状态写入 `data/anvil-state.json`。如果 `8545` 仍有响应，结束脚本打印的那个 Anvil 进程。然后：

```bash
rm -rf data config/devnet.toml
./scripts/devnet.sh
```

`data/` 里是链状态 `anvil-state.json`、Anvil 日志和 SQLite 账本 `wallet.db`。删掉这个目录后，下次启动从创世重新部署。`config/devnet.toml` 也会重新生成。金库、代币和测试账户的地址由固定钥匙和部署顺序决定，重置后保持不变。
