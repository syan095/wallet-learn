# local-devnet Specification

## Purpose

提供一条可重复启动的本地以太坊，上面有测试代币、外部用户账户和 gas 站，并给出一份不含私钥的配置供钱包进程使用。

## Requirements

### Requirement: Chain produces blocks on a timer

本地链 SHALL 按固定间隔产生新块，不等待有人提交交易。

#### Scenario: Idle chain still advances

- **WHEN** 本地链已启动且 5 秒内没有新交易
- **THEN** 链的区块高度增加

### Requirement: Chain state is stored beside the ledger

本地链的状态 SHALL 写在 `data/anvil-state.json`，并且与 SQLite 账本位于同一目录。该文件不存在时，启动 SHALL 按创世配置部署金库和测试代币，然后保存链状态。该文件存在时，启动 SHALL 加载它，并且 SHALL NOT 再次部署。运行中 SHALL 约每 30 秒重写该文件。存档进程收到 SIGINT 退出时 SHALL 再写一次。删除 `data/` SHALL 同时去掉链状态和账本。

#### Scenario: First launch deploys and saves state

- **WHEN** `data/anvil-state.json` 不存在并启动本地链
- **THEN** 金库被部署，且该文件随后存在

#### Scenario: Later launch loads the saved chain

- **WHEN** `data/anvil-state.json` 已存在并再次启动本地链
- **THEN** 链从该文件恢复，金库地址上仍有合约代码，且不会再次部署

#### Scenario: Interrupt writes the latest state

- **WHEN** 存档进程已在运行并收到 SIGINT
- **THEN** `data/anvil-state.json` 包含退出前的链状态

#### Scenario: Clearing data resets the chain and the ledger

- **WHEN** 本地链已停止并删除 `data/`
- **THEN** 链状态文件和 SQLite 账本都不存在，下次启动从创世重新部署

### Requirement: Test token is deployed and configured

部署 SHALL 创建一个余额映射符合 ERC-20 转账语义的测试代币，并把该合约地址写入配置。

#### Scenario: Token address is present

- **WHEN** 部署完成
- **THEN** 配置中的测试代币地址上存在该合约，且符号与部署脚本约定的一致

### Requirement: External accounts are funded

部署 SHALL 为五个外部账户各转入 ETH 和测试代币。这五个地址 SHALL 写入配置，供以后模拟用户向外转账。

#### Scenario: Each external account has both assets

- **WHEN** 部署完成
- **THEN** 配置中的五个地址各自持有大于零的 ETH 和大于零的测试代币

### Requirement: Gas station is funded

部署 SHALL 为一个 gas 站地址转入 ETH，并把该地址写入配置。本阶段没有交易从该地址发出。

#### Scenario: Gas station holds ether

- **WHEN** 部署完成
- **THEN** 配置中的 gas 站地址持有大于零的 ETH

### Requirement: Exercise accounts are not deposit addresses

金库 owner、gas 站和五个外部账户 SHALL 是预先固定的独立钥匙，并且 SHALL NOT 从充值助记词派生。配置 SHALL NOT 包含充值助记词或 xpub。本阶段 SHALL NOT 生成充值地址。充值地址只在之后的注册里按 `m/44'/60'/0'/0/i` 导出，扫块只关注那些地址。

#### Scenario: Config has no deposit mnemonic

- **WHEN** 读取钱包进程的配置文件
- **THEN** 文件里没有充值助记词、seed 或 xpub

#### Scenario: This phase creates no deposit address

- **WHEN** 本阶段的进程打开一个新的数据库
- **THEN** 没有任何充值地址被写入

### Requirement: Wallet config contains no private key

交给钱包进程的配置 SHALL 包含 RPC 地址、金库地址、测试代币地址、五个外部账户、gas 站地址和数据库路径，并且 SHALL NOT 包含私钥或助记词。

#### Scenario: Process config is watch-only

- **WHEN** 读取钱包进程的配置文件
- **THEN** 文件中有上述地址和路径，且没有任何 32 字节私钥或助记词字段
