# wallet-learn

本地练习用的交易所钱包。Anvil 跑一条以太坊，Foundry 部署金库和测试代币，Rust 进程管签名和账本。

需要 [Foundry](https://book.getfoundry.sh/getting-started/installation)（`anvil`、`forge`、`cast`）和 Rust。`forge-std` 由 `foundry.lock` 固定在 v1.18.0，用 `forge install` 装到 `lib/`，不提交进仓库。账户地址在 `docs/devnet-accounts.md`。私钥不要写进 `config/devnet.toml`。

## 启动

在仓库根目录执行：

```bash
./scripts/dev.sh --start
```

这会编译 `wallet`，然后一起拉起 Anvil、`wallet watch` 和页面。成功时打印：

```text
启动信息
anvil   http://127.0.0.1:8545
wallet  http://127.0.0.1:4174
ui      http://127.0.0.1:4173/
```

页面在 `http://127.0.0.1:4173/`。它只读 `data/wallet.db`。注册、签名和入账由 `wallet watch` 在 `127.0.0.1:4174` 完成。停掉全部：

```bash
./scripts/dev.sh --stop
```

链本身由 `scripts/devnet.sh` 启动。没有 `data/anvil-state.json` 时，它用 `genesis.json` 起 Anvil（出块间隔 2 秒），部署金库和 TEST 代币，写出 `config/devnet.toml`，再把链状态存进 `data/anvil-state.json`。这份文件已经在时，从它恢复，不再部署。Anvil 大约每 30 秒重写一次这个文件，退出时再写一次。`8545` 已经有进程时，`devnet.sh` 会直接退出；`dev.sh --start` 则沿用已经在跑的 Anvil。

单独查账本：

```bash
cargo run -- status --config config/devnet.toml
cargo run -- balance set --config config/devnet.toml 0x21A673d0232eEf4Aa6A73435985df09651504229 eth 1000
cargo run -- balance get --config config/devnet.toml 0x21A673d0232eEf4Aa6A73435985df09651504229 eth
```

余额命令的第一个参数必须是以太坊地址。`alice` 这种名字会被拒绝。这里改的是账本，不会去链上转账。

## 重置

重置会同时清掉链状态和本地账本。先停掉进程，再删数据：

```bash
./scripts/dev.sh --stop
rm -rf data config/devnet.toml
./scripts/dev.sh --start
```

`data/` 里是链状态 `anvil-state.json`、Anvil 日志和 SQLite 账本 `wallet.db`。删掉这个目录后，下次启动从创世重新部署。`config/devnet.toml` 也会重新生成。金库、代币和测试账户的地址由固定钥匙和部署顺序决定，重置后保持不变。
