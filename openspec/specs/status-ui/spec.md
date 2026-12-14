# status-ui Specification

## Purpose

在本机提供一张只读状态页。左边从 SQLite 读已注册用户余额和 relayer 写入的扫块进度，右边对照 Anvil 链头。

## Requirements

### Requirement: Status command serves a local page

进程 SHALL 提供一条长期运行的命令，从既有配置读取 RPC、代币地址和数据库路径，并在环回地址上提供状态页。绑定完成后，标准输出 SHALL 包含这张页的本机 URL。页面使用的配置里没有私钥。

#### Scenario: Command binds loopback and prints the URL

- **WHEN** 用含 `rpc_url`、`token_address` 和 `database_path` 的配置启动状态页
- **THEN** 服务只监听环回地址，且标准输出包含它所提供页面的本机 URL

### Requirement: Page has two panels

状态页 SHALL 分成 User Balances 和 Anvil Chain 两块。拉取快照 SHALL 不修改用户、余额、扫块尖端和已记录的交易哈希，也 SHALL 不向链上提交交易。

#### Scenario: Both panels are present

- **WHEN** 客户端打开状态页
- **THEN** 页面同时含有 User Balances 和 Anvil Chain

#### Scenario: A pull does not write the ledger

- **WHEN** 数据库在两次拉取之间没有变化，客户端拉取两次快照
- **THEN** 两次的用户、余额、扫块尖端和已记录交易哈希都相同

### Requirement: Snapshot refreshes while the page is open

页面打开期间 SHALL 至少每 2 秒拉取一次新快照，并用它替换两块的内容，无需重新打开页面。

#### Scenario: A new cursor shows up on the next pull

- **WHEN** 页面已经打开，随后账本写入一条新的扫块尖端
- **THEN** 下一次拉取后，页面显示这条尖端

### Requirement: Registered users only, at most twenty

User Balances SHALL 只列出 `users` 表中的用户，按 `derivation_index` 升序，最多 20 个。每一行 SHALL 显示该用户的充值地址，以及账本资产 `eth` 和配置中的代币地址所对应的余额。快照中的余额 SHALL 是最小单位的整数字符串。没有余额行时为 `0`。页面 SHALL 再按该资产的小数位显示。ETH 的小数位 SHALL 为 18。测试代币的小数位 SHALL 为该代币合约声明的 `decimals`。读不到该小数位时，测试代币的非零余额 SHALL NOT 按 18 位换算显示。

#### Scenario: Balances render in registration order

- **WHEN** `users` 中有 `derivation_index` 为 1 和 0 的两个用户，且只有 index 0 的 `eth` 余额为 1500000000000000000，两人都没有代币余额行
- **THEN** 快照先列出 index 0 再列出 index 1，前者 ETH 为 `1500000000000000000`、TEST 为 `0`，后者 ETH 为 `0`、TEST 为 `0`

#### Scenario: One wei keeps eighteen decimal places

- **WHEN** 某个已注册用户的 `eth` 余额为 1
- **THEN** 快照中该用户的 ETH 为 `1`，页面显示为 `0.000000000000000001`

#### Scenario: The twenty-first user is omitted

- **WHEN** `users` 中有 `derivation_index` 从 0 到 20 的 21 个用户
- **THEN** 快照只含 index 0 到 19

#### Scenario: An unregistered balance stays hidden

- **WHEN** `balances` 里有一个不在 `users` 表中的地址的 `eth` 余额，且 `users` 为空
- **THEN** 用户列表为空

#### Scenario: Missing token decimals is not shown on the ether scale

- **WHEN** 无法读到测试代币的 `decimals`，某个已注册用户的该代币余额为 1000000000000000000
- **THEN** 页面不把该 TEST 余额显示为 `1`

### Requirement: Left panel reads the ledger

User Balances 里的用户余额和扫块进度 SHALL 只从 SQLite 读出。组装这一块时 SHALL NOT 向链查询区块。链头比尖端更新时，左边 SHALL 显示账本尖端，Anvil Chain 显示链头。

#### Scenario: Relayer stays on the stored cursor

- **WHEN** 账本尖端是块 4，链上最新块是块 9，且账本里有一个已注册用户
- **THEN** 左边的扫块块高为 4，Anvil 的块高为 9，用户列表仍含该用户

### Requirement: Relayer progress on the user panel

User Balances 这一块 SHALL 同时显示扫块进度。存在 `chain_cursor` 行时，SHALL 显示其中的块高和区块哈希，以及最近记录的扫块交易哈希，最新的在前，最多 20 个。区块哈希和交易哈希 SHALL 显示为 `0x` 加上 64 个十六进制字符。没有尖端行时 SHALL 标明尚未扫块，不显示块高和区块哈希，交易列表为空。

#### Scenario: No cursor yet

- **WHEN** `chain_cursor` 没有行
- **THEN** 快照标明尚未扫块，没有块高和区块哈希，交易哈希列表为空

#### Scenario: Cursor and newest hashes first

- **WHEN** 尖端块高为 12，并按时间顺序记录了交易哈希 A 然后 B
- **THEN** 快照给出块高 12 和该尖端的区块哈希，交易列表为 B 然后 A

### Requirement: Status page never writes the ledger

状态页 SHALL 以只读方式打开 SQLite。它 SHALL NOT 订阅新块，也 SHALL NOT 写入用户、余额、扫块尖端或扫块交易。这些行由 relayer 写入，页面只读取已经存在的行。

#### Scenario: A read-only connection cannot record a block

- **WHEN** 用状态页的只读方式打开一个已有账本，并尝试写入一个新块
- **THEN** 写入失败，原有尖端不变

#### Scenario: Serving leaves the cursor in place

- **WHEN** 账本尖端是块 3，状态页进程已在对外提供页面
- **THEN** 尖端仍是块 3，已记录的扫块交易哈希与启动前相同

### Requirement: Scanned transaction window

账本 SHALL 按记录顺序保留最近 20 个扫到的交易哈希，第 21 个挤掉最旧的。

#### Scenario: The twenty-first hash drops the oldest

- **WHEN** 已经有一条扫块尖端，并按顺序记录了 20 个交易哈希，再记录第 21 个
- **THEN** 快照中的交易列表含第 21 个、不含第 1 个，且长度不超过 20

### Requirement: Anvil chain head and recent transactions

Anvil Chain SHALL 通过配置中的 RPC 显示最新块的块高和区块哈希，并从该块往回最多 2048 个块，收集最近打包的交易哈希，最新的在前，最多 20 个。空块 SHALL 跳过。这个范围内不足 20 笔时 SHALL 只显示收集到的那些。这一块 SHALL NOT 读取扫块尖端或已记录的扫块交易。

#### Scenario: Transactions are collected across empty blocks

- **WHEN** 最新块含交易 T2，父块没有交易，再上一块按顺序打包了 T0 和 T1
- **THEN** 快照的 Anvil 块高和区块哈希属于最新块，交易列表以 T2、T1、T0 开头

#### Scenario: Fewer than twenty transactions in the window

- **WHEN** 这 2048 个块里只有一笔已打包交易
- **THEN** 交易列表只有这一笔

### Requirement: Anvil errors stay in that panel

配置的 RPC 无法读取最新块时，Anvil Chain SHALL 显示错误且不提供块高。User Balances 及其扫块进度 SHALL 仍按账本显示。

#### Scenario: RPC is down

- **WHEN** 配置的 RPC 无法连接，且账本里有一个已注册用户和一条扫块尖端
- **THEN** Anvil 一块为错误，用户列表仍含该用户，扫块进度仍是这条尖端
