# ledger-store Specification

## Purpose

用本地数据库保存交易所账本。本阶段只要求用户余额能够写入并在重启后读出，同时把后续充值和提现要用的表先建好。

## Requirements

### Requirement: Store creates the ledger schema

数据库打开时 SHALL 创建余额、用户、充值、规范链区块、扫块尖端和账户 nonce 这些表。充值表 SHALL 以 `deposit_id` 为主键，并保存 `chain_id`、`block_hash`、`tx_hash`、`log_index` 和入账状态，且前四列唯一。入账状态 SHALL 为 `pending`、`finalized` 或 `block_mismatch`。余额表 SHALL 保存 `amount` 和 `pending_amount`。规范链区块表 SHALL 保存 `hash`、`number`、`parent_hash`。账本 SHALL 能保存最多一个 finalized 游标，含块高和哈希。刚打开且尚未注册或导入时，除余额表外 SHALL 没有业务行。注册或导入区块之后，用户、充值、规范链区块和扫块尖端 SHALL 可以有对应的行。

#### Scenario: Empty database becomes a ledger

- **WHEN** 进程第一次打开一个新的数据库文件
- **THEN** 上述表都存在，充值表含上述列、状态和唯一约束，余额表含 `amount` 和 `pending_amount`，且除余额表以外没有业务数据

#### Scenario: Import is allowed to fill chain tables

- **WHEN** 打开后的账本导入了一块规范链
- **THEN** 规范链区块表和扫块尖端含有该块的行

### Requirement: Deposit identity

入账 ID SHALL 是 `chain_id`、`block_hash`、`tx_hash`、`log_index` 的固定宽度规范编码的 Keccak-256。原生 ETH 的 `log_index` SHALL 为 -1。

#### Scenario: The same inputs produce the same id

- **WHEN** 用相同的链、区块哈希、交易哈希和日志序号计算两次
- **THEN** 两次得到的 `deposit_id` 相同

#### Scenario: Two logs in one transaction

- **WHEN** 同一条链、同一个区块、同一笔交易下，日志序号分别为 0 和 1
- **THEN** 两个 `deposit_id` 不同

#### Scenario: The same transaction in another block

- **WHEN** 两次计算只有区块哈希不同
- **THEN** 两个 `deposit_id` 不同

#### Scenario: Ether does not share an id with a token log

- **WHEN** 一笔 ETH 入账使用日志序号 -1，同一笔交易的一条代币日志使用序号 0
- **THEN** 两个 `deposit_id` 不同

### Requirement: Balance round-trips

进程 SHALL 能按用户和资产写入余额，并读回同一数值。没有记录的用户和资产 SHALL 读作零。

#### Scenario: Write then read

- **WHEN** 为一个用户的一种资产写入余额 1000
- **THEN** 随后的读取返回 1000

#### Scenario: Missing balance is zero

- **WHEN** 读取一个从未写入的用户和资产
- **THEN** 返回 0

### Requirement: Balance survives restart

已写入的余额 SHALL 在进程重新打开同一数据库后保持不变。

#### Scenario: Reopen the database

- **WHEN** 写入余额后关闭进程，再用同一数据库路径启动
- **THEN** 读取返回写入时的数值

### Requirement: User row records the external account

为外部账户注册时，用户行 SHALL 保存该外部地址。该地址 SHALL 在用户表中唯一。没有外部地址的用户行 SHALL 把该字段留空。按外部地址查询 SHALL 返回该用户的充值地址；没有记录时 SHALL 查不到用户。打开一个尚无此列的已有数据库后，SHALL 仍能写入并读回该地址。

#### Scenario: Lookup finds the deposit address

- **WHEN** 为外部地址 A 完成注册
- **THEN** 按 A 查询得到该用户的充值地址

#### Scenario: The same external address is rejected

- **WHEN** 外部地址 A 已经有一行，再次为 A 注册
- **THEN** 写入被拒绝，原行的充值地址不变

#### Scenario: An empty external address does not match

- **WHEN** 用户行没有外部地址
- **THEN** 按配置中的任何一个外部账户都查不到这一行

#### Scenario: An existing database gains the column

- **WHEN** 打开一个已有账本，其中的用户表还没有外部地址列，然后为外部地址 A 注册
- **THEN** 按 A 能读回新的充值地址

### Requirement: Deposit message log keeps the newest thousand

数据库 SHALL 按追加顺序保存充值消息。钱包进程 SHALL 写入这些消息。状态页进程 SHALL 只读取。重新打开数据库后，已写入的消息 SHALL 仍在，且最新的 1000 条 SHALL 可读。超过 1000 条时 SHALL 丢掉最旧的。

#### Scenario: The newest thousand survive a reopen

- **WHEN** 按顺序写入 1002 条消息后重新打开数据库
- **THEN** 最新的 1000 条仍可按写入顺序读出，最后写入的那条是最新的一条

### Requirement: An existing ledger gains finality columns

打开一个还没有 `pending_amount`、入账状态或 finalized 游标的账本时，SHALL 补上这些字段。当时已有的入账状态 SHALL 为 `finalized`。已有余额的 `pending_amount` SHALL 为 0，`amount` SHALL 保持原值。当时已有尖端时，游标 SHALL 等于该尖端。没有尖端时 SHALL 不写入游标。

#### Scenario: Stored deposits stay finalized

- **WHEN** 打开一个已有入账和尖端、但还没有入账状态的账本
- **THEN** 这些入账的状态为 `finalized`，`amount` 仍是打开前的数值，`pending_amount` 为 0，游标等于当时的尖端

#### Scenario: An empty chain gets no cursor

- **WHEN** 打开一个还没有这些字段、也没有尖端的账本
- **THEN** 字段已经补上，且没有 finalized 游标
