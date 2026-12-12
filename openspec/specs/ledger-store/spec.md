# ledger-store Specification

## Purpose

用本地数据库保存交易所账本。本阶段只要求用户余额能够写入并在重启后读出，同时把后续充值和提现要用的表先建好。

## Requirements

### Requirement: Store creates the ledger schema

数据库打开时 SHALL 创建余额、用户、充值、规范链区块、扫块尖端和账户 nonce 这些表。除余额表外，这些表在本阶段保持为空。充值表 SHALL 以 `deposit_id` 为主键，并保存 `chain_id`、`block_hash`、`tx_hash`、`log_index`，且这四列唯一。规范链区块表 SHALL 保存 `hash`、`number`、`parent_hash`。

#### Scenario: Empty database becomes a ledger

- **WHEN** 进程第一次打开一个新的数据库文件
- **THEN** 上述表都存在，充值表含上述列和唯一约束，且除余额表以外没有业务数据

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
