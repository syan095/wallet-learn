# chain-watcher Specification

## Purpose

按当前尖端一次导入一块规范链，在同一次提交里入账并留下父哈希。重组时的退回留在同一条边界上，本变更不执行。

## Requirements

### Requirement: Import extends the canonical tip

导入一块 SHALL 仅在该块的父哈希等于当前尖端时生效。账本没有尖端时，SHALL 接受被提交的这一块作为尖端，且 SHALL NOT 自行处理更早的块。成功导入 SHALL 在同一次提交中写入该块的哈希、块高和父哈希，完成入账，并把尖端更新为这一块。

#### Scenario: The first supplied block becomes the tip

- **WHEN** 账本没有尖端，并导入块高为 H 的一块
- **THEN** 尖端等于该块，且没有处理块高低于 H 的块

#### Scenario: The next block extends the tip

- **WHEN** 尖端是块 N，导入的下一块父哈希等于块 N
- **THEN** 尖端变为这一块，且该块的父哈希已保存

#### Scenario: A disconnected block is rejected

- **WHEN** 导入的块父哈希不是当前尖端
- **THEN** 导入失败，尖端、充值和余额都不变

### Requirement: Importing the current tip does not credit twice

再次导入当前尖端 SHALL NOT 再增加余额，也 SHALL NOT 再写一条充值。

#### Scenario: A double deposit stays at the first amount

- **WHEN** 一块里有一笔发往已注册地址的转账，该块已经导入，再次导入同一块
- **THEN** 充值行仍是一条，余额保持第一次导入后的数值

### Requirement: The same import works without the process database

上述导入规则 SHALL 能在一份不打开进程数据库、也不连接节点的账本上完成，结果与进程数据库上的同一次导入一致。

#### Scenario: A fed block credits a standalone ledger

- **WHEN** 向这份账本导入一块含有一笔已注册地址转账的块，且没有 RPC
- **THEN** 余额等于该笔金额，尖端等于该块

### Requirement: Only direct ether and the test token are recognized

导入 SHALL 只入账两类转账：成功交易里 `to` 为已注册地址且 `value` 大于 0 的顶层 ETH，以及测试 ERC-20 合约上 `to` 为已注册地址的 `Transfer`。失败交易、合约内部的 ETH 转账和其他代币 SHALL NOT 产生入账。

#### Scenario: A direct ether transfer is ingested

- **WHEN** 一笔成功交易的 `to` 是已注册地址，且 `value` 大于 0
- **THEN** 入账金额等于该 `value`，日志序号为 -1

#### Scenario: A failed transaction is skipped

- **WHEN** 一笔交易的 `to` 是已注册地址且 `value` 大于 0，但交易执行失败
- **THEN** 不产生入账

#### Scenario: Another token is skipped

- **WHEN** 一笔成功交易发出了非测试代币的 `Transfer`，且收款地址已注册
- **THEN** 不产生入账

### Requirement: Every transaction in the block stays in the window

导入一块时，该块中的每一笔交易哈希 SHALL 按块内顺序记入扫块窗口一次。窗口 SHALL 只保留最新 20 个交易哈希。空块仍 SHALL 推进尖端，窗口里的交易哈希不变。

#### Scenario: A block without a credit still records its transactions

- **WHEN** 导入的块含有交易，但没有任何入账
- **THEN** 这些交易哈希进入窗口，尖端变为该块

#### Scenario: The twenty-first transaction drops the oldest hash

- **WHEN** 窗口已有 20 个交易哈希，又导入一块含有一笔新交易
- **THEN** 窗口含这笔新交易、不含最早的那笔，且长度不超过 20

#### Scenario: An empty block moves the tip only

- **WHEN** 下一块没有任何交易
- **THEN** 尖端变为该块，窗口里的交易哈希不变

### Requirement: The follower submits blocks in tip order

钱包服务 SHALL 订阅新块，把拉到的块交给上述导入。同一轮的导入完成之后，若本轮取得的 finalized 区块已经按该哈希入库，服务 SHALL 沿已保存规范链从游标逐块走到该块，并把这些块上的 pending 金额转入可用余额。该区块尚未入库时 SHALL NOT 划转。除此之外 SHALL NOT 另写余额。账本没有尖端时，SHALL 只提交当前链头这一块。尖端低于链头时，SHALL 按顺序提交中间缺少的块，再提交链头。尖端高于链头时 SHALL NOT 改账本。页面 SHALL NOT 执行这次导入或划转。钱包一侧的展示只读数据库。

#### Scenario: An empty ledger takes the current head only

- **WHEN** 账本没有尖端，链上已有多个块，扫块进程运行一轮
- **THEN** 只导入当前链头，尖端等于链头

#### Scenario: A gap is filled forward

- **WHEN** 尖端停在块高 N，链头是 N+2
- **THEN** 先导入 N+1，再导入 N+2，尖端变为 N+2

#### Scenario: Finality walks after the gap is imported

- **WHEN** 尖端停在块高 N，链头高于 N+2，本轮取得的 finalized 块是 N+1，且该块随本轮导入后的哈希与取得的哈希一致
- **THEN** 先导入中间缺少的块，再把游标走到 N+1；N+1 上的入账变为 finalized，更高块上的入账仍是 pending

#### Scenario: Finality waits until its block is imported

- **WHEN** 本轮导入的块都低于取得的 finalized 块高，该 finalized 块本轮没有入库
- **THEN** 新入账保持 pending，游标不前进
